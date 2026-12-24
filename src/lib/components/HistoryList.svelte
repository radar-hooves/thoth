<script lang="ts">
  import { tick } from 'svelte';
  import type { TranscriptionRecord } from '../stores/history.svelte';
  import { dayLabel } from '../utils/history';
  import HistoryItem from './HistoryItem.svelte';

  interface Props {
    items: TranscriptionRecord[];
    query?: string;
    /** One "Matches" heading instead of a heading per day. */
    matches?: boolean;
    selectedId: string | null;
    checkedIds: ReadonlySet<string>;
    emptyText: string;
    hasMore?: boolean;
    deleteLabel: string;
    onpick: (item: TranscriptionRecord, event: MouseEvent) => void;
    oncopy: (item: TranscriptionRecord) => void;
    ondelete: (item: TranscriptionRecord) => void;
    onmore?: () => void;
  }

  let {
    items,
    query = '',
    matches = false,
    selectedId,
    checkedIds,
    emptyText,
    hasMore = false,
    deleteLabel,
    onpick,
    oncopy,
    ondelete,
    onmore,
  }: Props = $props();

  const STEP = 100;
  let limit = $state(STEP);
  let container = $state<HTMLDivElement>();

  // Rows render in steps; the selected one is always among them.
  const selectedIndex = $derived(items.findIndex((r) => r.id === selectedId));
  const shown = $derived(items.slice(0, Math.max(limit, selectedIndex + 1)));

  $effect(() => {
    if (!selectedId) return;
    void tick().then(() =>
      container?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' })
    );
  });

  function onscroll() {
    if (!container) return;
    if (container.scrollHeight - container.scrollTop - container.clientHeight > 200) return;
    if (shown.length < items.length) limit = shown.length + STEP;
    else if (hasMore) onmore?.();
  }

  const heading = (index: number): string | null => {
    if (matches) return index === 0 ? 'Matches' : null;
    const label = dayLabel(shown[index]!.timestamp);
    return index > 0 && dayLabel(shown[index - 1]!.timestamp) === label ? null : label;
  };
</script>

<div
  class="focus-visible:ring-ring h-full overflow-y-auto py-1.5 focus-visible:ring-1 focus-visible:outline-none focus-visible:ring-inset"
  bind:this={container}
  {onscroll}
  role="listbox"
  aria-label="Transcription history"
  aria-activedescendant={selectedId ? `record-${selectedId}` : undefined}
  tabindex="0"
>
  {#each shown as item, index (item.id)}
    {@const title = heading(index)}
    {#if title}
      <div
        class="text-muted-foreground px-3.5 pt-1.5 pb-1 text-[0.6875rem] font-semibold tracking-wider uppercase"
        role="presentation"
      >
        {title}
      </div>
    {/if}
    <HistoryItem
      {item}
      {query}
      selected={item.id === selectedId}
      checked={checkedIds.has(item.id)}
      bulkMode={checkedIds.size > 0}
      {onpick}
      {oncopy}
      {ondelete}
      {deleteLabel}
    />
  {:else}
    <p class="text-muted-foreground px-5 py-8 text-center text-[0.8125rem]">{emptyText}</p>
  {/each}
</div>
