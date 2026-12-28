<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { getVersion, setTheme } from '@tauri-apps/api/app';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import { WebviewWindow } from '@tauri-apps/api/webviewWindow';
  import { enable, disable, isEnabled } from '@tauri-apps/plugin-autostart';
  import { toast } from 'svelte-sonner';
  import { checkForUpdate, downloadAndInstall, getUpdaterState } from '@poodle64/ui/updater';
  import * as AlertDialog from '@poodle64/ui/alert-dialog';
  import { Button } from '@poodle64/ui/button';
  import { Segmented } from '@poodle64/ui/segmented';
  import { SettingsGroup } from '@poodle64/ui/settings-window';
  import { SettingsRow } from '@poodle64/ui/settings-row';
  import { Switch } from '@poodle64/ui/switch';
  import IntegrationsSettings from '../../components/IntegrationsSettings.svelte';
  import StoragePane from '../../components/StoragePane.svelte';
  import WhatsNewDialog from '../../components/WhatsNewDialog.svelte';
  import { configStore, type Appearance } from '../../stores/config.svelte';
  import { modelsStore } from '../../stores/models.svelte';
  import CompactSelect from './CompactSelect.svelte';
  import { applyWindowDecorations } from './decorations';
  import { applyUiScale } from './ui-scale';

  const isLinux = /Linux/.test(navigator.userAgent);
  const APPEARANCES: { value: Appearance; label: string }[] = [
    { value: 'system', label: 'System' },
    { value: 'light', label: 'Light' },
    { value: 'dark', label: 'Dark' },
  ];

  const updater = getUpdaterState();
  let version = $state('');
  let atLogin = $state(false);
  let atLoginError = $state<string | null>(null);
  let inDock = $state(false);
  let showNotes = $state(false);
  let storage = $state<StoragePane>();

  const updateStatus = $derived.by(() => {
    if (updater.state === 'checking') return 'Checking…';
    if (updater.state === 'downloading') return 'Downloading…';
    if (updater.state === 'available') return `${updater.updateVersion} available`;
    if (updater.state === 'up-to-date') return 'Up to date';
    if (updater.state === 'error') return updater.error || 'Check failed';
    return 'Not checked';
  });

  async function setAtLogin(on: boolean) {
    atLoginError = null;
    try {
      await (on ? enable() : disable());
      atLogin = on;
    } catch (error) {
      atLoginError = error instanceof Error ? error.message : String(error);
    }
  }

  async function setInDock(show: boolean) {
    try {
      await invoke('set_show_in_dock', { show });
      inDock = show;
    } catch (error) {
      toast.error('Failed to change the Dock icon', { description: String(error) });
    }
  }

  async function setAppearance(appearance: Appearance) {
    configStore.updateGeneral('appearance', appearance);
    if (!(await configStore.save())) return;
    try {
      await setTheme(appearance === 'system' ? null : appearance);
    } catch (error) {
      toast.error('Failed to change the appearance', { description: String(error) });
    }
  }

  const SCALES = [80, 90, 100, 110, 120].map((n) => ({ value: String(n), label: `${n}%` }));

  async function setUiScale(percent: number) {
    try {
      await applyUiScale(percent, [getCurrentWebview(), await WebviewWindow.getByLabel('history')]);
      configStore.updateGeneral('uiScale', percent);
      await configStore.save();
    } catch (error) {
      toast.error('Failed to change the interface size', { description: String(error) });
    }
  }

  /** Minutes; a value set by hand in config.json is listed too. */
  const ages = $derived.by(() => {
    const named = [
      [0, 'Never'],
      [15, '15 minutes'],
      [60, '1 hour'],
      [1440, '1 day'],
      [10080, '7 days'],
      [43200, '30 days'],
      [129600, '90 days'],
    ] as const;
    const current = configStore.general.historyMaxAgeMinutes;
    const options = named.map(([n, label]) => ({ value: String(n), label: String(label) }));
    if (!named.some(([n]) => n === current)) {
      options.push({ value: String(current), label: `${current} minutes` });
    }
    return options;
  });

  /** A shorter age waiting for the user to accept what it deletes. */
  let pendingAge = $state<number | null>(null);

  async function setMaxAge(minutes: number) {
    pendingAge = null;
    configStore.updateGeneral('historyMaxAgeMinutes', minutes);
    await configStore.save();
  }

  function chooseMaxAge(minutes: number) {
    const current = configStore.general.historyMaxAgeMinutes;
    const deletesMore = minutes > 0 && (current === 0 || minutes < current);
    if (deletesMore) pendingAge = minutes;
    else void setMaxAge(minutes);
  }

  async function setDecorations(on: boolean) {
    try {
      await applyWindowDecorations(on, [
        getCurrentWindow(),
        await WebviewWindow.getByLabel('history'),
      ]);
      configStore.updateGeneral('windowDecorations', on);
      await configStore.save();
    } catch (error) {
      toast.error('Failed to change window decorations', { description: String(error) });
    }
  }

  onMount(async () => {
    try {
      atLogin = await isEnabled();
    } catch {
      atLoginError = 'Failed to check autostart status';
    }
    try {
      inDock = await invoke<boolean>('get_show_in_dock');
      version = await getVersion();
    } catch (error) {
      console.error('Failed to read app state:', error);
    }
  });
</script>

<SettingsGroup title="General">
  <SettingsRow label="Launch at login" description={atLoginError ?? undefined} controlId="at-login">
    <Switch id="at-login" checked={atLogin} onCheckedChange={setAtLogin} />
  </SettingsRow>
  <SettingsRow
    label="Show in Dock"
    description="Menu bar icon stays visible when off"
    controlId="in-dock"
  >
    <Switch id="in-dock" checked={inDock} onCheckedChange={setInDock} />
  </SettingsRow>
  <SettingsRow label="Appearance">
    <Segmented
      size="sm"
      label="Appearance"
      options={APPEARANCES}
      bind:value={() => configStore.general.appearance, (value) => void setAppearance(value)}
    />
  </SettingsRow>
  <SettingsRow label="Interface size" controlId="ui-scale">
    <CompactSelect
      id="ui-scale"
      label="Interface size"
      value={String(configStore.general.uiScale)}
      options={SCALES}
      onchange={(value) => void setUiScale(Number(value))}
    />
  </SettingsRow>
  {#if isLinux}
    <SettingsRow label="Window decorations" controlId="decorations">
      <Switch
        id="decorations"
        checked={configStore.general.windowDecorations}
        onCheckedChange={setDecorations}
      />
    </SettingsRow>
  {/if}
</SettingsGroup>

<SettingsGroup title="Updates">
  <SettingsRow label="Thoth {version}">
    <span class="text-muted-foreground text-xs" role="status">
      {#if updater.state === 'up-to-date'}<span class="text-status-success" aria-hidden="true">●</span>{/if}
      {updateStatus}
    </span>
    <Button variant="outline" size="sm" onclick={() => (showNotes = true)}>What's new</Button>
    {#if updater.state === 'available'}
      <Button size="sm" onclick={downloadAndInstall}>Install</Button>
    {:else}
      <Button
        variant="outline"
        size="sm"
        disabled={updater.state === 'checking' || updater.state === 'downloading'}
        onclick={() => checkForUpdate()}
      >
        Check now
      </Button>
    {/if}
  </SettingsRow>
  <SettingsRow label="Check for updates automatically" controlId="auto-update">
    <Switch
      id="auto-update"
      checked={configStore.general.checkForUpdates}
      onCheckedChange={async (on) => {
        configStore.updateGeneral('checkForUpdates', on);
        await configStore.save();
      }}
    />
  </SettingsRow>
</SettingsGroup>

<SettingsGroup title="Privacy">
  <SettingsRow
    label="Delete history after"
    description="Removes dictation text and audio for good, checked each minute"
    controlId="history-age"
  >
    <!-- Remounted after the dialog, so a cancelled choice does not stay showing. -->
    {#key pendingAge === null}
      <CompactSelect
        id="history-age"
        label="Delete history after"
        value={String(configStore.general.historyMaxAgeMinutes)}
        options={ages}
        onchange={(value) => chooseMaxAge(Number(value))}
      />
    {/key}
  </SettingsRow>
</SettingsGroup>

<StoragePane bind:this={storage} />

<AlertDialog.Root
  bind:open={() => pendingAge !== null, (open) => !open && (pendingAge = null)}
>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Delete old history?</AlertDialog.Title>
      <AlertDialog.Description>
        Dictations older than {ages.find((a) => a.value === String(pendingAge))?.label}, including
        their audio and anything in the Trash, are deleted within a minute and cannot be recovered.
        Statistics will no longer count them. Meetings are not affected.
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action onclick={() => setMaxAge(pendingAge!)}>Delete</AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>

<IntegrationsSettings
  onreset={() => {
    void storage?.refresh();
    void modelsStore.load({ silent: true });
  }}
/>

{#if showNotes}
  <WhatsNewDialog force onclose={() => (showNotes = false)} />
{/if}
