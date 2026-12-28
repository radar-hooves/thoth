<script lang="ts">
  /**
   * The Meetings view: record a call, watch the transcript, and turn it into
   * notes. Mounted whenever Meetings are on, so no live line is missed.
   */
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { writeText } from '@tauri-apps/plugin-clipboard-manager';
  import { toast } from 'svelte-sonner';
  import * as AlertDialog from '@poodle64/ui/alert-dialog';
  import { Button } from '@poodle64/ui/button';
  import { Input } from '@poodle64/ui/input';
  import { Segmented } from '@poodle64/ui/segmented';
  import CompactSelect from '../windows/settings/CompactSelect.svelte';
  import {
    addSegment,
    byFolder,
    clock,
    markdownBlocks,
    transcriptMarkdown,
    type Meeting,
    type MeetingSegment,
  } from '../utils/meeting';

  interface Props {
    /** The meeting being recorded, for the window header. */
    recording?: boolean;
  }

  let { recording = $bindable(false) }: Props = $props();

  interface NoteOptions {
    templates: string[];
    templatesDir: string;
    remoteEndpoint: string | null;
  }

  let meetings = $state.raw<Meeting[]>([]);
  let selectedId = $state<string | null>(null);
  let segments = $state.raw<MeetingSegment[]>([]);
  let notes = $state<string | null>(null);
  let activeId = $state<string | null>(null);
  let transcribing = $state.raw<string[]>([]);
  let writing = $state.raw<string[]>([]);
  let options = $state.raw<NoteOptions | null>(null);
  let template = $state('');
  let view = $state<'transcript' | 'notes'>('transcript');
  let raw = $state(false);
  let busy = $state(false);
  let deleting = $state.raw<Meeting | null>(null);
  let sending = $state.raw<{ id: string; endpoint: string } | null>(null);

  /** The meeting being moved, or the folder being renamed. */
  let filing = $state.raw<{ meeting: Meeting } | { folder: string } | null>(null);
  let folderName = $state('');
  let modelProblem = $state<string | null>(null);

  const grouped = $derived(byFolder(meetings));
  const selected = $derived(meetings.find((m) => m.id === selectedId) ?? null);
  const unfinished = $derived(
    !!selected && (selected.id === activeId || transcribing.includes(selected.id))
  );
  $effect(() => {
    recording = activeId !== null;
  });

  async function attempt(what: string, action: () => Promise<void>) {
    try {
      await action();
    } catch (e) {
      toast.error(`Could not ${what}: ${e}`);
    }
  }

  async function select(id: string | null) {
    selectedId = id;
    segments = [];
    notes = null;
    view = 'transcript';
    if (!id) return;
    await attempt('open the meeting', async () => {
      const [detail, saved] = await Promise.all([
        invoke<{ segments: MeetingSegment[] }>('meeting_get', { id }),
        invoke<string | null>('meeting_notes', { id }),
      ]);
      if (selectedId !== id) return;
      segments = detail.segments.reduce(addSegment, segments);
      notes = saved;
      if (saved) view = 'notes';
    });
  }

  async function refresh() {
    await attempt('load meetings', async () => {
      const [list, status, found] = await Promise.all([
        invoke<Meeting[]>('meeting_list'),
        invoke<{ active: string | null; transcribing: string[] }>('meeting_status'),
        invoke<NoteOptions>('meeting_note_options'),
      ]);
      meetings = list;
      activeId = status.active;
      transcribing = status.transcribing;
      options = found;
      if (!found.templates.includes(template)) template = found.templates[0] ?? '';
      if (!list.some((m) => m.id === selectedId)) await select(status.active ?? list[0]?.id ?? null);
    });
  }

  async function toggleRecording() {
    busy = true;
    await attempt(activeId ? 'stop the meeting' : 'start the meeting', async () => {
      if (activeId) {
        await invoke('meeting_stop');
        await refresh();
      } else {
        const meeting = await invoke<Meeting>('meeting_start');
        await refresh();
        await select(meeting.id);
      }
    });
    busy = false;
  }

  async function remove() {
    const id = deleting!.id;
    deleting = null;
    await attempt('delete the meeting', async () => {
      await invoke('meeting_delete', { id });
      await refresh();
    });
  }

  function openFiling(target: NonNullable<typeof filing>) {
    folderName = 'folder' in target ? target.folder : '';
    filing = target;
  }

  /** A null or blank name takes the meeting, or the whole folder, out. */
  async function file(to: string | null) {
    const target = filing!;
    filing = null;
    await attempt('change the folder', async () => {
      if ('folder' in target) {
        await invoke('meeting_rename_folder', { from: target.folder, to });
      } else {
        await invoke('meeting_set_folder', { id: target.meeting.id, folder: to });
      }
      await refresh();
    });
  }

  /** Asks again each time: the model settings may have changed. */
  async function writeNotes() {
    const id = selectedId!;
    await attempt('write the notes', async () => {
      modelProblem = await invoke<string | null>('meeting_model_problem');
      if (modelProblem) return;
      options = await invoke<NoteOptions>('meeting_note_options');
      if (options.remoteEndpoint) sending = { id, endpoint: options.remoteEndpoint };
      else await generate(id, null);
    });
  }

  async function generate(id: string, confirmedEndpoint: string | null) {
    sending = null;
    writing = [...writing, id];
    await attempt('write the notes', async () => {
      const text = await invoke<string>('meeting_generate_notes', {
        id,
        template,
        confirmedEndpoint,
      });
      if (selectedId === id) {
        notes = text;
        view = 'notes';
      }
    });
    writing = writing.filter((w) => w !== id);
  }

  async function copy() {
    const text = view === 'notes' ? notes! : transcriptMarkdown(selected!.title, segments);
    await attempt('copy', async () => {
      await writeText(text);
      toast.success('Copied as Markdown');
    });
  }

  onMount(() => {
    void refresh();
    const listeners = [
      listen<MeetingSegment & { meetingId: string }>('meeting-segment', ({ payload }) => {
        const { meetingId, ...segment } = payload;
        if (meetingId === selectedId) segments = addSegment(segments, segment);
        else if (!meetings.some((m) => m.id === meetingId)) void refresh();
      }),
      listen<string>('meeting-transcribed', ({ payload }) => {
        transcribing = transcribing.filter((id) => id !== payload);
      }),
      // Started or stopped from the call-detection dialog.
      listen<string | null>('meeting-changed', async ({ payload }) => {
        await refresh();
        if (payload) await select(payload);
      }),
      // A meeting may have started or ended without this window.
      getCurrentWindow().onFocusChanged(({ payload: focused }) => {
        if (focused) void refresh();
      }),
    ];
    return () => listeners.forEach((l) => void l.then((unlisten) => unlisten()));
  });
</script>

{#snippet row(meeting: Meeting)}
  <li>
    <button
      type="button"
      class={[
        'hover:bg-muted focus-visible:ring-ring w-full rounded-md px-2 py-1.5 text-left text-sm focus-visible:ring-2 focus-visible:outline-none',
        meeting.id === selectedId && 'bg-muted',
      ]}
      aria-current={meeting.id === selectedId}
      onclick={() => select(meeting.id)}
    >
      <span class="block truncate">{meeting.title}</span>
      {#if meeting.id === activeId}
        <span class="text-destructive text-xs">Recording</span>
      {:else if transcribing.includes(meeting.id)}
        <span class="text-muted-foreground text-xs">Transcribing…</span>
      {/if}
    </button>
  </li>
{/snippet}

<div class="flex min-h-0 flex-1">
  <aside class="border-border flex w-64 flex-none flex-col border-r">
    <div class="border-border space-y-2 border-b p-3">
      <Button
        class="w-full"
        variant={activeId ? 'destructive' : 'default'}
        disabled={busy}
        onclick={toggleRecording}
      >
        {activeId ? 'Stop recording' : 'Record meeting'}
      </Button>
      <p class="text-muted-foreground text-xs">Tell others you are recording.</p>
    </div>
    <div class="min-h-0 flex-1 overflow-y-auto p-1">
      <ul>
        {#each grouped.unfiled as meeting (meeting.id)}
          {@render row(meeting)}
        {/each}
      </ul>
      {#each grouped.folders as folder (folder.name)}
        <details open>
          <summary
            class="text-muted-foreground focus-visible:ring-ring cursor-pointer rounded-md px-2 py-1.5 text-xs font-semibold focus-visible:ring-2 focus-visible:outline-none"
          >
            {folder.name} ({folder.meetings.length})
          </summary>
          <ul class="pl-2">
            {#each folder.meetings as meeting (meeting.id)}
              {@render row(meeting)}
            {/each}
          </ul>
          <Button
            variant="ghost"
            size="sm"
            class="text-muted-foreground ml-2 text-xs"
            onclick={() => openFiling({ folder: folder.name })}
          >
            Rename folder
          </Button>
        </details>
      {/each}
      {#if meetings.length === 0}
        <p class="text-muted-foreground p-2 text-sm">No meetings yet.</p>
      {/if}
    </div>
  </aside>

  <section class="flex min-w-0 flex-1 flex-col">
    {#if selected}
      <div class="border-border flex flex-wrap items-center gap-2 border-b p-2">
        <Segmented
          size="sm"
          label="Show"
          options={[
            { value: 'transcript', label: 'Transcript' },
            { value: 'notes', label: 'Notes' },
          ]}
          bind:value={view}
        />
        {#if view === 'notes' && notes}
          <Button variant="ghost" size="sm" aria-pressed={raw} onclick={() => (raw = !raw)}>
            {raw ? 'Rendered' : 'Raw Markdown'}
          </Button>
        {/if}
        <div class="ml-auto flex items-center gap-2">
          <Button
            variant="outline"
            size="sm"
            disabled={view === 'notes' ? !notes : segments.length === 0}
            onclick={copy}
          >
            Copy
          </Button>
          <Button variant="outline" size="sm" onclick={() => openFiling({ meeting: selected })}>
            Move
          </Button>
          <Button
            variant="outline"
            size="sm"
            disabled={selected.id === activeId}
            onclick={() => (deleting = selected)}
          >
            Delete
          </Button>
        </div>
      </div>

      <div class="min-h-0 flex-1 overflow-y-auto p-4 text-sm select-text">
        {#if view === 'transcript'}
          <div class="space-y-2" aria-live="polite">
            {#each segments as segment (`${segment.track}:${segment.start}`)}
              <p>
                <span class="text-muted-foreground tabular-nums">{clock(segment.start)}</span>
                <span class={['font-semibold', segment.track === 'me' && 'text-primary']}>
                  {segment.track === 'me' ? 'Me' : 'Them'}
                </span>
                {segment.text}
              </p>
            {:else}
              <p class="text-muted-foreground">
                {unfinished ? 'Listening… lines appear after each pause.' : 'No speech was heard.'}
              </p>
            {/each}
          </div>
        {:else if !notes}
          <p class="text-muted-foreground">No notes yet. Pick a template below.</p>
        {:else if raw}
          <pre class="font-mono text-xs whitespace-pre-wrap">{notes}</pre>
        {:else}
          <div class="space-y-1.5">
            {#each markdownBlocks(notes) as block, i (i)}
              <svelte:element
                this={block.kind === 'heading' ? 'h3' : 'p'}
                class={[
                  block.kind === 'heading' && 'pt-3 text-base font-semibold',
                  block.kind === 'item' && 'pl-4 -indent-3',
                ]}
              >
                {#if block.kind === 'item'}<span aria-hidden="true">• </span>{/if}
                {#each block.runs as run, j (j)}
                  {#if j % 2}<strong>{run}</strong>{:else}{run}{/if}
                {/each}
              </svelte:element>
            {/each}
          </div>
        {/if}
      </div>

      <div class="border-border flex flex-wrap items-center gap-2 border-t p-2">
        <CompactSelect
          label="Notes template"
          value={template}
          options={(options?.templates ?? []).map((t) => ({ value: t, label: t }))}
          onchange={(value) => (template = value)}
        />
        <Button
          size="sm"
          disabled={unfinished || segments.length === 0 || writing.includes(selected.id)}
          onclick={writeNotes}
        >
          {writing.includes(selected.id) ? 'Writing notes…' : notes ? 'Rewrite notes' : 'Write notes'}
        </Button>
        {#if options}
          <span class="text-muted-foreground min-w-0 truncate text-xs" title={options.templatesDir}>
            Your own templates: {options.templatesDir}
          </span>
        {/if}
      </div>
    {:else}
      <p class="text-muted-foreground m-auto text-sm">Record a meeting to see its transcript.</p>
    {/if}
  </section>
</div>

<AlertDialog.Root bind:open={() => deleting !== null, (open) => !open && (deleting = null)}>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Delete this meeting?</AlertDialog.Title>
      <AlertDialog.Description>
        {deleting?.title}: its audio, transcript and notes are removed for good.
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action variant="destructive" onclick={remove}>Delete</AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>

<AlertDialog.Root bind:open={() => sending !== null, (open) => !open && (sending = null)}>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Send the transcript off this computer?</AlertDialog.Title>
      <AlertDialog.Description>
        Your language model is at {sending?.endpoint}. Writing notes sends it everything said in
        this meeting.
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action onclick={() => generate(sending!.id, sending!.endpoint)}>
        Send
      </AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>

<AlertDialog.Root bind:open={() => filing !== null, (open) => !open && (filing = null)}>
  <AlertDialog.Content>
    <form
      class="contents"
      onsubmit={(event) => {
        event.preventDefault();
        void file(folderName);
      }}
    >
      <AlertDialog.Header>
        <AlertDialog.Title>
          {filing && 'folder' in filing ? 'Rename folder' : 'Move to folder'}
        </AlertDialog.Title>
        <AlertDialog.Description>
          {filing && 'folder' in filing
            ? 'Using the name of another folder merges the two.'
            : 'Pick a folder, or type the name of a new one.'}
        </AlertDialog.Description>
      </AlertDialog.Header>
      {#if filing && 'meeting' in filing}
        <div class="flex flex-wrap gap-2">
          {#each grouped.folders as folder (folder.name)}
            {#if folder.name !== filing.meeting.folder}
              <Button variant="secondary" size="sm" onclick={() => file(folder.name)}>
                {folder.name}
              </Button>
            {/if}
          {/each}
        </div>
      {/if}
      <Input aria-label="Folder name" placeholder="Folder name" bind:value={folderName} />
      <AlertDialog.Footer>
        <AlertDialog.Cancel type="button">Cancel</AlertDialog.Cancel>
        {#if filing && ('folder' in filing || filing.meeting.folder)}
          <Button variant="outline" onclick={() => file(null)}>
            {'folder' in filing ? 'Remove folder, keep meetings' : 'Take out of folder'}
          </Button>
        {/if}
        <Button type="submit" disabled={!folderName.trim()}>Save</Button>
      </AlertDialog.Footer>
    </form>
  </AlertDialog.Content>
</AlertDialog.Root>

<AlertDialog.Root
  bind:open={() => modelProblem !== null, (open) => !open && (modelProblem = null)}
>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Set up a language model first</AlertDialog.Title>
      <AlertDialog.Description>
        {modelProblem} Notes are written by a model you run, for example with Ollama. Choose one in
        Settings, under Speech. Your transcript is saved either way.
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Close</AlertDialog.Cancel>
      <AlertDialog.Action
        onclick={() => {
          modelProblem = null;
          void invoke('open_settings', { tab: 'speech' });
        }}
      >
        Open Settings
      </AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
