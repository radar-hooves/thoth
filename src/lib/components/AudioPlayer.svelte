<script lang="ts">
  /**
   * Plays a recording's WAV: read through the fs plugin, decoded by Web Audio.
   */
  import { readFile } from '@tauri-apps/plugin-fs';
  import Play from '@lucide/svelte/icons/play';
  import Pause from '@lucide/svelte/icons/pause';

  let { audioPath }: { audioPath: string } = $props();

  const BARS = 36;

  let isPlaying = $state(false);
  let currentTime = $state(0);
  let duration = $state(0);
  let bars = $state.raw<number[]>([]);
  let error = $state<string | null>(null);
  let rate = $state(1);

  let context: AudioContext | null = null;
  let buffer: AudioBuffer | null = null;
  let source: AudioBufferSourceNode | null = null;
  let offset = 0;
  let startedAt = 0;
  let frame = 0;

  // A reload hands over a new record with the same path: that is not a new file.
  const path = $derived(audioPath);

  $effect(() => {
    let stale = false;
    void load(path, () => stale);
    return () => {
      stale = true;
      cleanup();
    };
  });

  async function load(path: string, isStale: () => boolean) {
    error = null;
    try {
      const bytes = await readFile(path);
      if (isStale()) return;
      const next = new AudioContext();
      const decoded = await next.decodeAudioData(bytes.buffer as ArrayBuffer);
      if (isStale()) {
        void next.close();
        return;
      }
      context = next;
      buffer = decoded;
      duration = decoded.duration;
      bars = waveform(decoded);
    } catch (e) {
      if (isStale()) return;
      console.error('AudioPlayer load error:', e);
      error = 'Audio file not available';
    }
  }

  function waveform(audio: AudioBuffer): number[] {
    const data = audio.getChannelData(0);
    const block = Math.floor(data.length / BARS);
    const levels = Array.from({ length: BARS }, (_, i) => {
      let sum = 0;
      for (let j = i * block; j < (i + 1) * block; j++) sum += Math.abs(data[j]!);
      return sum / block;
    });
    const max = Math.max(...levels, 0.001);
    return levels.map((level) => level / max);
  }

  function play() {
    if (!context || !buffer) return;
    if (context.state === 'suspended') void context.resume();
    source = context.createBufferSource();
    source.buffer = buffer;
    source.connect(context.destination);
    source.playbackRate.value = rate;
    source.onended = ended;
    startedAt = context.currentTime;
    source.start(0, offset);
    isPlaying = true;
    progress();
  }

  function stop() {
    cancelAnimationFrame(frame);
    if (source) {
      source.onended = null;
      source.stop();
      source = null;
    }
    isPlaying = false;
  }

  export function toggle() {
    if (!isPlaying) return play();
    offset = elapsed();
    stop();
  }

  /** Seconds into the recording, at the current speed. */
  const elapsed = () => offset + (context!.currentTime - startedAt) * rate;

  function nextRate() {
    if (isPlaying) {
      offset = elapsed();
      startedAt = context!.currentTime;
    }
    rate = rate === 2 ? 1 : rate + 0.5;
    if (source) source.playbackRate.value = rate;
  }

  function ended() {
    stop();
    offset = 0;
    currentTime = 0;
  }

  function progress() {
    currentTime = Math.min(duration, elapsed());
    if (currentTime >= duration) ended();
    else frame = requestAnimationFrame(progress);
  }

  function seek(seconds: number) {
    const resume = isPlaying;
    stop();
    offset = currentTime = Math.max(0, Math.min(duration, seconds));
    if (resume) play();
  }

  function cleanup() {
    stop();
    void context?.close();
    context = null;
    buffer = null;
    offset = currentTime = duration = 0;
    bars = [];
  }

  function clock(seconds: number): string {
    return `${Math.floor(seconds / 60)}:${String(Math.floor(seconds % 60)).padStart(2, '0')}`;
  }
</script>

<div class="border-border/60 flex h-[38px] flex-none items-center gap-3 border-t px-5">
  {#if error || !bars.length}
    <span class="text-muted-foreground text-xs">{error ?? 'Loading audio…'}</span>
  {:else}
    <button
      type="button"
      class="border-border-strong bg-muted focus-visible:ring-ring flex size-6 flex-none items-center justify-center rounded-full border focus-visible:ring-2 focus-visible:outline-none"
      onclick={toggle}
      aria-label={isPlaying ? 'Pause' : 'Play'}
    >
      {#if isPlaying}
        <Pause class="size-3 fill-current" />
      {:else}
        <Play class="ml-px size-3 fill-current" />
      {/if}
    </button>
    <span class="text-muted-foreground text-xs whitespace-nowrap tabular-nums">
      {clock(currentTime)} / {clock(duration)}
    </span>
    <div
      class="flex h-[18px] min-w-0 flex-1 cursor-pointer items-center gap-0.5"
      role="slider"
      tabindex="0"
      aria-label="Audio progress"
      aria-valuemin={0}
      aria-valuemax={Math.round(duration)}
      aria-valuenow={Math.round(currentTime)}
      onclick={(event) => {
        const box = event.currentTarget.getBoundingClientRect();
        seek(((event.clientX - box.left) / box.width) * duration);
      }}
      onkeydown={(event) => {
        if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
        event.preventDefault();
        seek(currentTime + (event.key === 'ArrowLeft' ? -5 : 5));
      }}
    >
      {#each bars as level, i (i)}
        <span
          class={[
            'min-w-0 flex-1 rounded-sm',
            i / BARS < currentTime / duration ? 'bg-primary' : 'bg-border-strong',
          ]}
          style:height="{Math.max(20, level * 100)}%"
        ></span>
      {/each}
    </div>
    <button
      type="button"
      class="bg-muted text-muted-foreground focus-visible:ring-ring rounded px-1.5 py-0.5 text-xs font-medium tabular-nums focus-visible:ring-2 focus-visible:outline-none"
      onclick={nextRate}
      aria-label="Playback speed"
    >
      {rate.toFixed(1)}×
    </button>
  {/if}
</div>
