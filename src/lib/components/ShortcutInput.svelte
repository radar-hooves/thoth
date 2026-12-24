<script lang="ts">
  /**
   * One key binding as a key cap: click to record, clear or reset on hover or focus.
   *
   * Capture is a mode of the Rust keyboard service: entering it unregisters every
   * shortcut and leaving it registers them again from config, so it is left on
   * Escape, on blur, on unmount and when the window hides. Wayland has no key
   * polling, so there the page reports the keys itself.
   */
  import { onDestroy } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import { toast } from 'svelte-sonner';
  import X from '@lucide/svelte/icons/x';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import {
    formatForDisplay,
    reportShortcutFailures,
    validateShortcut,
    type ShortcutConflict,
  } from '../stores/shortcuts.svelte';

  interface Props {
    /** Accelerator string; empty when unbound. */
    value: string;
    /** The accessible name. */
    label: string;
    /** The backend's binding, empty when it binds none; undefined until known. */
    defaultValue?: string;
    onchange: (accelerator: string) => void | Promise<void>;
    onclear: () => void;
    onreset: () => void;
  }

  let { value, label, defaultValue, onchange, onclear, onreset }: Props = $props();

  let cap = $state<HTMLButtonElement>();
  let capturing = $state(false);
  let pendingKeys = $state<string[]>([]);
  let invalid = $state(false);
  let webviewMode = false;
  let unlisteners: UnlistenFn[] = [];
  /** Counts captures, so one cancelled while still starting undoes itself. */
  let generation = 0;

  const modified = $derived(defaultValue !== undefined && value !== defaultValue);
  const MODIFIERS = ['Cmd', 'Ctrl', 'Alt', 'Shift', 'Super', 'Meta', 'Win'];

  function release() {
    for (const unlisten of unlisteners) unlisten();
    unlisteners = [];
    window.removeEventListener('keydown', onKeydown, true);
    document.removeEventListener('visibilitychange', onVisibility);
  }

  async function exit() {
    try {
      reportShortcutFailures(await invoke<ShortcutConflict[]>('exit_capture_mode'));
    } catch (error) {
      console.error('Failed to leave capture mode:', error);
    }
  }

  async function stop() {
    if (!capturing) return;
    generation += 1;
    capturing = false;
    pendingKeys = [];
    release();
    await exit();
  }

  function onVisibility() {
    if (document.visibilityState === 'hidden') void stop();
  }

  async function start() {
    if (capturing) return;
    const mine = ++generation;
    capturing = true;
    // WebKit does not focus a clicked button, and without focus there is no blur.
    cap?.focus();
    invalid = false;
    pendingKeys = [];
    // Capture phase, so Escape is claimed before the window frame reads it.
    window.addEventListener('keydown', onKeydown, true);
    document.addEventListener('visibilitychange', onVisibility);

    try {
      const listening = await Promise.all([
        listen<{ keys: string[]; accelerator: string; isValid: boolean }>(
          'key-capture-update',
          ({ payload }) => {
            pendingKeys = payload.keys;
            invalid =
              !!payload.accelerator &&
              !payload.isValid &&
              payload.keys.some((k) => !MODIFIERS.includes(k));
          }
        ),
        listen<{ accelerator: string; isValid: boolean }>(
          'key-capture-complete',
          async ({ payload }) => {
            if (payload.isValid) {
              const problem = validateShortcut(payload.accelerator);
              // Saved before capture mode is left, which registers from config.
              if (problem) toast.error(problem);
              else await onchange(payload.accelerator);
            }
            await stop();
          }
        ),
      ]);
      if (mine !== generation) {
        for (const unlisten of listening) unlisten();
        return;
      }
      unlisteners = listening;
      const mode = await invoke<string>('enter_capture_mode');
      if (mine !== generation) {
        await exit();
        return;
      }
      webviewMode = mode === 'webview';
    } catch (error) {
      toast.error('Could not record a shortcut', {
        description: String(error).includes('Accessibility permission required')
          ? 'Accessibility permission is required: press Grant at the top of this tab.'
          : String(error),
      });
      await stop();
    }
  }

  async function onKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault();
      await stop();
      return;
    }
    if (!webviewMode) return;
    event.preventDefault();
    if (['Control', 'Shift', 'Alt', 'Meta'].includes(event.key)) {
      pendingKeys = [
        event.ctrlKey && 'Ctrl',
        event.shiftKey && 'Shift',
        event.altKey && 'Alt',
        event.metaKey && 'Super',
      ].filter((k): k is string => !!k);
      return;
    }
    try {
      await invoke('report_key_event', {
        key: event.key,
        code: event.code,
        ctrl: event.ctrlKey,
        shift: event.shiftKey,
        alt: event.altKey,
        meta: event.metaKey,
        eventType: 'keydown',
      });
    } catch (error) {
      console.error('Failed to report key event:', error);
    }
  }

  onDestroy(() => void stop());
</script>

<span class="group relative inline-flex">
  <button
    bind:this={cap}
    type="button"
    aria-label={label}
    class={[
      'focus-visible:ring-ring h-7 min-w-9 rounded-md border px-2.5 font-mono text-xs whitespace-nowrap outline-none focus-visible:ring-2',
      capturing
        ? 'border-ring bg-muted text-primary italic'
        : value
          ? 'border-border-strong bg-muted border-b-2'
          : 'border-border-strong text-muted-foreground border-dashed font-sans',
      invalid && 'border-destructive text-destructive',
    ]}
    onclick={start}
    onblur={stop}
  >
    {#if capturing}
      {pendingKeys.length > 0 ? pendingKeys.join(' + ') : 'Press keys…'}
    {:else if value}
      {formatForDisplay(value)}
    {:else}
      Record key…
    {/if}
  </button>
  {#if !capturing}
    <span
      class="absolute -top-2.5 -right-2 flex gap-0.5 opacity-0 group-focus-within:opacity-100 group-hover:opacity-100"
    >
      {#if modified}
        <button
          type="button"
          class="bg-card border-border-strong hover:text-primary flex size-4.5 items-center justify-center rounded-full border"
          aria-label="Reset {label} to default"
          title="Reset to default"
          onclick={onreset}
        >
          <RotateCcw class="size-2.5" />
        </button>
      {/if}
      {#if value}
        <button
          type="button"
          class="bg-card border-border-strong hover:text-destructive flex size-4.5 items-center justify-center rounded-full border"
          aria-label="Clear {label}"
          title="Clear shortcut"
          onclick={onclear}
        >
          <X class="size-2.5" />
        </button>
      {/if}
    </span>
  {/if}
</span>
