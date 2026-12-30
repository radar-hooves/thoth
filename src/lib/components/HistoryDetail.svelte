<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { toast } from 'svelte-sonner';
  import { Button } from '@poodle64/ui/button';
  import { Segmented } from '@poodle64/ui/segmented';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import { historyStore, type TranscriptionRecord } from '../stores/history.svelte';
  import { NO_SPEECH_SENTINEL, type PipelineResult } from '../stores/pipeline.svelte';
  import { formatTotalDuration } from '../utils/format';
  import { dayLabel, fileName, hasOriginal, timeLabel, wordCount } from '../utils/history';
  import { friendlyModelName } from '../utils/model-name';
  import AudioPlayer from './AudioPlayer.svelte';
  import Highlight from './Highlight.svelte';

  interface Props {
    record: TranscriptionRecord;
    query: string;
    /** The text on screen, and whether it is the original rather than the rewrite. */
    text: string;
    original: boolean;
    onoriginal: (original: boolean) => void;
    pasteTarget: string | null;
    player?: AudioPlayer;
    onpaste: () => void;
    ondelete: (record: TranscriptionRecord) => void;
  }

  let {
    record,
    query,
    text,
    original,
    onoriginal,
    pasteTarget,
    player = $bindable(),
    onpaste,
    ondelete,
  }: Props = $props();

  let redoing = $state(false);

  const facts = $derived.by(() => {
    const { duration, transcriptionModelName, transcriptionDurationSeconds } = record;
    const words = wordCount(record.text);
    return [
      duration > 0 && formatTotalDuration(duration),
      `${words.toLocaleString('en-AU')} word${words === 1 ? '' : 's'}`,
      // Family and version are enough here; the list of models has the full name.
      transcriptionModelName &&
        friendlyModelName(transcriptionModelName).replace(/ TDT| \(ANE\)/g, ''),
      duration > 0 &&
        transcriptionDurationSeconds &&
        `${Math.round(duration / transcriptionDurationSeconds)}×`,
    ]
      .filter(Boolean)
      .join(' · ');
  });

  const details = $derived(
    [
      record.transcriptionDurationSeconds &&
        `Transcribed in ${record.transcriptionDurationSeconds.toFixed(1)}s`,
      record.enhancementModelName && `Rewritten by ${record.enhancementModelName}`,
      record.enhancementDurationSeconds &&
        `Rewrite took ${record.enhancementDurationSeconds.toFixed(1)}s`,
      record.enhancementPrompt && `Prompt: ${record.enhancementPrompt}`,
      record.audioPath && `Audio: ${fileName(record.audioPath)}`,
    ]
      .filter(Boolean)
      .join('\n')
  );

  async function redo() {
    const id = record.id;
    redoing = true;
    try {
      const result = await invoke<PipelineResult>('pipeline_retranscribe', {
        transcriptionId: id,
      });
      if (!result.success) {
        toast.error(result.error ?? 'Retranscription failed');
        return;
      }
      historyStore.update(id, {
        text: result.text,
        rawText: result.rawText || undefined,
        enhanced: result.isEnhanced,
        transcriptionModelName: result.transcriptionModelName ?? undefined,
        transcriptionDurationSeconds: result.transcriptionDurationSeconds ?? undefined,
        enhancementModelName: result.enhancementModelName ?? undefined,
        enhancementDurationSeconds: result.enhancementDurationSeconds ?? undefined,
      });
      toast.success('Retranscription complete');
    } catch (e) {
      if (`${e}`.includes(NO_SPEECH_SENTINEL)) toast.info('No speech detected');
      else toast.error(`${e}`);
    } finally {
      redoing = false;
    }
  }
</script>

<div
  class="border-border/60 flex flex-wrap items-center justify-between gap-x-3 gap-y-2 border-b px-5 py-3"
>
  <div title={details}>
    <h2 class="text-[0.8125rem] font-semibold">
      {dayLabel(record.timestamp)}, {timeLabel(record.timestamp)}
    </h2>
    <p class="text-muted-foreground mt-0.5 text-xs tabular-nums">{facts}</p>
  </div>
  <div class="ml-auto flex min-w-0 items-center gap-1.5">
    <Button size="sm" onclick={onpaste} disabled={!text.trim()} class="h-7 min-w-0 gap-2 px-2.5">
      <span class="max-w-52 truncate">{pasteTarget ? `Paste to ${pasteTarget}` : 'Paste'}</span>
      <kbd class="font-mono text-[0.6875rem] opacity-80" aria-hidden="true">↵</kbd>
    </Button>
    <Button
      variant="outline"
      size="sm"
      class="h-7 px-2.5"
      onclick={() => historyStore.copy(text)}
      disabled={!text.trim()}
    >
      Copy
    </Button>
    {#if record.audioPath}
      <Button
        variant="outline"
        size="sm"
        class="h-7 px-2.5"
        onclick={redo}
        disabled={redoing}
        title="Transcribe again with the current model"
      >
        {redoing ? 'Redoing…' : 'Redo'}
      </Button>
    {/if}
    <Button
      variant="ghost"
      size="icon"
      class="text-muted-foreground size-7"
      onclick={() => ondelete(record)}
      aria-label="Delete"
      title="Delete"
    >
      <Trash2 class="size-3.5" />
    </Button>
  </div>
</div>

<div class="min-h-0 flex-1 overflow-y-auto px-5 py-4">
  {#if hasOriginal(record)}
    <div class="mb-3 flex items-center justify-end gap-2">
      <span class="text-muted-foreground text-xs">Showing:</span>
      <Segmented
        label="Text shown"
        size="sm"
        options={[
          { value: 'enhanced', label: record.enhanced ? 'Enhanced' : 'Final' },
          { value: 'original', label: 'Original' },
        ]}
        bind:value={() => (original ? 'original' : 'enhanced'), (v) => onoriginal(v === 'original')}
      />
    </div>
  {/if}
  {#if text.trim()}
    <p class="max-w-[58ch] text-sm leading-relaxed break-words whitespace-pre-wrap select-text">
      <Highlight {text} {query} />
    </p>
  {:else if record.rawText?.trim()}
    <p class="text-muted-foreground italic">Nothing left after tidying</p>
  {:else}
    <p class="text-muted-foreground italic">No words came back</p>
    <p class="text-muted-foreground mt-1 text-sm">Press Redo to transcribe the recording again.</p>
  {/if}
</div>

{#if record.audioPath}
  <AudioPlayer bind:this={player} audioPath={record.audioPath} />
{/if}
