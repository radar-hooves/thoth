<script lang="ts">
  import type { Snippet } from 'svelte';
  import * as Popover from '@poodle64/ui/popover';
  import Search from '@lucide/svelte/icons/search';
  import X from '@lucide/svelte/icons/x';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import type { HistoryFilter } from '../utils/history';
  import DateRangePicker from './DateRangePicker.svelte';

  interface Props {
    value: string;
    filter: HistoryFilter;
    from: string;
    to: string;
    /** Null while there is no search to count. */
    matches: number | null;
    modKey: string;
    input?: HTMLInputElement;
    onsearch: () => void;
    onclear: () => void;
    /** Takes the pills' place while records are ticked. */
    actions?: Snippet;
  }

  let {
    value = $bindable(),
    filter = $bindable(),
    from = $bindable(),
    to = $bindable(),
    matches,
    modKey,
    input = $bindable(),
    onsearch,
    onclear,
    actions,
  }: Props = $props();

  const PILLS: { value: HistoryFilter; label: string }[] = [
    { value: 'all', label: 'All' },
    { value: 'enhanced', label: 'Enhanced' },
    { value: 'files', label: 'Files' },
    { value: 'short', label: 'Short' },
  ];

  const pill =
    'focus-visible:ring-ring h-6 rounded-full border px-2.5 text-xs font-medium focus-visible:ring-2 focus-visible:outline-none';
  const on = 'border-primary/40 bg-primary/15 text-primary font-semibold';
</script>

<div
  class="bg-card border-border focus-within:border-primary focus-within:ring-primary/20 flex h-7 w-[276px] min-w-0 items-center gap-2 rounded-md border px-2 focus-within:ring-2"
>
  <Search class="text-muted-foreground size-3.5 flex-none" />
  <input
    bind:this={input}
    bind:value
    oninput={onsearch}
    type="text"
    placeholder="Search dictations…"
    aria-label="Search dictations"
    autocomplete="off"
    spellcheck="false"
    class="placeholder:text-muted-foreground min-w-0 flex-1 bg-transparent text-[0.8125rem] outline-none"
  />
  {#if value}
    {#if matches !== null}
      <span class="bg-muted text-muted-foreground rounded-full px-2 text-[0.6875rem] whitespace-nowrap">
        {matches} match{matches === 1 ? '' : 'es'}
      </span>
    {/if}
    <button type="button" onclick={onclear} aria-label="Clear search" class="text-muted-foreground">
      <X class="size-3.5" />
    </button>
  {:else}
    <kbd class="bg-muted border-border-strong rounded border px-1.5 font-mono text-[0.6875rem]">
      {modKey}F
    </kbd>
  {/if}
</div>

{#if actions}
  <div class="flex flex-none items-center gap-1.5">{@render actions()}</div>
{:else}
  <div class="flex flex-none items-center gap-1.5" role="group" aria-label="Filter">
    {#each PILLS as option (option.value)}
      <button
        type="button"
        class={[pill, filter === option.value ? on : 'text-muted-foreground border-transparent']}
        aria-pressed={filter === option.value}
        onclick={() => (filter = option.value)}
      >
        {option.label}
      </button>
    {/each}
    <Popover.Root>
      <Popover.Trigger class={[pill, 'flex items-center gap-1', from || to ? on : 'bg-card border-border']}>
        Date
        <ChevronDown class="size-3" />
      </Popover.Trigger>
      <Popover.Content align="end" class="w-[23rem] p-3">
        <DateRangePicker bind:fromDate={from} bind:toDate={to} />
      </Popover.Content>
    </Popover.Root>
  </div>
{/if}
