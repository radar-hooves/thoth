<script lang="ts">
  /**
   * Meeting notes as formatted text that saves back to Markdown. The parent
   * keys this on the meeting and calls `flush` before anything else writes
   * the file.
   */
  import { untrack } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { toast } from 'svelte-sonner';
  import { Button } from '@poodle64/ui/button';
  import { Editor } from '@tiptap/core';
  import { notesExtensions } from '../utils/notes-markdown';

  interface Props {
    meetingId: string;
    markdown: string;
    images: { name: string; src: string }[];
    editable: boolean;
    onedit: (meetingId: string, markdown: string) => void;
  }

  let { meetingId, markdown, images, editable, onedit }: Props = $props();

  let editor = $state.raw<Editor | null>(null);
  /** Bumped on every change so the toolbar re-reads what is active. */
  let tick = $state(0);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let unsaved: (() => Promise<void>) | null = null;

  export async function flush() {
    clearTimeout(timer);
    const save = unsaved;
    unsaved = null;
    await save?.();
  }

  function mount(element: HTMLElement) {
    return untrack(() => {
      // Read once: by the time of a flush the parent may show another meeting.
      const id = meetingId;
      const created = new Editor({
        element,
        extensions: notesExtensions((name) => images.find((i) => i.name === name)?.src),
        content: markdown,
        contentType: 'markdown',
        editable,
        editorProps: { attributes: { 'aria-label': 'Meeting notes', class: 'outline-none' } },
        onTransaction: () => tick++,
        onUpdate: ({ editor }) => {
          const text = editor.getMarkdown();
          onedit(id, text);
          unsaved = () =>
            invoke<void>('meeting_save_notes', { id, markdown: text }).catch((e) => {
              toast.error(`Could not save the notes: ${e}`);
            });
          clearTimeout(timer);
          timer = setTimeout(flush, 600);
        },
      });
      editor = created;
      return () => {
        void flush();
        created.destroy();
        editor = null;
      };
    });
  }

  $effect(() => {
    editor?.setEditable(editable, false);
  });

  const tools = [
    ['Bold', 'bold', (e: Editor) => e.chain().focus().toggleBold().run()],
    ['Italic', 'italic', (e: Editor) => e.chain().focus().toggleItalic().run()],
    ['Heading', 'heading', (e: Editor) => e.chain().focus().toggleHeading({ level: 2 }).run()],
    ['List', 'bulletList', (e: Editor) => e.chain().focus().toggleBulletList().run()],
    ['Checklist', 'taskList', (e: Editor) => e.chain().focus().toggleTaskList().run()],
  ] as const;
</script>

<div class="mb-3 flex flex-wrap gap-1" role="toolbar" aria-label="Formatting">
  {#each tools as [label, name, run] (name)}
    <Button
      variant="ghost"
      size="sm"
      disabled={!editable}
      aria-pressed={tick >= 0 && !!editor?.isActive(name)}
      onclick={() => editor && run(editor)}
    >
      {label}
    </Button>
  {/each}
</div>
<div class="notes" {@attach mount}></div>

<style>
  .notes :global(:is(p, ul, ol, pre, blockquote, table)) {
    margin-block: 0.375rem;
  }
  .notes :global(:is(h1, h2, h3, h4)) {
    margin-top: 0.75rem;
    font-size: 1rem;
    font-weight: 600;
  }
  .notes :global(ul) {
    list-style: disc;
    padding-left: 1.25rem;
  }
  .notes :global(ol) {
    list-style: decimal;
    padding-left: 1.25rem;
  }
  .notes :global(ul[data-type='taskList']) {
    list-style: none;
    padding-left: 0;
  }
  .notes :global(ul[data-type='taskList'] li) {
    display: flex;
    align-items: flex-start;
    gap: 0.5rem;
  }
  /* The box sits in the middle of the first line of its text. */
  .notes :global(ul[data-type='taskList'] li > label) {
    display: flex;
    flex: none;
    align-items: center;
    height: 1lh;
  }
  .notes :global(ul[data-type='taskList'] li > div) {
    flex: 1;
    min-width: 0;
  }
  .notes :global(li p) {
    margin-block: 0;
  }
  .notes :global(img) {
    max-width: min(100%, 32rem);
    border-radius: 0.375rem;
  }
  .notes :global(img.ProseMirror-selectednode) {
    outline: 2px solid currentColor;
  }
  .notes :global(:is(td, th)) {
    border: 1px solid;
    padding: 0.25rem 0.5rem;
  }
  .notes :global(blockquote) {
    border-left: 2px solid;
    padding-left: 0.75rem;
  }
  .notes :global(code) {
    font-family: ui-monospace, monospace;
  }
  .notes :global(a) {
    text-decoration: underline;
  }
</style>
