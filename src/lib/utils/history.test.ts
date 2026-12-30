import { describe, expect, it } from 'vitest';
import type { TranscriptionRecord } from '../stores/history.svelte';
import {
  dayLabel,
  emptyLabel,
  filterRecords,
  hasOriginal,
  highlightParts,
  previewText,
  type HistoryQuery,
} from './history';

const now = new Date(2026, 5, 15, 9, 0);

function record(id: string, over: Partial<TranscriptionRecord> = {}): TranscriptionRecord {
  return { id, text: id, timestamp: now, duration: 4, ...over };
}

const none: HistoryQuery = { text: '', filter: 'all', from: '', to: '', shortIds: new Set() };

describe('history rules', () => {
  it('labels by calendar day, not by elapsed hours', () => {
    expect(dayLabel(new Date(2026, 5, 14, 23, 0), now)).toBe('Yesterday');
    expect(dayLabel(new Date(2026, 5, 15, 0, 5), now)).toBe('Today');
  });

  it('filters by pill, date and text', () => {
    const records = [
      record('typed', { enhanced: true }),
      record('file', { audioPath: '/r/thoth_import_20260101_000000.wav' }),
      record('old', { timestamp: new Date(2026, 0, 2) }),
    ];
    const ids = (query: Partial<HistoryQuery>) =>
      filterRecords(records, { ...none, ...query }, now).map((r) => r.id);
    expect(ids({ filter: 'enhanced' })).toEqual(['typed']);
    expect(ids({ filter: 'files' })).toEqual(['file']);
    expect(ids({ filter: 'short', shortIds: new Set(['old']) })).toEqual(['old']);
    expect(ids({ to: '2026-01-31' })).toEqual(['old']);
    expect(ids({ text: 'FIL' })).toEqual(['file']);
  });

  it('finds a record by its weekday or DD/MM/YYYY date', () => {
    const records = [record('old', { timestamp: new Date(2026, 0, 2, 12) }), record('new')];
    for (const text of ['Friday', '02/01/2026']) {
      expect(filterRecords(records, { ...none, text }, now).map((r) => r.id)).toEqual(['old']);
    }
  });

  it('marks every match and keeps the text whole', () => {
    const parts = highlightParts('a.b then A.B', 'a.b');
    expect(parts.filter((p) => p.match).map((p) => p.text)).toEqual(['a.b', 'A.B']);
    expect(parts.map((p) => p.text).join('')).toBe('a.b then A.B');
  });

  it('offers the original whenever tidying changed the words, enhanced or not', () => {
    const tidied = record('x', { text: 'Meet at six.', rawText: 'Meet at five. Scratch that. Meet at six.' });
    expect(hasOriginal(tidied)).toBe(true);
    expect(hasOriginal({ ...tidied, enhanced: true })).toBe(true);
    expect(hasOriginal(record('y', { text: 'Same', rawText: 'Same' }))).toBe(false);
    expect(hasOriginal(record('z'))).toBe(false);
  });

  it('tells a scratched dictation apart from a silent one', () => {
    const scratched = record('x', { text: '', rawText: 'One. Scratch that.' });
    expect(emptyLabel(scratched)).toBe('Nothing left after tidying');
    expect(emptyLabel(record('y', { text: '' }))).toBe('No words came back');
  });

  it('starts a preview near a deep match', () => {
    expect(previewText(`${'word '.repeat(40)}needle`, 'needle')).toMatch(/^….*needle$/);
  });
});
