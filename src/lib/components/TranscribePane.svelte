<script lang="ts">
  import { Button } from '@poodle64/ui/button';
  import Upload from '@lucide/svelte/icons/upload';
  import { fileImport } from '../stores/file-import.svelte';
  import { historyStore } from '../stores/history.svelte';
  import { pipelineStore } from '../stores/pipeline.svelte';
  import { formatTotalDuration } from '../utils/format';
  import { wordCount } from '../utils/history';
  import { friendlyModelName } from '../utils/model-name';

  let { dragging, onview }: { dragging: boolean; onview: (id: string | null) => void } = $props();

  const result = $derived(fileImport.phase === 'done' ? fileImport.result : null);

  const speed = $derived(
    result?.durationSeconds && result.transcriptionDurationSeconds
      ? `${Math.round(result.durationSeconds / result.transcriptionDurationSeconds)}×`
      : null
  );
</script>

<div class="flex min-h-0 flex-1 flex-col gap-3 px-5 py-4">
  <div
    class={[
      'border-primary/40 bg-primary/10 flex items-center gap-3 rounded-lg border border-dashed px-4 py-3.5',
      dragging && 'border-primary bg-primary/20 border-solid',
    ]}
  >
    <span class="bg-primary/15 text-primary flex size-9 flex-none items-center justify-center rounded-lg">
      <Upload class="size-[18px]" />
    </span>
    <div class="min-w-0 flex-1">
      <p class="text-[0.8125rem] font-semibold">Drop audio or video here, or choose a file</p>
      <p class="text-muted-foreground mt-0.5 text-xs">
        WAV, MP3, M4A, FLAC, Opus, MP4, MOV and more, transcribed offline on this computer
      </p>
    </div>
    <Button
      variant="outline"
      size="sm"
      onclick={() => fileImport.pick()}
      disabled={fileImport.phase === 'working'}
    >
      Choose file…
    </Button>
  </div>

  {#if fileImport.phase !== 'idle'}
    <div class="bg-card border-border flex items-center gap-3 rounded-lg border px-3.5 py-2.5">
      <div class="flex min-w-0 flex-1 flex-col gap-1">
        <p class="truncate font-mono text-[0.8125rem] font-semibold">{fileImport.name}</p>
        {#if fileImport.phase === 'working'}
          <p class="text-muted-foreground text-xs">{pipelineStore.message || 'Processing…'}</p>
          <div class="bg-muted h-1 overflow-hidden rounded-full" role="progressbar" aria-label="Transcribing">
            <div class="indeterminate bg-primary h-full w-1/3 rounded-full"></div>
          </div>
        {:else if fileImport.phase === 'failed'}
          <p class="text-destructive text-xs" role="alert">{fileImport.error}</p>
        {:else if result}
          <p class="text-muted-foreground text-xs tabular-nums">
            {result.durationSeconds ? `${formatTotalDuration(result.durationSeconds)} → ` : ''}Done in
            {fileImport.elapsed.toFixed(1)}s · {wordCount(result.text).toLocaleString('en-AU')} words
          </p>
        {/if}
      </div>
      {#if fileImport.phase === 'working'}
        <Button variant="outline" size="sm" onclick={() => fileImport.cancel()}>Cancel</Button>
      {:else if fileImport.phase === 'failed'}
        <Button variant="outline" size="sm" onclick={() => fileImport.dismiss()}>Dismiss</Button>
      {:else if result}
        <Button size="sm" onclick={() => onview(result.transcriptionId)}>View</Button>
        <Button variant="outline" size="sm" onclick={() => historyStore.copy(result.text)}>Copy</Button>
      {/if}
    </div>
  {/if}

  {#if result}
    <div class="bg-card border-border flex min-h-0 flex-col gap-2 rounded-lg border px-4 py-3">
      <div class="flex items-baseline justify-between gap-3">
        <h2 class="text-[0.8125rem] font-semibold">Transcript</h2>
        <span class="text-muted-foreground truncate text-xs">
          {[
            result.transcriptionModelName && friendlyModelName(result.transcriptionModelName),
            speed,
          ]
            .filter(Boolean)
            .join(' · ')}
        </span>
      </div>
      <p class="min-h-0 overflow-y-auto text-[0.84375rem] leading-relaxed whitespace-pre-wrap select-text">
        {result.text}
      </p>
    </div>
  {/if}
</div>

<style>
  .indeterminate {
    animation: slide 1.4s ease-in-out infinite;
  }

  @keyframes slide {
    from {
      transform: translateX(-100%);
    }

    to {
      transform: translateX(300%);
    }
  }
</style>
