<script lang="ts">
  import { SettingsGroup } from '@poodle64/ui/settings-window';
  import { SettingsRow } from '@poodle64/ui/settings-row';
  import { Button } from '@poodle64/ui/button';
  import { Badge } from '@poodle64/ui/badge';
  import { Progress } from '@poodle64/ui/progress';
  import * as AlertDialog from '@poodle64/ui/alert-dialog';
  import { invoke } from '@tauri-apps/api/core';
  import Captions from '@lucide/svelte/icons/captions';
  import Circle from '@lucide/svelte/icons/circle';
  import CircleDot from '@lucide/svelte/icons/circle-dot';
  import { configStore } from '../stores/config.svelte';
  import { isLiveModel, modelsStore, type ModelInfo } from '../stores/models.svelte';
  import ModelSizeDialog from './ModelSizeDialog.svelte';
  import CompactSelect from '../windows/settings/CompactSelect.svelte';
  import { formatBytes } from '#lib/utils/format.js';

  const UNLOAD = [
    { value: 'never', label: 'Never' },
    { value: '300', label: 'After 5 minutes' },
    { value: '900', label: 'After 15 minutes' },
    { value: '1800', label: 'After 30 minutes' },
    { value: '3600', label: 'After 1 hour' },
  ];

  let modelToDelete = $state<ModelInfo | null>(null);
  let checking = $state(false);
  let languageChoice = $state<{
    options: { code: string; name: string }[];
    hint: string;
  } | null>(null);

  // The offer follows the model in use.
  $effect(() => {
    void modelsStore.models.find((m) => m.selected)?.id;
    invoke<NonNullable<typeof languageChoice>>('dictation_language_choice')
      .then((choice) => (languageChoice = choice))
      .catch((e) => console.warn('Failed to read the dictation languages:', e));
  });
  let oversized = $state<{ model: ModelInfo; proceed: () => void } | null>(null);

  /** Run a download or switch, asking first when the model is likely too big. */
  function sized(model: ModelInfo, proceed: () => void) {
    if (model.memory_warning) oversized = { model, proceed };
    else proceed();
  }

  /** The one in use, then the recommended, the installed, and by name. */
  const sorted = $derived(
    [...modelsStore.models].sort(
      (a, b) =>
        Number(b.selected) - Number(a.selected) ||
        Number(b.recommended) - Number(a.recommended) ||
        Number(b.downloaded) - Number(a.downloaded) ||
        a.name.localeCompare(b.name)
    )
  );
  const busy = $derived(modelsStore.isDownloading || modelsStore.initialisingId !== null);

  function languages({ languages }: ModelInfo): string {
    if (languages.length === 0) return 'All languages';
    if (languages.length > 3) return `${languages.length} languages`;
    return languages.map((l) => l.toUpperCase()).join(', ');
  }

  function details(model: ModelInfo): string {
    if (modelsStore.downloadingId === model.id) {
      if (modelsStore.failure) return `Download failed: ${modelsStore.failure}`;
      if (modelsStore.progress) return modelsStore.progress.status;
      return modelsStore.isExtracting ? 'Extracting model files…' : 'Preparing download…';
    }
    if (modelsStore.initialisingId === model.id) {
      return model.model_type === 'fluidaudio_coreml'
        ? 'Compiling for Neural Engine… this may take a minute'
        : 'Loading model…';
    }
    if (!model.backend_available) {
      if (model.model_type === 'fluidaudio_coreml') return 'Requires macOS with Apple Silicon.';
      if (model.model_type === 'nemo_transducer') return 'Requires the Parakeet backend.';
      return 'Backend not available in this build.';
    }
    const size =
      model.downloaded && model.disk_size ? formatBytes(model.disk_size) : `${model.size_mb} MB`;
    return [
      model.memory_warning ? 'May be too big for this computer' : null,
      isLiveModel(model) ? 'Live words' : null,
      model.accelerator || model.model_type,
      languages(model),
      size,
    ]
      .filter(Boolean)
      .join(' · ');
  }

  function icon(model: ModelInfo) {
    if (isLiveModel(model)) return Captions;
    return model.selected ? CircleDot : Circle;
  }

  async function checkForUpdates() {
    checking = true;
    try {
      await modelsStore.load({ force: true });
    } finally {
      checking = false;
    }
  }

  async function setLanguage(code: string) {
    configStore.updateTranscription('language', code);
    await configStore.save();
  }

  async function setUnload(value: string) {
    configStore.updateTranscription(
      'modelIdleUnloadSecs',
      value === 'never' ? null : Number(value)
    );
    await configStore.save();
  }

  function confirmDelete() {
    if (modelToDelete) void modelsStore.remove(modelToDelete);
    modelToDelete = null;
  }
</script>

<svelte:window onfocus={() => modelsStore.load({ silent: true })} />

<SettingsGroup title="Speech recognition">
  {#if modelsStore.error}
    <SettingsRow label="Something went wrong" description={modelsStore.error} role="alert">
      <Button variant="ghost" size="sm" onclick={modelsStore.clearError}>Dismiss</Button>
    </SettingsRow>
  {/if}
  {#each sorted as model (model.id)}
    <SettingsRow label={model.name} description={details(model)} icon={icon(model)}>
      {#if modelsStore.downloadingId === model.id && modelsStore.failure}
        <Button variant="outline" size="sm" onclick={modelsStore.reset}>Reset</Button>
      {:else if modelsStore.downloadingId === model.id && modelsStore.isDownloading}
        <Progress value={modelsStore.progress?.percentage ?? null} class="w-32" />
      {:else if modelsStore.initialisingId === model.id}
        <Progress value={null} class="w-32" />
      {:else}
        {#if model.selected && model.downloaded}
          <Badge variant="outline" class="border-primary/50 bg-primary/10 text-primary">Active</Badge>
        {:else if model.selected}
          <Badge variant="destructive">Not installed</Badge>
        {:else if model.recommended && !model.downloaded}
          <Badge variant="outline">Recommended</Badge>
        {/if}
        {#if model.downloaded}
          {#if model.update_available}
            <Badge variant="outline">Update</Badge>
          {/if}
          {#if !model.selected && !isLiveModel(model)}
            <Button
              variant="outline"
              size="sm"
              onclick={() => sized(model, () => modelsStore.select(model))}
              disabled={busy || !model.backend_available}
            >
              {model.backend_available ? 'Use' : 'Unavailable'}
            </Button>
          {/if}
          <Button variant="ghost" size="sm" onclick={() => (modelToDelete = model)} disabled={busy}>
            Remove
          </Button>
        {:else}
          <Button
            variant="outline"
            size="sm"
            onclick={() => sized(model, () => modelsStore.download(model.id))}
            disabled={busy || !model.backend_available}
          >
            {#if !model.backend_available}
              Unavailable
            {:else if model.model_type === 'fluidaudio_coreml'}
              Initialise
            {:else}
              Download
            {/if}
          </Button>
        {/if}
      {/if}
    </SettingsRow>
  {:else}
    <SettingsRow label={modelsStore.loading ? 'Loading models…' : 'No models available'}>
      <span></span>
    </SettingsRow>
  {/each}
  {#if languageChoice?.options.length}
    {@const chosen = configStore.transcription.language}
    {@const offered = languageChoice.options.some((o) => o.code === chosen)}
    <SettingsRow label="Dictation language" description={languageChoice.hint}>
      <CompactSelect
        label="Dictation language"
        value={offered ? chosen : 'en'}
        options={languageChoice.options.map((o) => ({ value: o.code, label: o.name }))}
        onchange={setLanguage}
        disabled={languageChoice.options.length === 1}
      />
    </SettingsRow>
  {/if}
  <SettingsRow label="Unload model when idle">
    <CompactSelect
      label="Unload model when idle"
      value={String(configStore.transcription.modelIdleUnloadSecs ?? 'never')}
      options={UNLOAD}
      onchange={setUnload}
    />
  </SettingsRow>
  <SettingsRow label="Model updates">
    {#if modelsStore.lastChecked}
      <span class="text-muted-foreground text-xs">
        Last checked {new Date(modelsStore.lastChecked).toLocaleDateString('en-AU')}
      </span>
    {/if}
    <Button
      variant="outline"
      size="sm"
      onclick={checkForUpdates}
      disabled={checking || modelsStore.isDownloading}
    >
      {checking ? 'Checking…' : 'Check for model updates'}
    </Button>
  </SettingsRow>
</SettingsGroup>

<ModelSizeDialog
  model={oversized?.model ?? null}
  onconfirm={() => {
    oversized?.proceed();
    oversized = null;
  }}
  oncancel={() => (oversized = null)}
/>

<AlertDialog.Root
  open={modelToDelete !== null}
  onOpenChange={(open) => {
    if (!open) modelToDelete = null;
  }}
>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Delete model?</AlertDialog.Title>
      <AlertDialog.Description>
        Delete "{modelToDelete?.name}"? You will need to download it again to use it.
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action variant="destructive" onclick={confirmDelete}>Delete</AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
