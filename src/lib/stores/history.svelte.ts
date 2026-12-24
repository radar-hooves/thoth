/**
 * The History window's records, trash and Short set.
 */

import { invoke } from '@tauri-apps/api/core';
import { toast } from 'svelte-sonner';

/** Transcription record structure matching SQLite backend */
export interface TranscriptionRecord {
  id: string;
  text: string;
  timestamp: Date;
  duration: number;
  audioPath?: string;
  enhanced?: boolean;
  rawText?: string;
  enhancementPrompt?: string;
  transcriptionModelName?: string;
  transcriptionDurationSeconds?: number;
  enhancementModelName?: string;
  enhancementDurationSeconds?: number;
}

/** Serialised form from backend (dates as ISO strings, camelCase field names) */
interface TranscriptionRecordRaw {
  id: string;
  text: string;
  createdAt: string;
  durationSeconds: number | null;
  audioPath: string | null;
  isEnhanced: boolean;
  rawText: string | null;
  enhancementPrompt: string | null;
  transcriptionModelName: string | null;
  transcriptionDurationSeconds: number | null;
  enhancementModelName: string | null;
  enhancementDurationSeconds: number | null;
}

interface TrashEntry {
  id: string;
  textPreview: string;
  createdAt: string;
  durationSeconds: number | null;
  audioPath: string | null;
}

const PAGE_SIZE = 50;
/** The backend reads a missing limit as 100, so "all" is a number. */
const ALL = 1_000_000;

/** Convert raw record from backend to typed record */
function parseRecord(raw: TranscriptionRecordRaw): TranscriptionRecord {
  return {
    id: raw.id,
    text: raw.text,
    timestamp: new Date(raw.createdAt),
    duration: raw.durationSeconds ?? 0,
    audioPath: raw.audioPath ?? undefined,
    enhanced: raw.isEnhanced,
    rawText: raw.rawText ?? undefined,
    enhancementPrompt: raw.enhancementPrompt ?? undefined,
    transcriptionModelName: raw.transcriptionModelName ?? undefined,
    transcriptionDurationSeconds: raw.transcriptionDurationSeconds ?? undefined,
    enhancementModelName: raw.enhancementModelName ?? undefined,
    enhancementDurationSeconds: raw.enhancementDurationSeconds ?? undefined,
  };
}

function createHistoryStore() {
  let records = $state.raw<TranscriptionRecord[]>([]);
  let trash = $state.raw<TranscriptionRecord[]>([]);
  let shortIds = $state.raw<ReadonlySet<string>>(new Set());
  let total = $state(0);
  let hasMore = $state(true);
  let selectedId = $state<string | null>(null);

  // One operation at a time, so a reload never lands over a page or a delete.
  let queue: Promise<unknown> = Promise.resolve();

  function queued(failure: string, task: () => Promise<void>): Promise<boolean> {
    const run = queue.then(async () => {
      try {
        await task();
        return true;
      } catch (e) {
        console.error(`${failure}:`, e);
        toast.error(`${failure}: ${e instanceof Error ? e.message : String(e)}`);
        return false;
      }
    });
    queue = run;
    return run;
  }

  async function page(offset: number, limit: number): Promise<TranscriptionRecord[]> {
    const raw = await invoke<TranscriptionRecordRaw[]>('list_all_transcriptions', {
      offset,
      limit,
    });
    hasMore = raw.length === limit;
    return raw.map(parseRecord);
  }

  async function count(): Promise<void> {
    const stats = await invoke<{ totalCount: number }>('get_transcription_stats_cmd');
    total = stats?.totalCount ?? records.length;
  }

  async function readTrash(): Promise<void> {
    const entries = await invoke<TrashEntry[]>('list_trash');
    // Listed by when each was dictated, so the day headings run in order.
    trash = (entries ?? [])
      .map((entry) => ({
        id: entry.id,
        text: entry.textPreview,
        timestamp: new Date(entry.createdAt),
        duration: entry.durationSeconds ?? 0,
        audioPath: entry.audioPath ?? undefined,
      }))
      .sort((a, b) => b.timestamp.getTime() - a.timestamp.getTime());
  }

  function drop(ids: string[]): void {
    const gone = new Set(ids);
    records = records.filter((r) => !gone.has(r.id));
  }

  return {
    get records() {
      return records;
    },
    get trash() {
      return trash;
    },
    get shortIds() {
      return shortIds;
    },
    get total() {
      return total;
    },
    get hasMore() {
      return hasMore;
    },
    get selectedId() {
      return selectedId;
    },
    select(id: string | null): void {
      selectedId = id;
    },

    /** Re-read what is loaded. A selection on the newest record follows the newest. */
    reload: () =>
      queued('Failed to load transcriptions', async () => {
        const followsNewest = selectedId === null || selectedId === records[0]?.id;
        const limit = hasMore || !records.length ? Math.max(PAGE_SIZE, records.length) : ALL;
        records = await page(0, limit);
        if (followsNewest) selectedId = records[0]?.id ?? null;
        await count();
        await readTrash();
      }),

    loadMore: () =>
      queued('Failed to load more transcriptions', async () => {
        if (!hasMore) return;
        const known = new Set(records.map((r) => r.id));
        const next = await page(records.length, PAGE_SIZE);
        records = [...records, ...next.filter((r) => !known.has(r.id))];
      }),

    loadAll: () =>
      queued('Failed to load transcriptions', async () => {
        if (hasMore) records = await page(0, ALL);
      }),

    loadShort: () =>
      queued('Failed to find short recordings', async () => {
        const found = await invoke<{ id: string }[]>('get_cruft_candidates');
        shortIds = new Set((found ?? []).map((c) => c.id));
      }),

    remove: (ids: string[]) =>
      queued('Failed to delete', async () => {
        for (const id of ids) {
          await invoke('delete_transcription_by_id', { id });
          drop([id]);
        }
        await count();
      }),

    removeAll: () =>
      queued('Failed to clear history', async () => {
        await invoke('delete_all_transcriptions_cmd');
        records = [];
        hasMore = false;
        selectedId = null;
        await count();
      }),

    quarantine: (ids: string[]) =>
      queued('Failed to move to Trash', async () => {
        await invoke('quarantine_recordings', { ids });
        drop(ids);
        await count();
        await readTrash();
      }),

    restore: (id: string) =>
      queued('Restore failed', async () => {
        await invoke('restore_recordings', { ids: [id] });
        records = await page(0, hasMore ? Math.max(PAGE_SIZE, records.length + 1) : ALL);
        await count();
        await readTrash();
      }),

    purge: (id: string) =>
      queued('Delete failed', async () => {
        await invoke('purge_trash', { ids: [id] });
        await readTrash();
      }),

    update(id: string, updates: Partial<TranscriptionRecord>): void {
      records = records.map((r) => (r.id === id ? { ...r, ...updates } : r));
    },

    async copy(text: string): Promise<void> {
      try {
        await navigator.clipboard.writeText(text);
        toast.success('Copied to clipboard');
      } catch (e) {
        console.error('Failed to copy to clipboard:', e);
        toast.error('Could not copy to the clipboard');
      }
    },
  };
}

export const historyStore = createHistoryStore();
