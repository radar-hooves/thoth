/**
 * Sound feedback for Thoth: whether the recording cues play, how loud, and the
 * error cue.
 */

import { invoke } from "@tauri-apps/api/core";

/** Create the sound service store with reactive state */
function createSoundStore() {
  let isEnabled = $state<boolean>(true);
  /** Cue volume, 0.0 (silent) to 1.0 (full). Backend clamps and persists it. */
  let volume = $state<number>(1);
  let isLoading = $state<boolean>(false);

  /**
   * Load the current sound enabled state from the backend
   */
  async function load(): Promise<void> {
    isLoading = true;

    try {
      isEnabled = await invoke<boolean>("are_sounds_enabled");
      volume = await invoke<number>("get_sound_volume");
    } catch (e) {
      console.error("Failed to load sound settings:", e);
    } finally {
      isLoading = false;
    }
  }

  /**
   * Set the cue volume (0.0 to 1.0).
   *
   * Applies optimistically so the slider tracks the pointer, then reverts on
   * failure; a slider that lags a round-trip per pixel feels broken.
   */
  async function setVolume(next: number): Promise<boolean> {
    const previous = volume;
    volume = Math.min(1, Math.max(0, next));

    try {
      await invoke("set_sound_volume", { volume });
      return true;
    } catch (e) {
      volume = previous;
      console.error("Failed to update sound volume:", e);
      return false;
    }
  }

  /**
   * Set whether sounds are enabled
   */
  async function setEnabled(enabled: boolean): Promise<boolean> {
    isLoading = true;

    try {
      await invoke("set_sounds_enabled", { enabled });
      isEnabled = enabled;
      return true;
    } catch (e) {
      console.error("Failed to update sound settings:", e);
      return false;
    } finally {
      isLoading = false;
    }
  }

  /**
   * Play the error sound
   */
  async function playError(): Promise<void> {
    try {
      await invoke("play_error_sound");
    } catch (e) {
      console.error("Failed to play error sound:", e);
    }
  }

  return {
    // State (getters for reactive access)
    get isEnabled() {
      return isEnabled;
    },
    get volume() {
      return volume;
    },
    get isLoading() {
      return isLoading;
    },
    // Actions
    load,
    setEnabled,
    setVolume,
    playError,
  };
}

/** Singleton sound store instance */
export const soundStore = createSoundStore();
