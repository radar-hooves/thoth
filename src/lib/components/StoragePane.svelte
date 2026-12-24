<script lang="ts">
  /** Disk use by category, and the two caches a person can clear. */
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { toast } from 'svelte-sonner';
  import { SettingsGroup } from '@poodle64/ui/settings-window';
  import { SettingsRow } from '@poodle64/ui/settings-row';
  import { Button } from '@poodle64/ui/button';
  import * as AlertDialog from '@poodle64/ui/alert-dialog';
  import { formatBytes } from '#lib/utils/format.js';
  import { modelsStore } from '../stores/models.svelte';

  interface StorageUsage {
    modelsBytes: number;
    recordingsBytes: number;
    databaseBytes: number;
    configBytes: number;
    fluidaudioBytes: number;
    totalBytes: number;
    recordingCount: number;
  }

  let usage = $state<StorageUsage | null>(null);
  let error = $state<string | null>(null);
  let confirming = $state<'recordings' | 'fluidaudio' | null>(null);
  let working = $state(false);

  export async function refresh(): Promise<void> {
    try {
      usage = await invoke<StorageUsage>('get_storage_usage');
      error = null;
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }

  const parts = $derived(
    usage
      ? [
          { label: 'Models', bytes: usage.modelsBytes + usage.fluidaudioBytes, tone: 'bg-primary' },
          { label: 'Recordings', bytes: usage.recordingsBytes, tone: 'bg-status-success' },
          { label: 'Database', bytes: usage.databaseBytes, tone: 'bg-status-warning' },
          { label: 'Config', bytes: usage.configBytes, tone: 'bg-muted-foreground' },
        ]
      : []
  );

  async function run(action: () => Promise<string>, failure: string) {
    confirming = null;
    working = true;
    try {
      toast.success(await action());
      await refresh();
    } catch (e) {
      toast.error(failure, { description: e instanceof Error ? e.message : String(e) });
    } finally {
      working = false;
    }
  }

  const clearRecordings = () =>
    run(async () => {
      const deleted = await invoke<number>('delete_all_recordings');
      return `Deleted ${deleted} recording${deleted === 1 ? '' : 's'}`;
    }, 'Failed to delete recordings');

  const clearCache = () =>
    run(async () => {
      await invoke('delete_fluidaudio_cache');
      // Clearing it also drops the Neural Engine model's ready marker.
      await modelsStore.load({ silent: true });
      return 'Neural Engine cache cleared';
    }, 'Failed to clear the Neural Engine cache');

  onMount(() => void refresh());
</script>

<svelte:window onfocus={refresh} />

<SettingsGroup title="Storage">
  {#if error}
    <SettingsRow label="Storage unavailable" description={error} role="alert">
      <Button variant="outline" size="sm" onclick={refresh}>Retry</Button>
    </SettingsRow>
  {:else if usage}
    <div class="border-border/60 flex flex-col gap-1.5 border-b px-3.5 py-2">
      <div class="flex flex-wrap items-baseline justify-between gap-x-3">
        <span class="text-[0.8125rem]">
          <span class="font-semibold">{formatBytes(usage.totalBytes)}</span> on disk
        </span>
        <span class="text-muted-foreground text-xs">
          {parts.map((p) => `${p.label} ${formatBytes(p.bytes)}`).join(' · ')}
        </span>
      </div>
      <div
        class="bg-muted flex h-1.5 w-full gap-px overflow-hidden rounded-full"
        role="img"
        aria-label="Storage breakdown chart"
      >
        {#each parts as part (part.label)}
          {#if part.bytes > 0}
            <div
              class="min-w-[3px] {part.tone}"
              style:width="{(part.bytes / usage.totalBytes) * 100}%"
              title="{part.label}: {formatBytes(part.bytes)}"
            ></div>
          {/if}
        {/each}
      </div>
    </div>
    <SettingsRow
      label="Saved audio"
      description="{usage.recordingCount} recordings · {formatBytes(usage.recordingsBytes)}"
    >
      <Button
        variant="outline"
        size="sm"
        disabled={usage.recordingsBytes === 0 || working}
        onclick={() => (confirming = 'recordings')}
      >
        Clear recordings…
      </Button>
    </SettingsRow>
    {#if usage.fluidaudioBytes > 0}
      <SettingsRow
        label="Neural Engine cache"
        description="Compiled CoreML models · {formatBytes(usage.fluidaudioBytes)}"
      >
        <Button
          variant="outline"
          size="sm"
          disabled={working}
          onclick={() => (confirming = 'fluidaudio')}
        >
          Clear cache…
        </Button>
      </SettingsRow>
    {/if}
  {:else}
    <SettingsRow label="Calculating storage use…"><span></span></SettingsRow>
  {/if}
</SettingsGroup>

<AlertDialog.Root
  open={confirming === 'recordings'}
  onOpenChange={(open) => {
    if (!open) confirming = null;
  }}
>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Delete all recordings?</AlertDialog.Title>
      <AlertDialog.Description>
        This will permanently delete all audio recording files. This cannot be undone.
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action variant="destructive" onclick={clearRecordings}>Delete</AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>

<AlertDialog.Root
  open={confirming === 'fluidaudio'}
  onOpenChange={(open) => {
    if (!open) confirming = null;
  }}
>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Delete Neural Engine cache?</AlertDialog.Title>
      <AlertDialog.Description>
        It recompiles automatically on next use, which may take a minute.
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action variant="destructive" onclick={clearCache}>Delete</AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
