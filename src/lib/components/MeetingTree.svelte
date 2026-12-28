<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { writeText } from '@tauri-apps/plugin-clipboard-manager';
  import { SvelteSet } from 'svelte/reactivity';
  import { toast } from 'svelte-sonner';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import Ellipsis from '@lucide/svelte/icons/ellipsis';
  import FolderIcon from '@lucide/svelte/icons/folder';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import FolderPlus from '@lucide/svelte/icons/folder-plus';
  import * as AlertDialog from '@poodle64/ui/alert-dialog';
  import { Button } from '@poodle64/ui/button';
  import { Checkbox } from '@poodle64/ui/checkbox';
  import * as ContextMenu from '@poodle64/ui/context-menu';
  import * as DropdownMenu from '@poodle64/ui/dropdown-menu';
  import { Input } from '@poodle64/ui/input';
  import {
    addSegment,
    byFolder,
    transcriptMarkdown,
    type Meeting,
    type MeetingSegment,
  } from '../utils/meeting';

  interface Props {
    meetings: Meeting[];
    folders: string[];
    selectedId: string | null;
    activeId: string | null;
    transcribing: string[];
    onselect: (id: string) => void;
    /** Something was renamed, moved or deleted. */
    onchanged: () => Promise<void>;
  }

  let { meetings, folders, selectedId, activeId, transcribing, onselect, onchanged }: Props =
    $props();

  /** What the name dialog is for. */
  type Naming =
    | { kind: 'meeting'; meeting: Meeting }
    | { kind: 'folder'; name: string }
    | { kind: 'new'; move?: Meeting };
  type Deleting = { kind: 'meetings'; meetings: Meeting[] } | { kind: 'folder'; name: string };

  let naming = $state.raw<Naming | null>(null);
  let typed = $state('');
  let deleting = $state.raw<Deleting | null>(null);
  let selecting = $state(false);
  const ticked = new SvelteSet<string>();
  const closed = new SvelteSet<string>();

  /** A row being dragged; `over` is the folder under the pointer, '' for none. */
  let drag = $state.raw<{ meeting: Meeting; x: number; y: number; over: string | null } | null>(
    null
  );
  let dragging = $state(false);
  let pointer = $state.raw({ x: 0, y: 0 });
  /** A drag ends in a click on the row it started on, which must not select it. */
  let dragged = false;

  const tree = $derived(byFolder(meetings, folders));

  async function change(what: string, action: () => Promise<unknown>) {
    try {
      await action();
    } catch (e) {
      toast.error(`Could not ${what}: ${e}`);
    }
    await onchanged();
  }

  const move = (meeting: Meeting, folder: string | null) =>
    change('move the meeting', () => invoke('meeting_set_folder', { id: meeting.id, folder }));

  function ask(target: Naming) {
    typed =
      target.kind === 'meeting'
        ? target.meeting.title
        : target.kind === 'folder'
          ? target.name
          : '';
    naming = target;
  }

  function saveName() {
    const target = naming!;
    const name = typed.trim();
    if (!name) return;
    naming = null;
    if (target.kind === 'meeting') {
      void change('rename the meeting', () =>
        invoke('meeting_rename', { id: target.meeting.id, title: name })
      );
    } else if (target.kind === 'folder') {
      void change('rename the folder', () =>
        invoke('meeting_rename_folder', { from: target.name, to: name })
      );
    } else if (target.move) {
      void move(target.move, name);
    } else {
      void change('create the folder', () => invoke('meeting_create_folder', { name }));
    }
  }

  function confirmDelete() {
    const target = deleting!;
    deleting = null;
    if (target.kind === 'folder') {
      void change('delete the folder', () =>
        invoke('meeting_rename_folder', { from: target.name, to: null })
      );
      return;
    }
    stopSelecting();
    void change('delete every meeting', async () => {
      for (const meeting of target.meetings) await invoke('meeting_delete', { id: meeting.id });
    });
  }

  async function copy(meeting: Meeting, what: 'transcript' | 'notes') {
    try {
      let text: string | null;
      if (what === 'notes') {
        text = await invoke<string | null>('meeting_notes', { id: meeting.id });
        // The notes link to images beside them; elsewhere they need the full path.
        const [image] = await invoke<{ dir: string }[]>('meeting_images', { id: meeting.id });
        const path = (_: string, name: string) => `](<${image?.dir}/images/${name}>)`;
        if (image) text = text?.replace(/\]\(images\/([^)]*)\)/g, path) ?? null;
      } else {
        const detail = await invoke<{ segments: MeetingSegment[] }>('meeting_get', {
          id: meeting.id,
        });
        text = transcriptMarkdown(meeting.title, detail.segments.reduce(addSegment, []));
      }
      if (!text) return toast.error('This meeting has no notes yet');
      await writeText(text);
      toast.success('Copied as Markdown');
    } catch (e) {
      toast.error(`Could not copy: ${e}`);
    }
  }

  function toggle(set: SvelteSet<string>, key: string) {
    if (!set.delete(key)) set.add(key);
  }

  function stopSelecting() {
    selecting = false;
    ticked.clear();
  }

  // Tauri owns the webview's drag events (for dropped audio files), so HTML drag
  // and drop never fires; rows are dragged with the pointer instead.
  function grab(event: PointerEvent, meeting: Meeting) {
    dragged = false;
    if (event.button !== 0 || selecting) return;
    drag = { meeting, x: event.clientX, y: event.clientY, over: null };
  }

  function follow(event: PointerEvent) {
    if (!drag) return;
    if (!dragging && Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < 6) return;
    dragging = dragged = true;
    pointer = { x: event.clientX, y: event.clientY };
    const under = document.elementFromPoint(event.clientX, event.clientY);
    const over = under?.closest<HTMLElement>('[data-folder]')?.dataset.folder ?? null;
    if (over !== drag.over) drag = { ...drag, over };
  }

  function drop(event: PointerEvent) {
    const target = drag;
    drag = null;
    if (!dragging || !target) return;
    dragging = false;
    if (event.type === 'pointercancel' || target.over === null) return;
    if (target.over !== (target.meeting.folder ?? '')) {
      void move(target.meeting, target.over || null);
    }
  }

  const rowClass =
    'focus-visible:ring-ring flex min-w-0 flex-1 items-center gap-1.5 rounded-md px-2 py-1.5 text-left text-sm focus-visible:ring-2 focus-visible:outline-none';
  const dotsClass =
    'text-muted-foreground hover:bg-background focus-visible:ring-ring mr-1 flex size-6 flex-none items-center justify-center rounded focus-visible:ring-2 focus-visible:outline-none';
</script>

<svelte:window onpointermove={follow} onpointerup={drop} onpointercancel={drop} />

{#if dragging && drag}
  <!-- Moved by transform, which needs no layout, so it keeps up with the pointer. -->
  <div
    aria-hidden="true"
    class="bg-popover text-popover-foreground border-border pointer-events-none fixed top-0 left-0 z-50 max-w-56 truncate rounded-md border px-2 py-1.5 text-sm shadow-lg"
    style:transform="translate({pointer.x + 12}px, {pointer.y + 8}px)"
  >
    {drag.meeting.title}
  </div>
{/if}

<!-- The same items serve the right-click menu and the three dots. -->
{#snippet meetingItems(Menu: typeof DropdownMenu | typeof ContextMenu, meeting: Meeting)}
  <Menu.Item onclick={() => ask({ kind: 'meeting', meeting })}>Rename…</Menu.Item>
  <Menu.Sub>
    <Menu.SubTrigger>Move to</Menu.SubTrigger>
    <!-- Portalled, or the parent menu clips it. -->
    <Menu.Portal>
      <Menu.SubContent>
        {#each tree.folders.filter((f) => f.name !== meeting.folder) as folder (folder.name)}
          <Menu.Item onclick={() => move(meeting, folder.name)}>{folder.name}</Menu.Item>
        {/each}
        {#if meeting.folder}
          <Menu.Item onclick={() => move(meeting, null)}>No folder</Menu.Item>
        {/if}
        <Menu.Item onclick={() => ask({ kind: 'new', move: meeting })}>New folder…</Menu.Item>
      </Menu.SubContent>
    </Menu.Portal>
  </Menu.Sub>
  <Menu.Item onclick={() => copy(meeting, 'transcript')}>Copy transcript</Menu.Item>
  <Menu.Item onclick={() => copy(meeting, 'notes')}>Copy notes</Menu.Item>
  <Menu.Separator />
  <Menu.Item
    variant="destructive"
    disabled={meeting.id === activeId}
    onclick={() => (deleting = { kind: 'meetings', meetings: [meeting] })}
  >
    Delete…
  </Menu.Item>
{/snippet}

{#snippet folderItems(Menu: typeof DropdownMenu | typeof ContextMenu, name: string)}
  <Menu.Item onclick={() => ask({ kind: 'folder', name })}>Rename…</Menu.Item>
  <Menu.Item variant="destructive" onclick={() => (deleting = { kind: 'folder', name })}>
    Delete folder…
  </Menu.Item>
{/snippet}

{#snippet row(meeting: Meeting)}
  <li>
    <ContextMenu.Root>
      <ContextMenu.Trigger>
        <div
          class={[
            'hover:bg-muted flex items-center rounded-md',
            meeting.id === selectedId && 'bg-muted',
          ]}
        >
          {#if selecting}
            <label class={rowClass}>
              <Checkbox
                checked={ticked.has(meeting.id)}
                disabled={meeting.id === activeId}
                onCheckedChange={() => toggle(ticked, meeting.id)}
              />
              <span class="truncate">{meeting.title}</span>
            </label>
          {:else}
            <button
              type="button"
              class={[rowClass, 'select-none']}
              aria-current={meeting.id === selectedId}
              onpointerdown={(event) => grab(event, meeting)}
              onclick={() => !dragged && onselect(meeting.id)}
            >
              <span class="min-w-0">
                <span class="block truncate">{meeting.title}</span>
                {#if meeting.id === activeId}
                  <span class="text-destructive text-xs">Recording</span>
                {:else if transcribing.includes(meeting.id)}
                  <span class="text-muted-foreground text-xs">Transcribing…</span>
                {/if}
              </span>
            </button>
            <DropdownMenu.Root>
              <DropdownMenu.Trigger class={dotsClass} aria-label="Actions for {meeting.title}">
                <Ellipsis class="size-4" />
              </DropdownMenu.Trigger>
              <DropdownMenu.Content align="start">
                {@render meetingItems(DropdownMenu, meeting)}
              </DropdownMenu.Content>
            </DropdownMenu.Root>
          {/if}
        </div>
      </ContextMenu.Trigger>
      <ContextMenu.Content>{@render meetingItems(ContextMenu, meeting)}</ContextMenu.Content>
    </ContextMenu.Root>
  </li>
{/snippet}

<div class="border-border flex items-center gap-1 border-b px-2 py-1">
  {#if selecting}
    <Button
      variant="destructive"
      size="sm"
      disabled={ticked.size === 0}
      onclick={() =>
        (deleting = { kind: 'meetings', meetings: meetings.filter((m) => ticked.has(m.id)) })}
    >
      Delete ({ticked.size})
    </Button>
    <Button variant="ghost" size="sm" class="ml-auto" onclick={stopSelecting}>Done</Button>
  {:else}
    <Button variant="ghost" size="sm" onclick={() => ask({ kind: 'new' })}>
      <FolderPlus class="size-4" />
      New folder
    </Button>
    <Button
      variant="ghost"
      size="sm"
      class="ml-auto"
      disabled={meetings.length === 0}
      onclick={() => (selecting = true)}
    >
      Select
    </Button>
  {/if}
</div>

<div
  class={['min-h-0 flex-1 overflow-y-auto p-1', dragging && 'cursor-grabbing']}
  data-folder=""
>
  <ul>
    {#each tree.folders as folder (folder.name)}
      {@const open = !closed.has(folder.name)}
      <li
        data-folder={folder.name}
        class={['rounded-md', dragging && drag?.over === folder.name && 'ring-ring ring-2']}
      >
        <ContextMenu.Root>
          <ContextMenu.Trigger>
            <div class="hover:bg-muted flex items-center rounded-md">
              <button
                type="button"
                class={rowClass}
                aria-expanded={open}
                onclick={() => toggle(closed, folder.name)}
              >
                <ChevronRight class={['size-3.5 flex-none', open && 'rotate-90']} />
                {#if open}
                  <FolderOpen class="size-4 flex-none" />
                {:else}
                  <FolderIcon class="size-4 flex-none" />
                {/if}
                <span class="truncate font-medium">{folder.name}</span>
                <span class="text-muted-foreground text-xs">{folder.meetings.length}</span>
              </button>
              <DropdownMenu.Root>
                <DropdownMenu.Trigger class={dotsClass} aria-label="Actions for {folder.name}">
                  <Ellipsis class="size-4" />
                </DropdownMenu.Trigger>
                <DropdownMenu.Content align="start">
                  {@render folderItems(DropdownMenu, folder.name)}
                </DropdownMenu.Content>
              </DropdownMenu.Root>
            </div>
          </ContextMenu.Trigger>
          <ContextMenu.Content>{@render folderItems(ContextMenu, folder.name)}</ContextMenu.Content>
        </ContextMenu.Root>
        {#if open}
          <ul class="border-border ml-4 border-l pl-1">
            {#each folder.meetings as meeting (meeting.id)}
              {@render row(meeting)}
            {/each}
          </ul>
        {/if}
      </li>
    {/each}
    {#each tree.unfiled as meeting (meeting.id)}
      {@render row(meeting)}
    {/each}
  </ul>
  {#if meetings.length === 0}
    <p class="text-muted-foreground p-2 text-sm">No meetings yet.</p>
  {/if}
</div>

<AlertDialog.Root bind:open={() => naming !== null, (open) => !open && (naming = null)}>
  <AlertDialog.Content>
    <form
      class="contents"
      onsubmit={(event) => {
        event.preventDefault();
        saveName();
      }}
    >
      <AlertDialog.Header>
        <AlertDialog.Title>
          {naming?.kind === 'meeting'
            ? 'Rename meeting'
            : naming?.kind === 'folder'
              ? 'Rename folder'
              : 'New folder'}
        </AlertDialog.Title>
        {#if naming?.kind === 'folder'}
          <AlertDialog.Description>
            Using the name of another folder merges the two.
          </AlertDialog.Description>
        {/if}
      </AlertDialog.Header>
      <Input aria-label="Name" placeholder="Name" bind:value={typed} />
      <AlertDialog.Footer>
        <AlertDialog.Cancel type="button">Cancel</AlertDialog.Cancel>
        <Button type="submit" disabled={!typed.trim()}>Save</Button>
      </AlertDialog.Footer>
    </form>
  </AlertDialog.Content>
</AlertDialog.Root>

<AlertDialog.Root bind:open={() => deleting !== null, (open) => !open && (deleting = null)}>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>
        {#if deleting?.kind === 'folder'}
          Delete this folder?
        {:else if deleting && deleting.meetings.length > 1}
          Delete {deleting.meetings.length} meetings?
        {:else}
          Delete this meeting?
        {/if}
      </AlertDialog.Title>
      <AlertDialog.Description>
        {#if deleting?.kind === 'folder'}
          {deleting.name}: the meetings inside are kept and move out of the folder.
        {:else}
          {deleting?.meetings.map((m) => m.title).join(', ')}: audio, transcript and notes are
          removed for good.
        {/if}
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action variant="destructive" onclick={confirmDelete}>Delete</AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
