<script lang="ts">
  /**
   * The History window's root. This window lives for the whole run, so it owns
   * the pipeline's feedback, the update checks, What's New and tray rebuilds.
   */
  import { invoke } from '@tauri-apps/api/core';
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import { startUpdateChecks } from '@poodle64/ui/updater';
  import WhatsNewDialog from './lib/components/WhatsNewDialog.svelte';
  import History from './lib/windows/History.svelte';
  import { configStore } from './lib/stores/config.svelte';
  import { pipelineStore } from './lib/stores/pipeline.svelte';

  let isInitialising = $state(true);
  let initError = $state<string | null>(null);

  // A derived boolean, so reloading the config does not restart the checks.
  const checkForUpdates = $derived(!isInitialising && configStore.general.checkForUpdates);

  // Checks now and every six hours while the setting is on; turning it off stops them.
  $effect(() => {
    if (checkForUpdates) return startUpdateChecks();
  });

  onMount(() => {
    const listeners: Promise<UnlistenFn>[] = [
      listen('config-saved', () => void configStore.load()),
      listen('tray-rebuild-needed', () => {
        invoke('refresh_tray_menu').catch((e) => console.warn('Failed to refresh tray menu:', e));
      }),
      // The indicator window has a console of its own.
      listen<{ message: string }>('indicator-log', (event) => {
        if (import.meta.env.DEV) console.log('[App]', event.payload.message);
      }),
    ];

    void (async () => {
      try {
        await configStore.load();
        await pipelineStore.initialise();
      } catch (e) {
        console.error('[App] Initialisation failed:', e);
        initError = e instanceof Error ? e.message : String(e);
      }
      isInitialising = false;
    })();

    return () => {
      pipelineStore.cleanup();
      listeners.forEach((l) => void l.then((unlisten) => unlisten()));
    };
  });
</script>

{#if isInitialising}
  <div class="text-muted-foreground flex h-dvh items-center justify-center text-sm" role="status">
    Initialising…
  </div>
{:else if initError}
  <div class="error-container flex h-dvh flex-col items-center justify-center gap-2 p-6 text-center">
    <h2 class="text-destructive font-semibold">Initialisation Error</h2>
    <p class="text-muted-foreground text-sm">{initError}</p>
  </div>
{:else}
  <History />
  <WhatsNewDialog />
{/if}
