import { describe, expect, it } from 'vitest';
import {
  addSegment,
  byFolder,
  markdownBlocks,
  transcriptMarkdown,
  type Meeting,
  type MeetingSegment,
} from './meeting';

const line = (track: 'me' | 'them', start: number): MeetingSegment => ({
  track,
  start,
  end: start + 1,
  text: track,
});

describe('meeting', () => {
  it('orders lines by start and ignores repeats', () => {
    let all = addSegment([], line('them', 65));
    all = addSegment(all, line('me', 2));
    all = addSegment(all, line('them', 65));
    expect(transcriptMarkdown('T', all)).toBe(
      '# T\n\n**[00:02] Me:** me\n\n**[01:05] Them:** them'
    );
  });

  it('groups meetings by folder, unfiled first', () => {
    const meeting = (id: string, folder: string | null): Meeting => ({
      id,
      folder,
      title: id,
      startedAt: '',
      endedAt: null,
    });
    const { unfiled, folders } = byFolder(
      [meeting('a', 'Work'), meeting('b', null), meeting('c', 'Clients'), meeting('d', 'Work')],
      ['Work', 'Empty']
    );
    expect(unfiled.map((m) => m.id)).toEqual(['b']);
    expect(folders.map((f) => [f.name, f.meetings.map((m) => m.id)])).toEqual([
      ['Clients', ['c']],
      ['Empty', []],
      ['Work', ['a', 'd']],
    ]);
  });

  it('keeps markup in notes as text', () => {
    expect(markdownBlocks('## A\n\n- [ ] <img src=x> **now**')).toEqual([
      { kind: 'heading', runs: ['A'] },
      { kind: 'item', runs: ['☐ <img src=x> ', 'now', ''] },
    ]);
  });
});
