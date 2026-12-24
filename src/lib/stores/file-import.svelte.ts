/**
 * The one file being imported. The backend takes one at a time.
 */

import { open } from '@tauri-apps/plugin-dialog';
import { toast } from 'svelte-sonner';
import { fileName } from '../utils/history';
import { historyStore } from './history.svelte';
import { NO_SPEECH_SENTINEL, pipelineStore, type PipelineResult } from './pipeline.svelte';

function createFileImport() {
  let phase = $state<'idle' | 'working' | 'done' | 'failed'>('idle');
  let name = $state('');
  let result = $state.raw<PipelineResult | null>(null);
  let error = $state('');
  let elapsed = $state(0);
  /** Bumped on start and cancel: a superseded run's outcome is ignored. */
  let run = 0;

  async function start(path: string): Promise<void> {
    if (phase === 'working') {
      toast.info('One file at a time: this one is still being transcribed');
      return;
    }
    const mine = ++run;
    const began = Date.now();
    name = fileName(path);
    result = null;
    phase = 'working';
    const outcome = await pipelineStore.transcribeFile(path);
    if (mine !== run) return;
    if (outcome.success && outcome.result) {
      result = outcome.result;
      elapsed = (Date.now() - began) / 1000;
      phase = 'done';
      await historyStore.reload();
      historyStore.select(outcome.result.transcriptionId);
    } else if (outcome.error?.includes(NO_SPEECH_SENTINEL)) {
      phase = 'idle';
    } else {
      error = outcome.error ?? 'Transcription failed';
      phase = 'failed';
    }
  }

  return {
    get phase() {
      return phase;
    },
    get name() {
      return name;
    },
    get result() {
      return result;
    },
    get error() {
      return error;
    },
    get elapsed() {
      return elapsed;
    },
    start,
    async pick(): Promise<void> {
      if (phase === 'working') return;
      // No extension filter: the backend decides by content and names what it cannot decode.
      const selected = await open({ multiple: false });
      if (selected) await start(selected);
    },
    async cancel(): Promise<void> {
      run++;
      phase = 'idle';
      await pipelineStore.cancel();
    },
    dismiss(): void {
      phase = 'idle';
    },
  };
}

export const fileImport = createFileImport();
