<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { toast } from 'svelte-sonner';
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import { Button } from '@poodle64/ui/button';
  import { SettingsGroup } from '@poodle64/ui/settings-window';
  import { SettingsRow } from '@poodle64/ui/settings-row';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import { settingsStore } from '../stores/settings.svelte';
  import { bannerText, friendlyNameFromId } from '../audio-device';
  import CompactSelect from '../windows/settings/CompactSelect.svelte';

  interface AudioLevelEvent {
    rms: number;
    peak: number;
  }

  const MIN_DB = -60;
  /** A null device id is the system default; the select needs a non-empty value to show a label. */
  const DEFAULT_VALUE = '__system_default__';

  let previewing = $state(false);
  let level = $state(0);
  let peak = $state(0);
  let unlisten: UnlistenFn | null = null;
  /** Counts tests, so one stopped while still starting closes the microphone again. */
  let generation = 0;

  const resolution = $derived(settingsStore.resolution);
  const banner = $derived(
    resolution ? bannerText(resolution, settingsStore.selectedDeviceId) : null
  );
  /** Said only when the device in use needs explaining. */
  const warning = $derived(
    banner && (!banner.ok || resolution?.reason === 'bluetooth_avoided')
      ? `${banner.title}: ${banner.detail}`
      : undefined
  );

  /** The saved device when it is not connected, so the select can still name it. */
  const missingDevice = $derived(
    resolution?.saved_missing && settingsStore.selectedDeviceId
      ? {
          value: settingsStore.selectedDeviceId,
          label: `${friendlyNameFromId(settingsStore.selectedDeviceId) ?? 'Saved microphone'} (not connected)`,
        }
      : null
  );
  const defaultDevice = $derived(settingsStore.audioDevices.find((d) => d.is_default));
  const options = $derived([
    {
      value: DEFAULT_VALUE,
      label: defaultDevice ? `System default (${defaultDevice.name})` : 'System default',
    },
    ...(missingDevice ? [missingDevice] : []),
    ...settingsStore.audioDevices.map((d) => ({ value: d.id, label: d.name })),
  ]);

  function meter(linear: number): number {
    if (linear <= 0) return 0;
    return Math.max(0, Math.min(1, (20 * Math.log10(linear) - MIN_DB) / -MIN_DB));
  }

  async function startPreview() {
    const mine = ++generation;
    previewing = true;
    try {
      const stop = await listen<AudioLevelEvent>('audio-level', (event) => {
        level = event.payload.rms;
        peak = event.payload.peak;
      });
      if (mine !== generation) return stop();
      unlisten = stop;
      await invoke('start_audio_preview', { deviceId: settingsStore.selectedDeviceId });
      // Stopped while opening, and not restarted since: close what has just opened.
      if (mine !== generation && !previewing) await invoke('stop_audio_preview');
    } catch (e) {
      toast.error('Microphone test failed', {
        description: e instanceof Error ? e.message : String(e),
      });
      await stopPreview();
    }
  }

  async function stopPreview() {
    if (!previewing) return;
    generation += 1;
    previewing = false;
    level = 0;
    peak = 0;
    unlisten?.();
    unlisten = null;
    try {
      await invoke('stop_audio_preview');
    } catch (e) {
      console.error('Failed to stop audio preview:', e);
    }
  }

  async function chooseDevice(value: string) {
    await settingsStore.selectAudioDevice(value === DEFAULT_VALUE ? null : value);
    if (previewing) {
      await stopPreview();
      await startPreview();
    }
  }

  async function refreshDevices() {
    await settingsStore.loadAudioDevices();
    if (!settingsStore.error) {
      const n = settingsStore.audioDevices.length;
      toast.success(`Devices refreshed: ${n} input ${n === 1 ? 'device' : 'devices'} found`);
    }
  }

  onMount(() => void settingsStore.loadAudioDevices());
  onDestroy(() => void stopPreview());
</script>

<svelte:document
  onvisibilitychange={() => {
    if (document.visibilityState === 'hidden') void stopPreview();
  }}
/>

<SettingsGroup title="Microphone">
  <SettingsRow
    label="Input device"
    controlId="audio-device-select"
    description={settingsStore.error ?? warning}
  >
    <CompactSelect
      id="audio-device-select"
      label="Input device"
      value={settingsStore.selectedDeviceId ?? DEFAULT_VALUE}
      {options}
      onchange={chooseDevice}
      disabled={settingsStore.isLoadingDevices}
      class="w-80"
    />
    <Button
      variant="outline"
      size="icon-sm"
      onclick={refreshDevices}
      disabled={settingsStore.isLoadingDevices}
      title="Refresh device list"
      aria-label="Refresh device list"
    >
      <RefreshCw class={settingsStore.isLoadingDevices ? 'animate-spin' : ''} />
    </Button>
  </SettingsRow>
  <SettingsRow label="Input level">
    <span class="text-muted-foreground text-xs">-60 dB</span>
    <div
      class="bg-muted relative h-1.5 w-36 overflow-hidden rounded-full"
      role="meter"
      aria-label="Input level"
      aria-valuemin={MIN_DB}
      aria-valuemax={0}
      aria-valuenow={Math.round(MIN_DB * (1 - meter(level)))}
    >
      <div class="meter-fill absolute inset-0" style:clip-path="inset(0 {100 - meter(level) * 100}% 0 0)"></div>
      {#if previewing && meter(peak) > 0.01}
        <div class="bg-foreground absolute top-0 h-full w-0.5" style:left="{meter(peak) * 100}%"></div>
      {/if}
    </div>
    <span class="text-muted-foreground text-xs">0 dB</span>
    <Button
      variant={previewing ? 'default' : 'outline'}
      size="sm"
      onclick={() => (previewing ? stopPreview() : startPreview())}
    >
      {previewing ? 'Stop' : 'Test'}
    </Button>
  </SettingsRow>
</SettingsGroup>

<style>
  .meter-fill {
    background: linear-gradient(
      90deg,
      var(--chart-2) 0%,
      var(--chart-2) 70%,
      var(--chart-3) 85%,
      var(--destructive) 100%
    );
  }
</style>
