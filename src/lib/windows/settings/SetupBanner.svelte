<script lang="ts">
  /** What still stands between the person and their first dictation; nothing once it is done. */
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { Button } from '@poodle64/ui/button';
  import { Progress } from '@poodle64/ui/progress';
  import { SettingsGroup } from '@poodle64/ui/settings-window';
  import { SettingsRow } from '@poodle64/ui/settings-row';
  import { modelsStore } from '../../stores/models.svelte';
  import ModelSizeDialog from '../../components/ModelSizeDialog.svelte';

  interface Permissions {
    microphone: boolean;
    accessibility: boolean;
  }

  let permissions = $state<Permissions | null>(null);
  const missing = $derived(
    permissions
      ? [!permissions.microphone && 'Microphone', !permissions.accessibility && 'Accessibility']
          .filter(Boolean)
          .join(' and ')
      : ''
  );
  const modelMissing = $derived(modelsStore.selectedDownloaded === false);
  const recommended = $derived(
    modelsStore.models.find((m) => m.recommended && m.backend_available)
  );
  let asking = $state(false);
  const busy = $derived(modelsStore.isDownloading || modelsStore.preparing);

  const modelStatus = $derived.by(() => {
    if (modelsStore.preparing) return 'Preparing the transcription engine…';
    if (modelsStore.isDownloading) {
      return `Downloading… ${Math.round(modelsStore.progress?.percentage ?? 0)}%`;
    }
    return modelsStore.failure ?? 'Runs entirely on this machine. Nothing is sent to the cloud.';
  });

  async function checkPermissions() {
    try {
      permissions = await invoke<Permissions>('get_permissions');
    } catch (error) {
      console.error('Failed to check permissions:', error);
    }
  }

  function grant() {
    invoke('request_permissions').catch((error) => {
      console.error('Failed to request permissions:', error);
    });
  }

  async function retry() {
    await modelsStore.reset();
    await modelsStore.download(recommended?.id ?? null);
  }

  function downloadRecommended() {
    if (recommended?.memory_warning) asking = true;
    else void modelsStore.download(recommended?.id ?? null);
  }

  onMount(() => {
    void checkPermissions();
    const unlisten = listen('permission-changed', () => void checkPermissions());
    return () => void unlisten.then((stop) => stop());
  });
</script>

<svelte:window
  onfocus={() => {
    void checkPermissions();
    void modelsStore.load({ silent: true });
  }}
/>

<ModelSizeDialog
  model={asking ? (recommended ?? null) : null}
  onconfirm={() => {
    asking = false;
    void modelsStore.download(recommended?.id ?? null);
  }}
  oncancel={() => (asking = false)}
/>

{#if modelMissing || missing}
  <SettingsGroup title="Finish setup">
    {#if modelMissing}
      <SettingsRow label="Speech model" description={modelStatus}>
        {#if busy}
          <Progress
            value={modelsStore.preparing ? null : (modelsStore.progress?.percentage ?? 0)}
            class="w-40"
          />
        {:else if modelsStore.failure}
          <Button size="sm" onclick={retry}>Retry download</Button>
        {:else}
          <Button variant="ghost" size="sm" onclick={() => (location.hash = 'speech')}>
            Choose another
          </Button>
          <Button size="sm" onclick={downloadRecommended}>
            Download recommended
          </Button>
        {/if}
      </SettingsRow>
    {/if}
    {#if missing}
      <SettingsRow label="{missing} access" description="Allow each when the system asks.">
        <Button size="sm" onclick={grant}>Grant</Button>
      </SettingsRow>
    {/if}
  </SettingsGroup>
{/if}
