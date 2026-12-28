// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { Editor } from '@tiptap/core';
import { notesExtensions } from './notes-markdown';

function open(content: string) {
  return new Editor({
    element: document.createElement('div'),
    extensions: notesExtensions((name) => (name === 'a.png' ? 'data:image/png;base64,AA' : undefined)),
    content,
    contentType: 'markdown',
  });
}

describe('meeting notes', () => {
  it('keeps the Markdown the templates use', () => {
    const notes = [
      '## Actions',
      '- **Ana** to send the deck ![image 1](images/a.png)',
      '- [ ] book the room',
      '| Who | When |\n| --- | --- |\n| Ana | Friday |',
    ].join('\n\n');
    const editor = open(notes);
    expect(editor.getHTML()).toContain('src="data:image/png;base64,AA"');
    const saved = editor.getMarkdown();
    for (const kept of ['## Actions', '**Ana**', '![image 1](images/a.png)', '[ ] book', 'Friday']) {
      expect(saved).toContain(kept);
    }
  });

  it('builds a valid document wherever an image sits', () => {
    const editor = open(
      '![image 1](images/a.png)\n\n## Slides\n\n![image 1](images/a.png)\n\n- point ![image 1](images/a.png)\n- ![image 1](images/a.png)'
    );
    expect(() => editor.state.doc.check()).not.toThrow();
    expect(editor.getMarkdown().match(/images\/a\.png/g)).toHaveLength(4);
  });

  it('loads nothing but the meeting images', () => {
    const editor = open('![x](https://example.com/t.png)\n\n<img src="x" onerror="alert(1)">');
    const html = editor.getHTML();
    expect(html).not.toMatch(/ src="(https:|x")/);
    expect(html).not.toContain('onerror');
  });
});
