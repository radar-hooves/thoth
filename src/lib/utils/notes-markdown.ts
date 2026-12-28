/** How meeting notes are read from and written back to Markdown. */
import { mergeAttributes, type Extensions } from '@tiptap/core';
import Image from '@tiptap/extension-image';
import { TaskItem, TaskList } from '@tiptap/extension-list';
import { TableKit } from '@tiptap/extension-table';
import { Markdown } from '@tiptap/markdown';
import StarterKit from '@tiptap/starter-kit';
import { Paragraph } from '@tiptap/extension-paragraph';

/**
 * `source` gives the data URL of one of the meeting's own images. Any other
 * address is kept in the file but never loaded.
 */
export function notesExtensions(source: (name: string) => string | undefined): Extensions {
  const NotesImage = Image.extend({
    addAttributes() {
      return {
        ...this.parent?.(),
        src: {
          default: null,
          parseHTML: (el) => el.getAttribute('data-src') ?? el.getAttribute('src'),
        },
      };
    },
    renderHTML({ HTMLAttributes }) {
      const path = String(HTMLAttributes.src ?? '');
      return [
        'img',
        mergeAttributes(HTMLAttributes, {
          src: source(path.replace(/^images\//, '')) ?? '',
          'data-src': path,
        }),
      ];
    },
  });

  // The stock paragraph unwraps a lone image, which an inline image cannot survive.
  const NotesParagraph = Paragraph.extend({
    parseMarkdown(token, helpers) {
      return token.tokens?.length === 1 && token.tokens[0]?.type === 'image'
        ? helpers.createNode('paragraph', undefined, helpers.parseInline(token.tokens))
        : this.parent!(token, helpers);
    },
  });

  return [
    StarterKit.configure({ link: { openOnClick: false }, paragraph: false }),
    NotesParagraph,
    NotesImage.configure({ inline: true }),
    TaskList,
    TaskItem.configure({ nested: true }),
    TableKit,
    Markdown,
  ];
}
