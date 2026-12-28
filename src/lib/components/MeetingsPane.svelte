<script lang="ts">
  /**
   * The Meetings view: record a call, watch the transcript, and turn it into
   * notes. Mounted whenever Meetings are on, so no live line is missed.
   */
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { toast } from 'svelte-sonner';
  import * as AlertDialog from '@poodle64/ui/alert-dialog';
  import { Button } from '@poodle64/ui/button';
  import { Segmented } from '@poodle64/ui/segmented';
  import { readImage } from '@tauri-apps/plugin-clipboard-manager';
  import MeetingTree from './MeetingTree.svelte';
  import NotesEditor from './NotesEditor.svelte';
  import CompactSelect from '../windows/settings/CompactSelect.svelte';
  import {
    addSegment,
    clock,
    type Meeting,
    type MeetingSegment,
  } from '../utils/meeting';

  interface Props {
    /** The meeting being recorded, for the window header. */
    recording?: boolean;
    /** Image files are being dragged over the window. */
    dropping?: boolean;
  }

  let { recording = $bindable(false), dropping = false }: Props = $props();

  interface MeetingImage {
    name: string;
    at: number;
    dir: string;
    src: string;
  }

  interface NoteOptions {
    templates: string[];
    templatesDir: string;
    remoteEndpoint: string | null;
  }

  let meetings = $state.raw<Meeting[]>([]);
  let folders = $state.raw<string[]>([]);
  let selectedId = $state<string | null>(null);
  let segments = $state.raw<MeetingSegment[]>([]);
  let notes = $state<string | null>(null);
  let activeId = $state<string | null>(null);
  let transcribing = $state.raw<string[]>([]);
  let writing = $state.raw<string[]>([]);
  let options = $state.raw<NoteOptions | null>(null);
  let template = $state('');
  let view = $state<'transcript' | 'notes' | 'assets'>('transcript');
  let raw = $state(false);
  let busy = $state(false);
  let images = $state.raw<MeetingImage[]>([]);
  let deletingImage = $state.raw<MeetingImage | null>(null);
  /** Bumped when the notes file changes under the editor. */
  let revision = $state(0);
  let editor = $state<NotesEditor>();
  let root: HTMLElement;
  let rewriting = $state(false);
  let sending = $state.raw<{ id: string; endpoint: string } | null>(null);

  let modelProblem = $state<string | null>(null);

  const selected = $derived(meetings.find((m) => m.id === selectedId) ?? null);
  /** Spoken lines and images in the order they happened. */
  const timeline = $derived(
    [
      ...segments.map((segment) => ({ at: segment.start, segment, image: null })),
      ...images.map((image) => ({ at: image.at, segment: null, image })),
    ].sort((a, b) => a.at - b.at)
  );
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

  let rawTimer: ReturnType<typeof setTimeout> | undefined;
  let rawSave: (() => Promise<void>) | null = null;

  /** Save what either editor still holds. */
  async function flush() {
    clearTimeout(rawTimer);
    const save = rawSave;
    rawSave = null;
    await save?.();
    await editor?.flush();
  }

  function editRaw(id: string, markdown: string) {
    notes = markdown;
    rawSave = () =>
      attempt('save the notes', () => invoke('meeting_save_notes', { id, markdown }));
    clearTimeout(rawTimer);
    rawTimer = setTimeout(flush, 600);
  }

  async function select(id: string | null) {
    await flush();
    selectedId = id;
    segments = [];
    notes = null;
    images = [];
    view = 'transcript';
    if (!id) return;
    await attempt('open the meeting', async () => {
      const [detail, saved, pictures] = await Promise.all([
        invoke<{ segments: MeetingSegment[] }>('meeting_get', { id }),
        invoke<string | null>('meeting_notes', { id }),
        invoke<MeetingImage[]>('meeting_images', { id }),
      ]);
      if (selectedId !== id) return;
      images = pictures;
      revision++;
      segments = detail.segments.reduce(addSegment, segments);
      notes = saved;
      if (saved) view = 'notes';
    });
  }

  async function refresh() {
    await attempt('load meetings', async () => {
      const [list, names, status, found] = await Promise.all([
        invoke<Meeting[]>('meeting_list'),
        invoke<string[]>('meeting_folders'),
        invoke<{ active: string | null; transcribing: string[] }>('meeting_status'),
        invoke<NoteOptions>('meeting_note_options'),
      ]);
      meetings = list;
      folders = names;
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
    // A pending edit must not land on top of the new notes.
    await flush();
    writing = [...writing, id];
    await attempt('write the notes', async () => {
      const text = await invoke<string>('meeting_generate_notes', {
        id,
        template,
        confirmedEndpoint,
      });
      if (selectedId === id) {
        notes = text;
        revision++;
        view = 'notes';
      }
    });
    writing = writing.filter((w) => w !== id);
  }

  /** Images or the notes' links to them changed on disk. */
  async function reload(id: string) {
    const [saved, pictures] = await Promise.all([
      invoke<string | null>('meeting_notes', { id }),
      invoke<MeetingImage[]>('meeting_images', { id }),
    ]);
    if (selectedId !== id) return;
    images = pictures;
    notes = saved;
    revision++;
  }

  async function addImages(add: ((id: string) => Promise<unknown>)[]) {
    const id = selectedId;
    if (!id || !add.length) return;
    await attempt('add the image', async () => {
      await flush();
      try {
        for (const one of add) await one(id);
      } finally {
        await reload(id);
      }
    });
  }

  function addFiles(files: Iterable<Blob>) {
    return addImages(
      [...files].map((file) => async (id: string) => {
        await invoke('meeting_add_image', new Uint8Array(await file.arrayBuffer()), {
          headers: { 'meeting-id': id },
        });
      })
    );
  }

  /** Image files dropped on the window, which Tauri hands over as paths. */
  export function addPaths(paths: string[]) {
    return addImages(paths.map((path) => (id) => invoke('meeting_add_image_file', { id, path })));
  }

  /** WebKitGTK leaves a copied screenshot out of the paste event, so ask the clipboard. */
  async function clipboardImage(): Promise<Blob | null> {
    try {
      const image = await readImage();
      const { width, height } = await image.size();
      const canvas = Object.assign(document.createElement('canvas'), { width, height });
      const data = new ImageData(new Uint8ClampedArray(await image.rgba()), width, height);
      canvas.getContext('2d')!.putImageData(data, 0, 0);
      return await new Promise((done) => canvas.toBlob(done, 'image/png'));
    } catch {
      return null; // No image on the clipboard.
    }
  }

  async function onpaste(event: ClipboardEvent) {
    // The pane stays mounted while another view shows.
    if (!selectedId || !root.offsetParent) return;
    const data = event.clipboardData;
    const files = [...(data?.files ?? [])].filter((f) => f.type.startsWith('image/'));
    if (!files.length && data?.getData('text/plain')) return;
    event.preventDefault();
    if (files.length) return addFiles(files);
    const image = await clipboardImage();
    if (image) await addFiles([image]);
  }

  async function chosen(event: Event & { currentTarget: HTMLInputElement }) {
    const input = event.currentTarget;
    await addFiles(input.files ?? []);
    input.value = '';
  }

  async function deleteImage(image: MeetingImage) {
    const id = selectedId!;
    deletingImage = null;
    await attempt('delete the image', async () => {
      await flush();
      await invoke('meeting_delete_image', { id, name: image.name });
      await reload(id);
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

<svelte:window {onpaste} />

<div class="flex min-h-0 flex-1" bind:this={root}>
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
    <MeetingTree
      {meetings}
      {folders}
      {selectedId}
      {activeId}
      {transcribing}
      onselect={select}
      onchanged={refresh}
    />
  </aside>

  <section class="relative flex min-w-0 flex-1 flex-col">
    {#if dropping && selected}
      <div
        class="border-primary bg-background/90 pointer-events-none absolute inset-2 z-10 flex items-center justify-center rounded-lg border-2 border-dashed text-sm"
      >
        Drop to add to {selected.title}
      </div>
    {/if}
    {#if selected}
      <div class="border-border flex flex-wrap items-center gap-2 border-b p-2">
        <Segmented
          size="sm"
          label="Show"
          options={[
            { value: 'transcript', label: 'Transcript' },
            { value: 'notes', label: 'Notes' },
            { value: 'assets', label: 'Assets' },
          ]}
          bind:value={view}
        />
        {#if view === 'notes' && notes !== null}
          <Button variant="ghost" size="sm" aria-pressed={raw} onclick={async () => {
              await flush();
              raw = !raw;
            }}>
            {raw ? 'Formatted' : 'Raw Markdown'}
          </Button>
        {/if}
      </div>

      <div class="min-h-0 flex-1 overflow-y-auto p-4 text-sm select-text">
        {#if view === 'assets'}
          <label
            class="border-border text-muted-foreground focus-within:ring-ring block cursor-pointer rounded-lg border border-dashed p-8 text-center focus-within:ring-2"
          >
            Add screenshots or slides: drop them here, paste, or click to choose.
            <input type="file" accept="image/*" multiple class="sr-only" onchange={chosen} />
          </label>
          <ul class="mt-4 grid grid-cols-[repeat(auto-fill,minmax(14rem,1fr))] gap-3">
            {#each images as image (image.name)}
              <li class="border-border space-y-1 rounded-lg border p-2">
                <img
                  class="h-36 w-full object-contain"
                  src={image.src}
                  alt="Added at {clock(image.at)}"
                />
                <div class="flex items-center justify-between">
                  <span class="text-muted-foreground text-xs tabular-nums">{clock(image.at)}</span>
                  <Button variant="ghost" size="sm" onclick={() => (deletingImage = image)}>
                    Remove
                  </Button>
                </div>
              </li>
            {/each}
          </ul>
        {:else if view === 'transcript'}
          <div class="space-y-2" aria-live="polite">
            {#each timeline as { segment, image } (image?.name ?? `${segment!.track}:${segment!.start}`)}
              {#if image}
                <img class="max-w-sm rounded-md" src={image.src} alt="Added at {clock(image.at)}" />
              {:else if segment}
                <p>
                  <span class="text-muted-foreground tabular-nums">{clock(segment.start)}</span>
                  <span class={['font-semibold', segment.track === 'me' && 'text-primary']}>
                    {segment.track === 'me' ? 'Me' : 'Them'}
                  </span>
                  {segment.text}
                </p>
              {/if}
            {/each}
            {#if !segments.length}
              <p class="text-muted-foreground">
                {unfinished ? 'Listening… lines appear after each pause.' : 'No speech was heard.'}
              </p>
            {/if}
          </div>
        {:else if notes === null}
          <p class="text-muted-foreground">No notes yet. Pick a template below.</p>
        {:else if raw}
          <textarea
            class="border-border focus-visible:ring-ring field-sizing-content min-h-full w-full resize-none rounded-md border bg-transparent p-3 font-mono text-xs outline-none focus-visible:ring-2"
            aria-label="Notes as Markdown"
            readonly={writing.includes(selected.id)}
            value={notes}
            oninput={(e) => editRaw(selected.id, e.currentTarget.value)}
          ></textarea>
        {:else}
          {#key `${selected.id}:${revision}`}
            <NotesEditor
              bind:this={editor}
              meetingId={selected.id}
              markdown={notes}
              {images}
              editable={!writing.includes(selected.id)}
              onedit={(id, text) => {
                if (selectedId === id) notes = text;
              }}
            />
          {/key}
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
          onclick={() => (notes?.trim() ? (rewriting = true) : writeNotes())}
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

<AlertDialog.Root bind:open={rewriting}>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Replace these notes?</AlertDialog.Title>
      <AlertDialog.Description>
        Rewriting starts again from the transcript. Changes you made to the notes are lost.
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action
        onclick={() => {
          rewriting = false;
          void writeNotes();
        }}
      >
        Rewrite
      </AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>

<AlertDialog.Root
  bind:open={() => deletingImage !== null, (open) => !open && (deletingImage = null)}
>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Remove this image?</AlertDialog.Title>
      <AlertDialog.Description>
        It is deleted from this meeting and its notes.
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action onclick={() => deleteImage(deletingImage!)}>Remove</AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
