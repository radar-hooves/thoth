<script lang="ts">
  import { Checkbox } from '@poodle64/ui/checkbox';
  import * as ContextMenu from '@poodle64/ui/context-menu';
  import type { TranscriptionRecord } from '../stores/history.svelte';
  import { formatTotalDuration } from '../utils/format';
  import { isImport, previewText, timeLabel } from '../utils/history';
  import Highlight from './Highlight.svelte';

  interface Props {
    item: TranscriptionRecord;
    query?: string;
    selected: boolean;
    checked: boolean;
    bulkMode: boolean;
    onpick: (item: TranscriptionRecord, event: MouseEvent) => void;
    oncopy: (item: TranscriptionRecord) => void;
    ondelete: (item: TranscriptionRecord) => void;
    deleteLabel: string;
  }

  let {
    item,
    query = '',
    selected,
    checked,
    bulkMode,
    onpick,
    oncopy,
    ondelete,
    deleteLabel,
  }: Props = $props();

  const preview = $derived(previewText(item.text, query));
</script>

<ContextMenu.Root>
  <ContextMenu.Trigger>
    {#snippet child({ props })}
      <div
        {...props}
        id="record-{item.id}"
        role="option"
        aria-selected={selected}
        tabindex="-1"
        class={[
          'mx-1.5 my-0.5 flex cursor-default gap-2 rounded-md border px-2.5 py-2 outline-none select-none',
          selected ? 'border-primary/40 bg-primary/15' : 'hover:bg-muted/50 border-transparent',
          checked && !selected && 'bg-primary/10',
        ]}
        onclick={(event) => onpick(item, event)}
      >
        {#if bulkMode}
          <Checkbox {checked} class="pointer-events-none mt-0.5" tabindex={-1} />
        {/if}
        <div class="flex min-w-0 flex-1 flex-col gap-1">
          <div class="flex items-start gap-2">
            <p class="line-clamp-2 min-w-0 flex-1 text-[0.8125rem] leading-snug break-words">
              {#if preview}
                <Highlight text={preview} {query} />
              {:else if item.rawText?.trim()}
                <span class="text-muted-foreground italic">Nothing left after tidying</span>
              {:else}
                <span class="text-muted-foreground italic">No words came back</span>
              {/if}
            </p>
            {#if selected && query.trim()}
              <kbd
                class="bg-muted border-border-strong text-foreground flex-none rounded border px-1.5 font-mono text-[0.6875rem]"
                aria-hidden="true"
              >
                ↵
              </kbd>
            {/if}
          </div>
          <div class="text-muted-foreground flex items-center justify-between text-[0.71875rem]">
            <span class="tabular-nums">
              {timeLabel(item.timestamp)}{item.duration > 0
                ? ` · ${formatTotalDuration(item.duration)}`
                : ''}
            </span>
            {#if isImport(item.audioPath)}
              <span class="border-border-strong bg-muted text-foreground rounded-full border px-2 font-semibold">File</span>
            {:else if item.enhanced}
              <span class="border-primary/40 bg-primary/15 text-primary rounded-full border px-2 font-semibold">AI</span>
            {/if}
          </div>
        </div>
      </div>
    {/snippet}
  </ContextMenu.Trigger>
  <ContextMenu.Content>
    <ContextMenu.Item onclick={() => oncopy(item)} disabled={!preview}>Copy</ContextMenu.Item>
    <ContextMenu.Item variant="destructive" onclick={() => ondelete(item)}>
      {deleteLabel}
    </ContextMenu.Item>
  </ContextMenu.Content>
</ContextMenu.Root>
