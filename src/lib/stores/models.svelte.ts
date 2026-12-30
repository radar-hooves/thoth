/**
 * The speech models: the manifest, the one download the backend runs at a time,
 * and what follows it. Held outside the tabs, so a download started on one tab
 * finishes while another is shown.
 */

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { toast } from 'svelte-sonner';

export interface ModelInfo {
  id: string;
  name: string;
  size_mb: number;
  downloaded: boolean;
  disk_size: number | null;
  recommended: boolean;
  languages: string[];
  update_available: boolean;
  selected: boolean;
  model_type: string;
  backend_available: boolean;
  /** Derived by the backend, which alone knows the platform and compiled features (#129). */
  accelerator?: string;
  /** Why it is likely too big for this machine; absent or null when it fits. */
  memory_warning?: string | null;
}

interface DownloadProgress {
  percentage: number;
  status: string;
}

type DownloadState = 'Idle' | 'Downloading' | 'Extracting' | 'Completed' | { Failed: string };

/** The model that types words as they are spoken; never the one that writes the text. */
export const isLiveModel = (model: ModelInfo) => model.model_type === 'nemo_streaming_transducer';

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

function createModelsStore() {
  let models = $state<ModelInfo[]>([]);
  let downloadState = $state<DownloadState>('Idle');
  let progress = $state<DownloadProgress | null>(null);
  let downloadingId = $state<string | null>(null);
  let initialisingId = $state<string | null>(null);
  let preparing = $state(false);
  let error = $state<string | null>(null);
  let loading = $state(true);
  let lastChecked = $state<string | null>(null);
  /** Whether the model dictation would use is on disk; null until known. */
  let selectedDownloaded = $state<boolean | null>(null);

  /** `silent` refreshes what is shown without a loading state or clearing an error. */
  async function load({ force = false, silent = false } = {}): Promise<void> {
    if (!silent) {
      loading = true;
      error = null;
    }
    try {
      models = await invoke<ModelInfo[]>('fetch_model_manifest', { forceRefresh: force });
      downloadState = await invoke<DownloadState>('get_download_progress');
      selectedDownloaded = await invoke<boolean>('check_model_downloaded', { modelId: null });
      lastChecked = await invoke<string | null>('get_manifest_update_time');
    } catch (e) {
      if (!silent) error = message(e);
    } finally {
      loading = false;
    }
  }

  async function loadEngine(model: ModelInfo | undefined): Promise<void> {
    if (model && isLiveModel(model)) {
      await invoke('apply_live_words');
    } else if (model?.model_type === 'fluidaudio_coreml') {
      // The download has already compiled and initialised it.
      await invoke('set_selected_model_id', { modelId: model.id });
    } else {
      const modelDir = await invoke<string>('get_model_directory');
      await invoke('init_transcription', { modelPath: modelDir });
    }
  }

  /** The menu bar says whether a model is downloaded. */
  function refreshTray(): void {
    invoke('refresh_tray_menu').catch((e) => console.warn('Failed to refresh tray menu:', e));
  }

  async function onComplete(): Promise<void> {
    const completed = downloadingId;
    downloadState = 'Completed';
    progress = null;
    downloadingId = null;
    preparing = true;
    try {
      await load({ silent: true });
      await loadEngine(models.find((m) => m.id === completed));
      await load({ silent: true });
    } catch (e) {
      toast.error('Model downloaded but failed to load', { description: message(e) });
    } finally {
      preparing = false;
      refreshTray();
    }
  }

  /** Listen for the backend's model events and read the manifest. */
  async function start(): Promise<() => void> {
    const stop = await Promise.all([
      listen<DownloadProgress>('model-download-progress', (e) => (progress = e.payload)),
      listen('model-download-complete', () => void onComplete()),
      listen<string>('model-download-error', (e) => {
        downloadState = { Failed: e.payload };
        progress = null;
      }),
      // The menu bar switches models too, and warm-up succeeds or fails on its own.
      listen('model-changed', () => void load({ silent: true })),
      listen('model-ready', () => void load({ silent: true })),
      listen<string>('model-init-failed', async (e) => {
        await load({ silent: true });
        const failed = models.find((m) => m.id === e.payload);
        error = `${failed?.name ?? e.payload} failed to load. Try downloading it again.`;
      }),
    ]);
    void load();
    return () => stop.forEach((unlisten) => unlisten());
  }

  /** Null downloads the backend's recommended model. */
  async function download(modelId: string | null): Promise<void> {
    error = null;
    downloadState = 'Downloading';
    downloadingId = modelId;
    try {
      await invoke('download_model', { modelId });
    } catch (e) {
      downloadState = { Failed: message(e) };
    }
  }

  async function reset(): Promise<void> {
    try {
      await invoke('reset_download_state');
      downloadState = 'Idle';
      progress = null;
      downloadingId = null;
    } catch (e) {
      error = message(e);
    }
  }

  async function select(model: ModelInfo): Promise<void> {
    error = null;
    initialisingId = model.id;
    try {
      await invoke('set_selected_model_id', { modelId: model.id });
      if (model.model_type === 'fluidaudio_coreml') {
        await invoke('init_fluidaudio_transcription');
      } else {
        const modelDir = await invoke<string>('get_model_directory');
        await invoke('init_transcription', { modelPath: modelDir });
      }
      await load({ silent: true });
    } catch (e) {
      error = message(e);
    } finally {
      initialisingId = null;
    }
  }

  async function remove(model: ModelInfo): Promise<void> {
    error = null;
    try {
      await invoke('delete_model', { modelId: model.id });
      refreshTray();
      await load({ silent: true });
    } catch (e) {
      error = message(e);
    }
  }

  return {
    get models() {
      return models;
    },
    get progress() {
      return progress;
    },
    get downloadingId() {
      return downloadingId;
    },
    get initialisingId() {
      return initialisingId;
    },
    get preparing() {
      return preparing;
    },
    get isDownloading() {
      return downloadState === 'Downloading' || downloadState === 'Extracting';
    },
    get isExtracting() {
      return downloadState === 'Extracting';
    },
    get failure() {
      return typeof downloadState === 'object' ? downloadState.Failed : null;
    },
    get error() {
      return error;
    },
    get loading() {
      return loading;
    },
    get lastChecked() {
      return lastChecked;
    },
    get selectedDownloaded() {
      return selectedDownloaded;
    },
    clearError: () => (error = null),
    load,
    start,
    download,
    reset,
    select,
    remove,
  };
}

export const modelsStore = createModelsStore();
