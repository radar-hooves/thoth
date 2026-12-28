<script lang="ts">
  /**
   * The History window. It lives for the whole run and hides instead of closing,
   * so it re-reads whenever it is focused and whenever a dictation lands.
   */
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import * as AlertDialog from '@poodle64/ui/alert-dialog';
  import { Button } from '@poodle64/ui/button';
  import * as DropdownMenu from '@poodle64/ui/dropdown-menu';
  import { Segmented } from '@poodle64/ui/segmented';
  import Ellipsis from '@lucide/svelte/icons/ellipsis';
  import Upload from '@lucide/svelte/icons/upload';
  import ExportDialog from '../components/ExportDialog.svelte';
  import HistoryPane from '../components/HistoryPane.svelte';
  import InsightsPane from '../components/InsightsPane.svelte';
  import MeetingsPane from '../components/MeetingsPane.svelte';
  import WindowControls from '../components/WindowControls.svelte';
  import { configStore } from '../stores/config.svelte';
  import { historyStore } from '../stores/history.svelte';
  import { pipelineStore } from '../stores/pipeline.svelte';

  type Command = 'history' | 'statistics' | 'find' | 'transcribe' | 'export';

  const isMac = /Mac/.test(navigator.userAgent);
  const isLinux = /Linux/.test(navigator.userAgent);
  const showWindowControls = $derived(isLinux && !configStore.general.windowDecorations);

  let view = $state<'history' | 'statistics' | 'meetings'>('history');
  let meetingRecording = $state(false);
  $effect(() => {
    if (configStore.config.meetings.enabled) return;
    meetingRecording = false;
    if (view === 'meetings') view = 'history';
  });
  let pane = $state<HistoryPane>();
  let importOpen = $state(false);
  let dragging = $state(false);
  let meetings = $state<MeetingsPane>();
  let meetingDrop = $state(false);
  let droppingImages = false;
  let exportOpen = $state(false);
  let exportIds = $state.raw<string[]>([]);
  let clearOpen = $state(false);
  /** Bumped when Statistics should re-read. */
  let revision = $state(0);

  function refresh() {
    revision++;
    void historyStore.reload();
  }

  function exportRecords(ids: string[]) {
    exportIds = ids;
    exportOpen = true;
  }

  function run(command: Command) {
    if (command === 'export') return exportRecords([]);
    if (command === 'statistics') {
      view = 'statistics';
      return;
    }
    view = 'history';
    if (command === 'transcribe') pane?.openImport();
    else void pane?.focusSearch(command === 'find');
  }

  // macOS has these in its menu bar, which sends `history-command` itself.
  function onkeydown(event: KeyboardEvent) {
    if (isMac || !event.ctrlKey || event.defaultPrevented) return;
    if (event.key !== 'o' && event.key !== 'f') return;
    event.preventDefault();
    run(event.key === 'o' ? 'transcribe' : 'find');
  }

  onMount(() => {
    refresh();
    void pane?.refreshPasteTarget();
    const listeners = [
      listen<Command>('history-command', (event) => run(event.payload)),
      listen('pipeline-complete', refresh),
      listen('history-changed', refresh),
      getCurrentWindow().onFocusChanged(({ payload: focused }) => {
        if (!focused) return;
        refresh();
        void pane?.refreshPasteTarget();
      }),
      getCurrentWebviewWindow().onDragDropEvent(({ payload }) => {
        const over = payload.type === 'enter' || payload.type === 'over';
        // Images dropped on a meeting join it; anything else is audio to import.
        if (payload.type === 'enter') {
          droppingImages =
            view === 'meetings' && payload.paths.every((p) => /\.(png|jpe?g|gif|webp)$/i.test(p));
        }
        if (droppingImages) {
          meetingDrop = over;
          if (payload.type === 'drop') void meetings?.addPaths(payload.paths);
          return;
        }
        dragging = over;
        if (payload.type === 'leave') return;
        view = 'history';
        if (payload.type === 'drop' && payload.paths[0]) pane?.acceptDrop(payload.paths[0]);
      }),
    ];
    return () => listeners.forEach((l) => void l.then((unlisten) => unlisten()));
  });
</script>

<svelte:window {onkeydown} />

<div class="history-window bg-background text-foreground flex h-dvh flex-col overflow-hidden">
  <header
    data-tauri-drag-region="deep"
    class="border-border grid h-[52px] flex-none grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-2 border-b select-none"
  >
    <div class="min-w-0 pl-20 text-xs" aria-live="polite">
      {#if meetingRecording && view !== 'meetings'}
        <span class="text-destructive flex items-center gap-1.5">
          <span class="bg-destructive size-2 animate-pulse rounded-full"></span>
          Recording meeting
        </span>
      {:else if pipelineStore.isRecording}
        <span class="text-destructive flex items-center gap-1.5 tabular-nums">
          <span class="bg-destructive size-2 animate-pulse rounded-full"></span>
          Recording {pipelineStore.formattedDuration}
        </span>
      {:else if pipelineStore.isProcessing}
        <span class="text-muted-foreground">Processing…</span>
      {/if}
    </div>
    <Segmented
      label="View"
      options={[
        { value: 'history', label: 'History' },
        { value: 'statistics', label: 'Statistics' },
        ...(configStore.config.meetings.enabled ? [{ value: 'meetings', label: 'Meetings' }] : []),
      ]}
      bind:value={view}
    />
    <div class="flex items-center justify-end gap-2 pr-3">
      <Button
        variant="outline"
        size="sm"
        class={['h-7 gap-1.5', importOpen && view === 'history' && 'border-primary/40 bg-primary/15 text-primary']}
        onclick={() => run('transcribe')}
      >
        <Upload class="size-3.5" />
        Transcribe file…
      </Button>
      <DropdownMenu.Root>
        <DropdownMenu.Trigger
          aria-label="More"
          class="border-border hover:bg-muted focus-visible:ring-ring flex size-7 items-center justify-center rounded-md border focus-visible:ring-2 focus-visible:outline-none"
        >
          <Ellipsis class="size-4" />
        </DropdownMenu.Trigger>
        <DropdownMenu.Content align="end">
          <DropdownMenu.Item onclick={() => exportRecords([])}>Export…</DropdownMenu.Item>
          <DropdownMenu.Item
            variant="destructive"
            disabled={historyStore.total === 0}
            onclick={() => (clearOpen = true)}
          >
            Clear history…
          </DropdownMenu.Item>
          {#if !isMac}
            <DropdownMenu.Separator />
            <DropdownMenu.Item onclick={() => invoke('open_settings', { tab: null })}>
              Settings…
            </DropdownMenu.Item>
          {/if}
        </DropdownMenu.Content>
      </DropdownMenu.Root>
      {#if showWindowControls}
        <WindowControls />
      {/if}
    </div>
  </header>

  <div class={view === 'history' ? 'contents' : 'hidden'}>
    <HistoryPane
      bind:this={pane}
      bind:importOpen
      active={view === 'history'}
      {dragging}
      {isMac}
      onexport={exportRecords}
    />
  </div>
  {#if view === 'statistics'}
    <InsightsPane {revision} />
  {/if}
  {#if configStore.config.meetings.enabled}
    <div class={view === 'meetings' ? 'contents' : 'hidden'}>
      <MeetingsPane
        bind:this={meetings}
        bind:recording={meetingRecording}
        dropping={meetingDrop}
      />
    </div>
  {/if}
</div>

<ExportDialog bind:open={exportOpen} selectedIds={exportIds} />

<AlertDialog.Root bind:open={clearOpen}>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Clear all history?</AlertDialog.Title>
      <AlertDialog.Description>
        This permanently deletes all {historyStore.total.toLocaleString('en-AU')} transcription{historyStore.total ===
        1
          ? ''
          : 's'}. It cannot be undone.
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action
        variant="destructive"
        onclick={() => {
          clearOpen = false;
          void historyStore.removeAll();
        }}
      >
        Clear history
      </AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
