/**
 * Pure rules of the History window: labels, grouping, filtering, highlighting.
 */

import type { TranscriptionRecord } from '../stores/history.svelte';

export type HistoryFilter = 'all' | 'enhanced' | 'files' | 'short';

export interface HistoryQuery {
  text: string;
  filter: HistoryFilter;
  /** `YYYY-MM-DD`, or empty for open-ended. */
  from: string;
  to: string;
  shortIds: ReadonlySet<string>;
}

/** An imported file's converted copy is named `thoth_import_<stamp>.wav`. */
export function isImport(audioPath: string | undefined): boolean {
  return fileName(audioPath).startsWith('thoth_import_');
}

export function fileName(path: string | undefined): string {
  return path?.split(/[\\/]/).pop() ?? '';
}

/** Any record whose recogniser words differ from the saved text can be shown either way. */
export function hasOriginal(record: TranscriptionRecord): boolean {
  return !!record.rawText && record.rawText !== record.text;
}

/** What to say for a record with no text: the recogniser may still have heard words. */
export function emptyLabel(record: { rawText?: string } | undefined): string {
  return record?.rawText?.trim() ? 'Nothing left after tidying' : 'No words came back';
}

export function wordCount(text: string): number {
  return text.split(/\s+/).filter(Boolean).length;
}

export function timeLabel(date: Date): string {
  return date.toLocaleTimeString('en-AU', { hour: 'numeric', minute: '2-digit' });
}

/** Calendar-day label: Today, Yesterday, then the date. */
export function dayLabel(date: Date, now = new Date()): string {
  const midnight = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((midnight(now) - midnight(date)) / 86_400_000);
  if (days === 0) return 'Today';
  if (days === 1) return 'Yesterday';
  return date.toLocaleDateString('en-AU', {
    day: 'numeric',
    month: 'short',
    year: date.getFullYear() === now.getFullYear() ? undefined : 'numeric',
  });
}

/** Weekday name and DD/MM/YYYY, for search. */
function searchDate(date: Date): string {
  const parts = { weekday: 'long', day: '2-digit', month: '2-digit', year: 'numeric' } as const;
  return date.toLocaleDateString('en-AU', parts).toLowerCase();
}

export function isFiltering(query: HistoryQuery): boolean {
  return query.text.trim() !== '' || query.filter !== 'all' || query.from !== '' || query.to !== '';
}

export function filterRecords(
  records: TranscriptionRecord[],
  query: HistoryQuery,
  now = new Date()
): TranscriptionRecord[] {
  if (!isFiltering(query)) return records;
  const needle = query.text.trim().toLowerCase();
  const from = query.from ? new Date(`${query.from}T00:00:00`) : null;
  const to = query.to ? new Date(`${query.to}T23:59:59.999`) : null;
  return records.filter((record) => {
    if (query.filter === 'enhanced' && !record.enhanced) return false;
    if (query.filter === 'files' && !isImport(record.audioPath)) return false;
    if (query.filter === 'short' && !query.shortIds.has(record.id)) return false;
    if (from && record.timestamp < from) return false;
    if (to && record.timestamp > to) return false;
    return (
      !needle ||
      record.text.toLowerCase().includes(needle) ||
      dayLabel(record.timestamp, now).toLowerCase().includes(needle) ||
      searchDate(record.timestamp).includes(needle)
    );
  });
}

export interface TextPart {
  text: string;
  match: boolean;
}

/** Split `text` around every case-insensitive occurrence of `query`. */
export function highlightParts(text: string, query: string): TextPart[] {
  const needle = query.trim();
  if (!needle) return [{ text, match: false }];
  const escaped = needle.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return text
    .split(new RegExp(`(${escaped})`, 'gi'))
    .map((part, index) => ({ text: part, match: index % 2 === 1 }))
    .filter((part) => part.text !== '');
}

/** The preview starts near the first match, so a hit deep in a long text shows. */
export function previewText(text: string, query: string): string {
  const flat = text.replace(/\s+/g, ' ').trim();
  const at = query.trim() ? flat.toLowerCase().indexOf(query.trim().toLowerCase()) : -1;
  const start = at > 60 ? flat.lastIndexOf(' ', at - 30) + 1 : 0;
  return (start ? '…' : '') + flat.slice(start, start + 160);
}
