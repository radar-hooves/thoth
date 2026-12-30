<script lang="ts">
  /**
   * The History view: search and filters, the list, what is selected (or the
   * file import), and the footer. The Trash reuses the same two panes.
   */
  import { tick } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { toast } from 'svelte-sonner';
  import { Button } from '@poodle64/ui/button';
  import * as AlertDialog from '@poodle64/ui/alert-dialog';
  import { fileImport } from '../stores/file-import.svelte';
  import { historyStore, type TranscriptionRecord } from '../stores/history.svelte';
  import { formatTotalDuration } from '../utils/format';
  import {
    dayLabel,
    emptyLabel,
    filterRecords,
    hasOriginal,
    isFiltering,
    timeLabel,
    type HistoryFilter,
  } from '../utils/history';
  import AudioPlayer from './AudioPlayer.svelte';
  import HistoryDetail from './HistoryDetail.svelte';
  import HistoryList from './HistoryList.svelte';
  import HistoryToolbar from './HistoryToolbar.svelte';
  import TranscribePane from './TranscribePane.svelte';

  interface Props {
    /** False while Statistics is on screen: the keys are not ours then. */
    active: boolean;
    importOpen: boolean;
    dragging: boolean;
    isMac: boolean;
    onexport: (ids: string[]) => void;
  }

  let { active, importOpen = $bindable(), dragging, isMac, onexport }: Props = $props();

  const modKey = $derived(isMac ? '⌘' : 'Ctrl+');

  let inTrash = $state(false);
  let typed = $state('');
  let search = $state('');
  let filter = $state<HistoryFilter>('all');
  let from = $state('');
  let to = $state('');
  let checkedIds = $state.raw<ReadonlySet<string>>(new Set());
  let trashSelectedId = $state<string | null>(null);
  let pendingDelete = $state.raw<string[]>([]);
  let pendingPurge = $state<string | null>(null);
  let pasteTarget = $state<string | null>(null);
  /** The record whose original text is on screen. */
  let originalFor = $state<string | null>(null);
  let searchInput = $state<HTMLInputElement>();
  let player = $state<AudioPlayer>();

  const query = $derived({ text: search, filter, from, to, shortIds: historyStore.shortIds });
  const filtering = $derived(isFiltering(query));
  const items = $derived(
    inTrash ? historyStore.trash : filterRecords(historyStore.records, query)
  );
  const selectedId = $derived(inTrash ? trashSelectedId : historyStore.selectedId);
  const selected = $derived(items.find((r) => r.id === selectedId) ?? null);
  const quarantines = $derived(filter === 'short');
  const bulk = $derived(checkedIds.size > 0);
  // A file held over the window shows the drop zone; only a drop keeps it.
  const showImport = $derived(dragging || (importOpen && !inTrash));
  const original = $derived(!!selected && originalFor === selected.id && hasOriginal(selected));
  /** What Paste and ⌘C take: the selected record's text as shown. */
  const shownText = $derived.by(() => {
    if (inTrash || showImport || !selected) return '';
    return original ? selected.rawText! : selected.text;
  });

  function select(id: string | null) {
    if (inTrash) trashSelectedId = id;
    else historyStore.select(id);
  }

  // What is selected is always something on screen.
  $effect(() => {
    if (items.length && !items.some((r) => r.id === selectedId)) select(items[0]!.id);
  });

  // A search or filter counts and finds across everything, not the loaded pages.
  $effect(() => {
    if (filtering && historyStore.hasMore) void historyStore.loadAll();
  });

  $effect(() => {
    if (filter === 'short' && historyStore.total >= 0) void historyStore.loadShort();
  });

  $effect(() => {
    void [search, filter, from, to, inTrash];
    checkedIds = new Set();
  });

  let debounce: ReturnType<typeof setTimeout>;
  function searchSoon() {
    clearTimeout(debounce);
    debounce = setTimeout(searchNow, 300);
  }
  function searchNow() {
    clearTimeout(debounce);
    search = typed;
  }
  function clearSearch() {
    typed = '';
    searchNow();
    searchInput?.focus();
  }

  export async function focusSearch(selectAll = false): Promise<void> {
    inTrash = false;
    if (fileImport.phase === 'idle') importOpen = false;
    await tick();
    searchInput?.focus();
    if (selectAll) searchInput?.select();
  }

  export function openImport(): void {
    inTrash = false;
    importOpen = true;
    void fileImport.pick();
  }

  export function acceptDrop(path: string): void {
    inTrash = false;
    importOpen = true;
    void fileImport.start(path);
  }

  export async function refreshPasteTarget(): Promise<void> {
    try {
      pasteTarget = (await invoke<string | null>('paste_target')) ?? null;
    } catch {
      pasteTarget = null;
    }
  }

  let pasting = false;
  async function paste() {
    if (pasting) return;
    pasting = true;
    try {
      // Settle the search first, so Enter never pastes what it is about to filter out.
      searchNow();
      if (filtering) await historyStore.loadAll();
      await tick();
      if (!shownText.trim()) return;
      await invoke('paste_to_previous_app', { text: shownText });
    } catch (e) {
      toast.error(`Could not paste: ${e}`);
    } finally {
      pasting = false;
    }
  }

  async function view(id: string | null) {
    typed = search = from = to = '';
    filter = 'all';
    await historyStore.reload();
    if (id) historyStore.select(id);
    importOpen = false;
    fileImport.dismiss();
  }

  function pick(item: TranscriptionRecord, event: MouseEvent) {
    importOpen = false;
    if (!inTrash && (event.metaKey || event.ctrlKey)) {
      const next = new Set(checkedIds);
      if (!next.delete(item.id)) next.add(item.id);
      checkedIds = next;
    } else if (!inTrash && event.shiftKey && selectedId) {
      const ends = [selectedId, item.id].map((id) => items.findIndex((r) => r.id === id));
      const range = items.slice(Math.min(...ends), Math.max(...ends) + 1);
      checkedIds = new Set([...checkedIds, ...range.map((r) => r.id)]);
    } else {
      select(item.id);
    }
  }

  function move(to: number) {
    const next = items[Math.max(0, Math.min(items.length - 1, to))];
    if (!next) return;
    importOpen = false;
    select(next.id);
    if (to >= items.length - 1 && !inTrash && !filtering) void historyStore.loadMore();
  }

  function requestDelete(item: TranscriptionRecord) {
    if (inTrash) pendingPurge = item.id;
    else pendingDelete = [item.id];
  }

  async function confirmDelete() {
    const ids = pendingDelete;
    pendingDelete = [];
    const at = items.findIndex((r) => r.id === selectedId);
    const survivor = [...items.slice(at), ...items.slice(0, at).reverse()].find(
      (r) => !ids.includes(r.id)
    );
    const done = quarantines ? await historyStore.quarantine(ids) : await historyStore.remove(ids);
    if (!done) return;
    checkedIds = new Set();
    select(survivor?.id ?? null);
    const what = `${ids.length} transcription${ids.length === 1 ? '' : 's'}`;
    toast.success(quarantines ? `Moved ${what} to Trash` : `Deleted ${what}`);
  }

  function onkeydown(event: KeyboardEvent) {
    if (!active || event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
    const target = event.target as HTMLElement;
    if (target.closest('[role="dialog"], [role="alertdialog"], [role="menu"]')) return;
    const inSearch = target === searchInput;
    const typing = !inSearch && target.matches('input, textarea, select');
    const inList = !!target.closest('[role="listbox"]');
    const free = target === document.body || inList || inSearch;
    const mod = event.metaKey || event.ctrlKey;
    const at = items.findIndex((r) => r.id === selectedId);

    if (event.key === 'Escape') {
      if (typed) clearSearch();
      else if (bulk) checkedIds = new Set();
      else return;
    } else if (typing) {
      return;
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      searchNow();
      move(at + (event.key === 'ArrowDown' ? 1 : -1));
    } else if (inList && (event.key === 'Home' || event.key === 'End')) {
      move(event.key === 'Home' ? 0 : items.length - 1);
    } else if (event.key === 'Enter' && free && !mod && !event.repeat && !inTrash) {
      void paste();
    } else if (event.key === ' ' && free && !showImport && !(inSearch && typed)) {
      player?.toggle();
    } else if (mod && event.key === 'a' && !inSearch && !inTrash) {
      void historyStore.loadAll().then(() => (checkedIds = new Set(items.map((r) => r.id))));
    } else if ((event.key === 'Backspace' || event.key === 'Delete') && bulk && !inSearch) {
      pendingDelete = [...checkedIds];
    } else {
      return;
    }
    event.preventDefault();
  }

  /** ⌘C takes the text on screen, unless something is selected to copy. */
  function copyable(): string | null {
    const focus = document.activeElement;
    if (!active || !shownText.trim()) return null;
    if (window.getSelection()?.toString()) return null;
    if (focus instanceof HTMLInputElement && focus.selectionStart !== focus.selectionEnd) {
      return null;
    }
    return focus?.closest('[role="dialog"], [role="alertdialog"]') ? null : shownText;
  }

  $effect(() => {
    const oncopy = (event: ClipboardEvent) => {
      const text = copyable();
      if (text === null) return;
      event.preventDefault();
      event.clipboardData?.setData('text/plain', text);
      toast.success('Copied to clipboard');
    };
    // WebKit fires `copy` with nothing selected only when `beforecopy` is claimed.
    const onbeforecopy = (event: Event) => {
      if (copyable() !== null) event.preventDefault();
    };
    document.addEventListener('copy', oncopy);
    document.addEventListener('beforecopy', onbeforecopy);
    return () => {
      document.removeEventListener('copy', oncopy);
      document.removeEventListener('beforecopy', onbeforecopy);
    };
  });

  const hints = $derived.by(() => {
    if (inTrash) return [['↑↓', 'Select'], ['Space', 'Play']];
    const last = typed ? ['Esc', 'Clear search'] : [`${modKey}O`, 'Transcribe file'];
    return [
      ['↑↓', 'Select'],
      ['↵', pasteTarget ? `Paste to ${pasteTarget}` : 'Paste'],
      [`${modKey}C`, 'Copy'],
      ...(showImport ? [] : [['Space', 'Play']]),
      last,
    ];
  });
</script>

<svelte:window {onkeydown} />

{#snippet bulkActions()}
  <span class="text-primary text-[0.8125rem] font-semibold">{checkedIds.size} selected</span>
  <Button variant="outline" size="sm" class="h-7" onclick={() => onexport([...checkedIds])}>
    Export
  </Button>
  <Button variant="destructive" size="sm" class="h-7" onclick={() => (pendingDelete = [...checkedIds])}>
    {quarantines ? 'Move to Trash' : 'Delete'}
  </Button>
  <Button variant="ghost" size="sm" class="h-7" onclick={() => (checkedIds = new Set())}>Cancel</Button>
{/snippet}

<div class="flex min-h-0 flex-1 flex-col">
  <div class="border-border/60 flex h-[42px] flex-none items-center justify-between gap-3 border-b px-3.5">
    {#if inTrash}
      <h2 class="text-[0.8125rem] font-semibold">Trash</h2>
      <span class="text-muted-foreground text-xs">Recordings here can be restored</span>
    {:else}
      <HistoryToolbar
        bind:value={typed}
        bind:filter
        bind:from
        bind:to
        bind:input={searchInput}
        matches={search ? items.length : null}
        {modKey}
        onsearch={searchSoon}
        onclear={clearSearch}
        actions={bulk ? bulkActions : undefined}
      />
    {/if}
  </div>

  <div class="flex min-h-0 flex-1">
    <aside class="border-border w-[300px] flex-none border-r">
      <HistoryList
        {items}
        query={inTrash ? '' : search}
        matches={!inTrash && search.trim() !== ''}
        {selectedId}
        {checkedIds}
        emptyText={inTrash ? 'The Trash is empty.' : filtering ? 'No matches' : 'No dictations yet'}
        hasMore={!inTrash && !filtering && historyStore.hasMore}
        deleteLabel={inTrash ? 'Delete permanently' : quarantines ? 'Move to Trash' : 'Delete'}
        onpick={pick}
        oncopy={(item) => historyStore.copy(item.text)}
        ondelete={requestDelete}
        onmore={() => historyStore.loadMore()}
      />
    </aside>

    <main class="flex min-w-0 flex-1 flex-col">
      {#if showImport}
        <TranscribePane {dragging} onview={view} />
      {:else if selected && inTrash}
        <div class="border-border/60 flex flex-wrap items-center justify-between gap-2 border-b px-5 py-3">
          <div>
            <h2 class="text-[0.8125rem] font-semibold">
              {dayLabel(selected.timestamp)}, {timeLabel(selected.timestamp)}
            </h2>
            <p class="text-muted-foreground mt-0.5 text-xs">{formatTotalDuration(selected.duration)}</p>
          </div>
          <div class="ml-auto flex gap-1.5">
            <Button size="sm" class="h-7" onclick={() => historyStore.restore(selected.id)}>
              Restore
            </Button>
            <Button
              variant="outline"
              size="sm"
              class="text-destructive h-7"
              onclick={() => (pendingPurge = selected.id)}
            >
              Delete permanently
            </Button>
          </div>
        </div>
        <div class="min-h-0 flex-1 overflow-y-auto px-5 py-4">
          <p class="max-w-[58ch] text-sm leading-relaxed select-text">
            {selected.text || emptyLabel(selected)}
          </p>
        </div>
        {#if selected.audioPath}
          <AudioPlayer bind:this={player} audioPath={selected.audioPath} />
        {/if}
      {:else if selected}
        <HistoryDetail
          record={selected}
          query={search}
          text={shownText}
          {original}
          onoriginal={(on) => (originalFor = on ? selected.id : null)}
          bind:player
          {pasteTarget}
          onpaste={paste}
          ondelete={requestDelete}
        />
      {:else}
        <div class="text-muted-foreground m-auto max-w-72 p-6 text-center text-[0.8125rem]">
          {#if inTrash}
            Nothing in the Trash.
          {:else if filtering}
            Nothing matches. Clear the search or choose All.
          {:else}
            Press your record key and speak, or transcribe a file. What you dictate is kept here.
          {/if}
        </div>
      {/if}
    </main>
  </div>

  <footer
    class="bg-card border-border/60 text-muted-foreground flex h-8 flex-none items-center justify-between gap-3 overflow-hidden border-t px-4 text-xs whitespace-nowrap"
  >
    <div class="flex items-center gap-1 tabular-nums">
      {#if inTrash}
        <button type="button" class="hover:text-foreground" onclick={() => (inTrash = false)}>
          ← History
        </button>
      {:else}
        <span>
          {filtering ? `${items.length.toLocaleString('en-AU')} of ` : ''}{historyStore.total.toLocaleString(
            'en-AU'
          )} dictation{historyStore.total === 1 ? '' : 's'} ·
        </span>
        <button
          type="button"
          class="hover:text-foreground"
          onclick={() => {
            inTrash = true;
            importOpen = false;
          }}
        >
          Trash ({historyStore.trash.length})
        </button>
      {/if}
    </div>
    <ul class="flex min-w-0 items-center gap-2.5 overflow-hidden" aria-label="Keys">
      {#each hints as [key, label] (key)}
        <li class="flex items-center gap-1">
          <kbd class="bg-muted border-border-strong text-foreground rounded border px-1.5 font-mono text-[0.6875rem]">
            {key}
          </kbd>
          <span class="max-w-36 truncate">{label}</span>
        </li>
      {/each}
    </ul>
  </footer>
</div>

<AlertDialog.Root
  open={pendingDelete.length > 0}
  onOpenChange={(open) => {
    if (!open) pendingDelete = [];
  }}
>
  <AlertDialog.Content>
    <AlertDialog.Header>
      {@const many = pendingDelete.length > 1}
      <AlertDialog.Title>
        {quarantines ? 'Move' : 'Delete'}
        {many ? `${pendingDelete.length} transcriptions` : 'this transcription'}{quarantines
          ? ' to Trash'
          : ''}?
      </AlertDialog.Title>
      <AlertDialog.Description>
        {quarantines
          ? 'You can restore from the Trash. Audio files are moved, not deleted.'
          : 'This cannot be undone.'}
      </AlertDialog.Description>
    </AlertDialog.Header>
    {#if pendingDelete.length === 1}
      {@const doomed = items.find((r) => r.id === pendingDelete[0])}
      <div class="bg-muted text-muted-foreground rounded-md px-3 py-2 text-sm italic">
        <p class="line-clamp-3">{doomed?.text || emptyLabel(doomed)}</p>
      </div>
    {/if}
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action variant="destructive" onclick={confirmDelete}>
        {quarantines ? 'Move to Trash' : 'Delete'}
      </AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>

<AlertDialog.Root
  open={pendingPurge !== null}
  onOpenChange={(open) => {
    if (!open) pendingPurge = null;
  }}
>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Delete this recording permanently?</AlertDialog.Title>
      <AlertDialog.Description>
        Its audio and transcription are removed for good; this cannot be undone.
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action
        variant="destructive"
        onclick={() => {
          const id = pendingPurge;
          pendingPurge = null;
          if (id) void historyStore.purge(id);
        }}
      >
        Delete permanently
      </AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
