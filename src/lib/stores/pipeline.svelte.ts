/**
 * Pipeline state management for the recording to transcription to output flow.
 *
 * This store orchestrates the complete transcription pipeline:
 * 1. Recording audio
 * 2. Transcribing audio to text
 * 3. Filtering and dictionary replacements
 * 4. Optional AI enhancement
 * 5. Output (clipboard copy and/or paste at cursor)
 * 6. Saving to history
 */

import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { toast } from 'svelte-sonner';
import { soundStore } from './sound.svelte';

/** Debug logging — only active in development builds */
const debug = import.meta.env.DEV ? (...args: unknown[]) => console.log('[Pipeline]', ...args) : () => {};

/** Pipeline execution states */
export type PipelineState = 'idle' | 'recording' | 'converting' | 'transcribing' | 'filtering' | 'enhancing' | 'outputting' | 'completed' | 'failed';

/** Pipeline execution result */
export interface PipelineResult {
  /** Whether the pipeline completed successfully */
  success: boolean;
  /** Final transcribed text (after all processing) */
  text: string;
  /** Raw transcription text (before filtering/enhancement) */
  rawText: string;
  /** Whether the text was enhanced by AI */
  isEnhanced: boolean;
  /** Duration of the audio in seconds */
  durationSeconds: number | null;
  /** Path to the audio file */
  audioPath: string | null;
  /** Error message if the pipeline failed */
  error: string | null;
  /** ID of the saved transcription record */
  transcriptionId: string | null;
  transcriptionModelName?: string | null;
  transcriptionDurationSeconds?: number | null;
  enhancementModelName?: string | null;
  enhancementDurationSeconds?: number | null;
}

/** Progress event from the backend */
interface PipelineProgress {
  state: PipelineState;
  message: string;
}

/**
 * Sentinel error message emitted by the Rust backend when transcription produces no
 * text (silent recording). Must match pipeline.rs `NO_SPEECH_ERROR` exactly.
 * Used to suppress error UI on both the import path and the retranscribe path.
 */
export const NO_SPEECH_SENTINEL = 'Transcription produced no text';

/** Create the pipeline store */
function createPipelineStore() {
  // Reactive state
  let state = $state<PipelineState>('idle');
  let message = $state<string>('');
  let isRunning = $state<boolean>(false);
  let recordingStartTime = $state<number | null>(null);
  let recordingDuration = $state<number>(0);

  // Event listeners
  let unlisteners: UnlistenFn[] = [];
  let isInitialised = false;

  /**
   * Initialise the pipeline store and set up event listeners
   */
  async function initialise(): Promise<void> {
    debug('initialise() called, isInitialised:', isInitialised, 'unlisteners:', unlisteners.length);
    // Always clean up existing listeners first (handles HMR where state may be stale)
    if (unlisteners.length > 0) {
      debug(' Cleaning up existing listeners first');
      cleanup();
    }
    isInitialised = true;

    // Authoritative state mirror: the backend is the single source of truth.
    // This listener owns `state` and `isRunning`. Nothing else sets them.
    // The payload is always derived from get_pipeline_state() on the Rust side,
    // so a late completion from clip A cannot clobber an active clip-B recording
    // (because get_pipeline_state() prioritises is_recording()).
    const recordingStateUnlisten = await listen<PipelineState>('recording-state', (event) => {
      const incoming = event.payload;
      debug(' recording-state event received:', incoming);
      const started = incoming === 'recording' && state !== 'recording';
      state = incoming;
      isRunning = state !== 'idle' && state !== 'completed' && state !== 'failed';
      // Every start, whatever triggered it (the record key, the tray, MCP, the
      // Recorder button), arrives here, so the duration clock starts here too.
      if (started) {
        recordingStartTime = Date.now();
        recordingDuration = 0;
        startDurationTimer();
      } else if (state !== 'recording') {
        recordingStartTime = null;
      }
      debug(' State mirrored to:', state, 'isRunning:', isRunning);
    });
    unlisteners.push(recordingStateUnlisten);

    // Progress events: update the display message only.
    // State is owned by recording-state; pipeline-progress must not set it.
    // Exception: on a failed transition, surface the error to the user via
    // toast and error sound. This listener is the SINGLE owner of failure
    // feedback: every genuine pipeline failure emits a `failed` progress event
    // (including the detached recording path, which no imperative caller can
    // catch), so the imperative call sites deliberately no longer also play the
    // error sound. The no-speech sentinel is excluded; it is handled separately
    // (a gentle info toast) and must not produce an error noise on a
    // deliberately silent recording.
    const progressUnlisten = await listen<PipelineProgress>('pipeline-progress', (event) => {
      debug(' pipeline-progress message update:', event.payload.message);
      message = event.payload.message;
      if (event.payload.state === 'failed' && event.payload.message !== NO_SPEECH_SENTINEL) {
        toast.error(event.payload.message);
        soundStore.playError();
      }
    });
    unlisteners.push(progressUnlisten);

    // Listen for cancellation events
    const cancelUnlisten = await listen('pipeline-cancelled', () => {
      state = 'idle';
      isRunning = false;
      recordingStartTime = null;
      recordingDuration = 0;
    });
    unlisteners.push(cancelUnlisten);

    // Show a toast when AI enhancement is toggled via the global shortcut
    const enhancementShortcutUnlisten = await listen<{
      enabled: boolean;
      promptName: string;
    }>('enhancement-toggled-shortcut', (event) => {
      const { enabled, promptName } = event.payload;
      if (enabled) {
        toast.info(`AI Enhancement: On — ${promptName}`);
      } else {
        toast.info('AI Enhancement: Off');
      }
    });
    unlisteners.push(enhancementShortcutUnlisten);

    // Surface the Wayland global-shortcut portal result. This event only fires
    // on Linux/Wayland; on macOS and Linux/X11 it never arrives, so listening
    // is harmless elsewhere. Without this, a compositor that cannot bind global
    // shortcuts would leave the user pressing a hotkey that silently does
    // nothing — the toast tells them why and what to do instead.
    const waylandShortcutsUnlisten = await listen<{
      available: boolean;
      message: string;
      bindings: [string, string][];
    }>('wayland-shortcuts-status', (event) => {
      const { available, message } = event.payload;
      if (available) {
        toast.success(message);
      } else {
        toast.warning(message, { duration: 10000 });
      }
    });
    unlisteners.push(waylandShortcutsUnlisten);

    // One-time advisory on Linux/Wayland when `wtype` is not installed, so the
    // user understands why text insertion may prompt for permission. Only fires
    // on Linux/Wayland without wtype; silent everywhere else.
    const typingAdvisoryUnlisten = await listen<string>('text-insertion-advisory', (event) => {
      toast.info(event.payload, { duration: 12000 });
    });
    unlisteners.push(typingAdvisoryUnlisten);

    // Something went wrong with a dictation. Rust plays the sound.
    const noticeUnlisten = await listen<{ title: string; detail: string; cause: string | null }>('dictation-notice', (event) => {
      const { title, detail, cause } = event.payload;
      toast.warning(title, {
        description: cause ? `${detail}\n${cause}` : detail,
        descriptionClass: 'whitespace-pre-line',
        duration: 15000,
      });
    });
    unlisteners.push(noticeUnlisten);

    // AI enhancement was skipped (a dictation over the length cap) or its
    // reply was discarded (implausibly short or long) — the unenhanced
    // transcript still pasted, so this is informational, not a failure.
    const enhancementSkippedUnlisten = await listen<string>('enhancement-skipped', (event) => {
      toast.info(event.payload, { duration: 8000 });
    });
    unlisteners.push(enhancementSkippedUnlisten);

    // Notify when the configured microphone is unavailable and recording fell
    // back to the system default (e.g. an unplugged USB mic). Deduped in Rust to
    // one toast per distinct missing device.
    const deviceFallbackUnlisten = await listen<string>('audio-device-fallback', (event) => {
      toast.warning(event.payload, { duration: 8000 });
    });
    unlisteners.push(deviceFallbackUnlisten);

    // The record key never comes through here: Rust starts and stops it
    // (pipeline::hotkey_toggle) and this store mirrors the state events.

    // Seed the mirror from the backend's current state so a reload/HMR shows
    // the true state rather than defaulting to idle.
    try {
      const backendState = await invoke<PipelineState>('get_pipeline_state');
      debug(' Seeding state from backend:', backendState);
      state = backendState;
      isRunning = state !== 'idle' && state !== 'completed' && state !== 'failed';
    } catch (e) {
      console.warn('[Pipeline] Failed to seed state from backend:', e);
    }

    debug(' Initialization complete, state:', state, 'isRunning:', isRunning);
  }

  /**
   * Clean up event listeners
   */
  function cleanup(): void {
    for (const unlisten of unlisteners) {
      unlisten();
    }
    unlisteners = [];
    isInitialised = false;
  }

  /**
   * Cancel the current pipeline execution
   */
  async function cancel(): Promise<{ success: boolean; error?: string }> {
    if (!isRunning) {
      return { success: true }; // Nothing to cancel
    }

    try {
      // Hide recording indicator
      try {
        await invoke('hide_recording_indicator');
      } catch (e) {
        console.warn('[Pipeline] Failed to hide recording indicator:', e);
      }
      await invoke('pipeline_cancel');
      state = 'idle';
      isRunning = false;
      recordingStartTime = null;
      recordingDuration = 0;
      return { success: true };
    } catch (e) {
      const errorMsg = `${e}`;
      return { success: false, error: errorMsg };
    }
  }

  /**
   * Transcribe an imported audio file (any audio, or the audio track of a video)
   */
  async function transcribeFile(filePath: string): Promise<{ success: boolean; result?: PipelineResult; error?: string }> {
    debug(' transcribeFile() called:', filePath);
    if (isRunning) {
      return { success: false, error: 'Pipeline is already running' };
    }

    isRunning = true;

    try {

      // Rust applies the saved settings and never pastes or submits a file's text.
      const result = await invoke<PipelineResult>('pipeline_transcribe_file', { filePath });

      if (result.success) {
        state = 'completed';
        return { success: true, result };
      } else {
        state = 'failed';
        return { success: false, error: result.error ?? 'Unknown error' };
      }
    } catch (e) {
      const errorMsg = `${e}`;
      if (errorMsg.includes(NO_SPEECH_SENTINEL)) {
        // Silent import: not an error from the user's perspective.
        state = 'idle';
        toast.info('No speech detected');
        return { success: false, error: errorMsg };
      }
      console.error('[Pipeline] Exception in transcribeFile:', errorMsg);
      state = 'failed';
      return { success: false, error: errorMsg };
    } finally {
      isRunning = false;
    }
  }

  /**
   * Start the duration timer for recording
   */
  function startDurationTimer(): void {
    const interval = setInterval(() => {
      if (recordingStartTime && state === 'recording') {
        recordingDuration = Math.floor((Date.now() - recordingStartTime) / 1000);
      } else {
        clearInterval(interval);
      }
    }, 100);
  }

  /**
   * Format duration as MM:SS
   */
  function formatDuration(seconds: number): string {
    const mins = Math.floor(seconds / 60);
    const secs = seconds % 60;
    return `${mins}:${secs.toString().padStart(2, '0')}`;
  }

  return {
    get message() {
      return message;
    },
    get isRecording() {
      return state === 'recording';
    },
    get isProcessing() {
      return state === 'converting' || state === 'transcribing' || state === 'filtering' || state === 'enhancing' || state === 'outputting';
    },
    get formattedDuration() {
      return formatDuration(recordingDuration);
    },

    // Actions
    initialise,
    cleanup,
    transcribeFile,
    cancel,
  };
}

/** Singleton pipeline store instance */
export const pipelineStore = createPipelineStore();
