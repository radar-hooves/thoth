<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { writeText } from '@tauri-apps/plugin-clipboard-manager';
  import {
    configStore,
    type ExternalDictionaryStatus,
    type PublishStatus,
    type TelemetryStatus,
    type TypingTool,
  } from '../stores/config.svelte';
  import { toast } from 'svelte-sonner';
  import { SettingsGroup } from '@poodle64/ui/settings-window';
  import { SettingsRow } from '@poodle64/ui/settings-row';
  import { Switch } from '@poodle64/ui/switch';
  import * as Dialog from '@poodle64/ui/dialog';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import CompactSelect from '../windows/settings/CompactSelect.svelte';
  import { Button } from '@poodle64/ui/button';
  import { Input } from '@poodle64/ui/input';
  import * as AlertDialog from '@poodle64/ui/alert-dialog';
  import Eye from '@lucide/svelte/icons/eye';
  import EyeOff from '@lucide/svelte/icons/eye-off';
  import Copy from '@lucide/svelte/icons/copy';
  import Check from '@lucide/svelte/icons/check';

  interface Props {
    /** Called after every piece of Thoth data has been deleted. */
    onreset: () => void;
  }

  let { onreset }: Props = $props();

  const isLinux = /Linux/.test(navigator.userAgent);
  /** In the order the automatic chain considers them; each label says what it needs. */
  const TYPING_TOOLS: { value: TypingTool; label: string }[] = [
    { value: 'auto', label: 'Automatic' },
    { value: 'wtype', label: 'wtype (Wayland, not KDE or GNOME)' },
    { value: 'kwtype', label: 'kwtype (KDE)' },
    { value: 'dotool', label: 'dotool (/dev/uinput)' },
    { value: 'ydotool', label: 'ydotool (its own daemon)' },
    { value: 'xdotool', label: 'xdotool (X11 only)' },
    { value: 'enigo', label: 'Built-in' },
  ];
  const SYNC = [
    { value: 'off', label: 'Off' },
    { value: 'publish', label: 'Publish file' },
    { value: 'service', label: 'Shared service' },
  ];

  let open = $state(false);
  let showTelemetry = $state(false);
  let showDeleteAll = $state(false);
  let deletingAll = $state(false);

  interface IntegrationsStatus {
    apiEnabled: boolean;
    apiRunning: boolean;
    apiPort: number;
    mcpEnabled: boolean;
    hasToken: boolean;
  }

  let status = $state<IntegrationsStatus>({
    apiEnabled: false,
    apiRunning: false,
    apiPort: 8765,
    mcpEnabled: false,
    hasToken: false,
  });

  /** The live exporter and the saved values behind it; null until loaded. */
  let telemetry = $state<TelemetryStatus | null>(null);
  let endpoint = $state('');
  let headersHelper = $state('');
  let isTesting = $state(false);
  let isSavingTelemetry = $state(false);
  /** The last Test result: the crate's own class, never a URL or a header. */
  let probe = $state<{ ok: boolean; message: string } | null>(null);

  let token = $state<string | null>(null);
  let tokenRevealed = $state(false);
  let copied = $state(false);
  let showRotateDialog = $state(false);

  // Word-list publishing. The password field is write-only: nothing loads it back.
  let publishStatus = $state<PublishStatus | null>(null);
  let publishPassword = $state('');
  let isSavingPublish = $state(false);
  let isPublishingNow = $state(false);

  // External dictionary (word-list service). Same write-only password field.
  let extStatus = $state<ExternalDictionaryStatus | null>(null);
  let extPassword = $state('');
  let isSavingExt = $state(false);

  async function refreshExtStatus(): Promise<void> {
    try {
      extStatus = await invoke<ExternalDictionaryStatus>('get_external_dictionary_status');
    } catch (e) {
      console.error('Failed to load external dictionary status:', e);
    }
  }

  /** Persist the settings (+ password when typed), then sync once. */
  async function handleSaveExt(): Promise<void> {
    isSavingExt = true;
    try {
      const ext = configStore.externalDictionary;
      configStore.updateExternalDictionary('url', ext.url.trim());
      configStore.updateExternalDictionary('username', ext.username.trim());
      configStore.updateExternalDictionary('device', ext.device.trim());
      configStore.updateExternalDictionary('credentialHelper', ext.credentialHelper.trim());
      if (!(await configStore.save())) {
        toast.error('Failed to save external dictionary settings');
        return;
      }
      if (extPassword !== '') {
        try {
          await invoke('set_external_dictionary_password', { password: extPassword });
        } catch (e) {
          toast.error('Failed to store the password', {
            description: e instanceof Error ? e.message : String(e),
          });
          return;
        }
        extPassword = '';
      }
      extStatus = await invoke<ExternalDictionaryStatus>('sync_external_dictionary_now');
    } finally {
      isSavingExt = false;
    }
  }

  const extStatusMessage = $derived.by(() => {
    if (!extStatus) return null;
    if (extStatus.lastError) return { ok: false as const, text: extStatus.lastError };
    if (extStatus.lastSyncAt) {
      return { ok: true as const, text: `Last synced ${new Date(extStatus.lastSyncAt).toLocaleString()}` };
    }
    return null;
  });

  async function refreshStatus(): Promise<void> {
    try {
      status = await invoke<IntegrationsStatus>('get_integrations_status');
    } catch (e) {
      console.error('Failed to refresh integrations status:', e);
    }
  }

  async function loadToken(): Promise<void> {
    try {
      token = await invoke<string | null>('get_api_token');
    } catch (e) {
      console.error('Failed to load API token:', e);
    }
  }

  async function handleApiToggle(enabled: boolean): Promise<void> {
    try {
      await invoke('set_api_enabled', { enabled });
      await refreshStatus();
      if (enabled && !token) {
        await loadToken();
      }
    } catch (e) {
      toast.error('Failed to update API server', {
        description: e instanceof Error ? e.message : String(e),
      });
    }
  }

  async function handleMcpToggle(enabled: boolean): Promise<void> {
    try {
      await invoke('set_mcp_enabled', { enabled });
      await refreshStatus();
    } catch (e) {
      toast.error('Failed to update MCP server', {
        description: e instanceof Error ? e.message : String(e),
      });
    }
  }

  async function handleCopyToken(): Promise<void> {
    if (!token) return;
    try {
      await writeText(token);
      copied = true;
      setTimeout(() => {
        copied = false;
      }, 2000);
    } catch (e) {
      toast.error('Failed to copy token');
    }
  }

  async function handleRotateToken(): Promise<void> {
    showRotateDialog = false;
    try {
      token = await invoke<string>('rotate_api_token');
      tokenRevealed = false;
      await refreshStatus();
      toast.success('API token rotated', {
        description: 'The old token is now invalid. Update any connected clients.',
      });
    } catch (e) {
      toast.error('Failed to rotate API token', {
        description: e instanceof Error ? e.message : String(e),
      });
    }
  }

  async function loadTelemetry(): Promise<void> {
    try {
      const next = await invoke<TelemetryStatus>('plugin:telemetry|telemetry_get');
      telemetry = next;
      // Where the environment owns the exporter, the fields show what it set.
      endpoint = next.fromEnv ? next.endpoint : next.savedEndpoint;
      headersHelper = next.fromEnv ? next.headersHelper : next.savedHeadersHelper;
    } catch (e) {
      toast.error('Failed to load telemetry settings', {
        description: e instanceof Error ? e.message : String(e),
      });
    }
  }

  async function handleTestTelemetry(): Promise<void> {
    isTesting = true;
    probe = null;
    try {
      // The probe reports a refused or unreachable collector as `ok: false`, not
      // as a thrown error, so the result is what says whether it answered.
      const result = await invoke<{ ok: boolean; message: string }>(
        'plugin:telemetry|telemetry_probe',
        { endpoint, headersHelper },
      );
      probe = result.ok ? { ok: true, message: 'Ok' } : result;
    } catch (e) {
      probe = { ok: false, message: e instanceof Error ? e.message : String(e) };
    } finally {
      isTesting = false;
    }
  }

  async function handleSaveTelemetry(): Promise<void> {
    isSavingTelemetry = true;
    try {
      const next = await configStore.setTelemetry(endpoint, headersHelper);
      if (next) {
        telemetry = next;
        toast.success('Telemetry endpoint saved');
      } else {
        toast.error('Failed to save telemetry settings');
      }
    } finally {
      isSavingTelemetry = false;
    }
  }

  async function refreshPublishStatus(): Promise<void> {
    try {
      publishStatus = await invoke<PublishStatus>('get_publish_status');
    } catch (e) {
      console.error('Failed to load word-list publishing status:', e);
    }
  }

  const syncKind = $derived(
    configStore.externalDictionary.enabled
      ? 'service'
      : configStore.publish.enabled
        ? 'publish'
        : 'off'
  );

  /** Choosing one turns the other off, and syncs once if it already has an address. */
  async function chooseSync(kind: string): Promise<void> {
    configStore.updateExternalDictionary('enabled', kind === 'service');
    configStore.updatePublish('enabled', kind === 'publish');
    if (!(await configStore.save())) {
      toast.error('Failed to save word list sync');
      return;
    }
    await refreshPublishStatus();
    await refreshExtStatus();
    if (kind === 'publish' && configStore.publish.url) await runPublishNow();
    if (kind === 'service' && configStore.externalDictionary.url) await handleSaveExt();
  }

  function handlePublishUrlInput(event: Event): void {
    const input = event.target as HTMLInputElement;
    configStore.updatePublish('url', input.value);
  }

  function handlePublishUsernameInput(event: Event): void {
    const input = event.target as HTMLInputElement;
    configStore.updatePublish('username', input.value);
  }

  /** Persist URL + username (+ password when typed) and publish right away. */
  async function handleSavePublish(): Promise<void> {
    isSavingPublish = true;
    try {
      configStore.updatePublish('url', configStore.publish.url.trim());
      configStore.updatePublish('username', configStore.publish.username.trim());
      if (!(await configStore.save())) {
        toast.error('Failed to save word-list publishing settings');
        return;
      }
      if (publishPassword !== '') {
        try {
          await invoke('set_publish_password', { password: publishPassword });
        } catch (e) {
          toast.error('Failed to store the password', {
            description: e instanceof Error ? e.message : String(e),
          });
          return;
        }
        publishPassword = '';
      }
      await refreshPublishStatus();
      await runPublishNow();
    } finally {
      isSavingPublish = false;
    }
  }

  async function runPublishNow(): Promise<void> {
    isPublishingNow = true;
    try {
      publishStatus = await invoke<PublishStatus>('publish_now');
    } catch (e) {
      toast.error('Word list publishing failed', {
        description: e instanceof Error ? e.message : String(e),
      });
    } finally {
      isPublishingNow = false;
    }
  }

  const publishStatusMessage = $derived.by(() => {
    if (!publishStatus) return null;
    if (publishStatus.lastError) return { ok: false as const, text: publishStatus.lastError };
    if (publishStatus.lastPublishAt) {
      const when = new Date(publishStatus.lastPublishAt).toLocaleString();
      return { ok: true as const, text: `Last published ${when}` };
    }
    return null;
  });

  /** Nothing here is read, the API token included, until the section is opened. */
  async function toggle(): Promise<void> {
    open = !open;
    if (!open) return;
    await refreshStatus();
    await loadToken();
    await loadTelemetry();
    await refreshPublishStatus();
    await refreshExtStatus();
  }

  const telemetryState = $derived.by(() => {
    if (!telemetry) return '';
    if (telemetry.fromEnv) return "Set by this machine's environment";
    if (telemetry.endpoint && !telemetry.started) return 'Exporter did not start';
    return telemetry.started ? 'Exporter started' : 'Off: logs stay on this computer';
  });

  async function deleteAllData(): Promise<void> {
    showDeleteAll = false;
    deletingAll = true;
    try {
      await invoke('delete_all_data');
      toast.success('All data deleted');
      onreset();
    } catch (e) {
      toast.error('Failed to delete all data', {
        description: e instanceof Error ? e.message : String(e),
      });
    } finally {
      deletingAll = false;
    }
  }
</script>

{#snippet field(
  label: string,
  value: string,
  oninput: (value: string) => void,
  options: { placeholder?: string; type?: string; description?: string } = {}
)}
  <SettingsRow {label} description={options.description}>
    <Input
      type={options.type ?? 'text'}
      class="w-72 font-mono text-xs"
      aria-label={label}
      placeholder={options.placeholder}
      {value}
      oninput={(e) => oninput(e.currentTarget.value)}
    />
  </SettingsRow>
{/snippet}

{#snippet outcome(status: { ok: boolean; text: string } | null)}
  {#if status}
    <span class="text-xs {status.ok ? 'text-status-success' : 'text-status-error'}" role="status">
      {status.text}
    </span>
  {/if}
{/snippet}

<SettingsGroup>
  <button
    type="button"
    class="focus-visible:ring-ring flex min-h-10 w-full items-center gap-2 rounded-lg px-3.5 text-left outline-none focus-visible:ring-2 {open
      ? 'border-border/60 rounded-b-none border-b'
      : ''}"
    aria-expanded={open}
    onclick={toggle}
  >
    <ChevronRight class="size-3.5 transition-transform {open ? 'rotate-90' : ''}" />
    <span class="flex-1 text-[0.8125rem] font-semibold">Advanced</span>
    {#if !open}
      <span class="text-muted-foreground text-xs">Local API, MCP, word sync, telemetry, reset</span>
    {/if}
  </button>

  {#if open}
    <SettingsRow
      label="Local HTTP API"
      description={status.apiEnabled && tokenRevealed && token
        ? token
        : status.apiRunning
          ? `● Running on 127.0.0.1:${status.apiPort}`
          : 'Stopped'}
      class="[&_p]:break-all"
    >
      {#if status.apiEnabled && status.hasToken && token}
        <Button
          variant="outline"
          size="icon-sm"
          onclick={() => (tokenRevealed = !tokenRevealed)}
          aria-label={tokenRevealed ? 'Hide token' : 'Reveal token'}
        >
          {#if tokenRevealed}<EyeOff />{:else}<Eye />{/if}
        </Button>
        <Button variant="outline" size="sm" onclick={handleCopyToken}>
          {#if copied}<Check />{:else}<Copy />{/if}
          Copy token
        </Button>
        <Button variant="outline" size="sm" onclick={() => (showRotateDialog = true)}>Rotate…</Button>
      {/if}
      <Switch aria-label="Local HTTP API" checked={status.apiEnabled} onCheckedChange={handleApiToggle} />
    </SettingsRow>

    <SettingsRow
      label="MCP server"
      description={status.mcpEnabled && status.apiRunning
        ? `Serving at http://127.0.0.1:${status.apiPort}/mcp`
        : status.mcpEnabled
          ? 'Turn on the Local HTTP API to serve it'
          : undefined}
    >
      <Switch aria-label="MCP server" checked={status.mcpEnabled} onCheckedChange={handleMcpToggle} />
    </SettingsRow>

    <SettingsRow
      label="Word list sync"
      description="A shared service replaces the local lists; the previous ones are saved to ~/.thoth/dictionary_before_external.json."
    >
      <CompactSelect label="Word list sync" value={syncKind} options={SYNC} onchange={chooseSync} />
    </SettingsRow>

    {#if syncKind === 'publish'}
      {@render field(
        'File URL',
        configStore.publish.url,
        (v) => configStore.updatePublish('url', v),
        { type: 'url', placeholder: 'https://cloud.example/remote.php/dav/…/words.json' }
      )}
      {@render field('Username', configStore.publish.username, (v) =>
        configStore.updatePublish('username', v)
      )}
      {@render field('Password', publishPassword, (v) => (publishPassword = v), {
        type: 'password',
        placeholder: publishStatus?.hasPassword ? '••••••••' : 'App password',
        description: publishStatus?.hasPassword ? 'Stored; type to replace' : undefined,
      })}
      <SettingsRow label="Publishing">
        {@render outcome(publishStatusMessage)}
        <Button
          variant="outline"
          size="sm"
          onclick={runPublishNow}
          disabled={isPublishingNow || isSavingPublish}
        >
          {isPublishingNow ? 'Publishing…' : 'Publish now'}
        </Button>
        <Button size="sm" onclick={handleSavePublish} disabled={isSavingPublish || isPublishingNow}>
          {isSavingPublish ? 'Saving…' : 'Save'}
        </Button>
      </SettingsRow>
    {:else if syncKind === 'service'}
      {@render field(
        'Service URL',
        configStore.externalDictionary.url,
        (v) => configStore.updateExternalDictionary('url', v),
        { type: 'url', placeholder: 'https://words.example' }
      )}
      {@render field('Username', configStore.externalDictionary.username, (v) =>
        configStore.updateExternalDictionary('username', v)
      )}
      {@render field(
        'Device name',
        configStore.externalDictionary.device,
        (v) => configStore.updateExternalDictionary('device', v),
        { placeholder: "This computer's hostname" }
      )}
      {@render field(
        'Credential helper',
        configStore.externalDictionary.credentialHelper,
        (v) => configStore.updateExternalDictionary('credentialHelper', v),
        { description: 'A command that prints the password; replaces the one below' }
      )}
      {@render field('Password', extPassword, (v) => (extPassword = v), {
        type: 'password',
        placeholder: extStatus?.hasPassword ? '••••••••' : 'App password',
        description: extStatus?.hasPassword ? 'Stored; type to replace' : undefined,
      })}
      <SettingsRow label="Sync">
        {@render outcome(extStatusMessage)}
        <Button size="sm" onclick={handleSaveExt} disabled={isSavingExt}>
          {isSavingExt ? 'Saving…' : 'Save and sync'}
        </Button>
      </SettingsRow>
    {/if}

    <SettingsRow label="Telemetry (OTLP)" description={telemetryState}>
      <Button variant="outline" size="sm" onclick={() => (showTelemetry = true)}>Configure…</Button>
    </SettingsRow>

    {#if isLinux}
      <SettingsRow label="Typing tool" description="Tried first; the others still follow it">
        <CompactSelect
          label="Typing tool"
          value={configStore.transcription.typingTool}
          options={TYPING_TOOLS}
          onchange={async (tool) => {
            configStore.updateTranscription('typingTool', tool as TypingTool);
            await configStore.save();
          }}
        />
      </SettingsRow>
    {/if}

    <SettingsRow label="Reset Thoth" description="Removes all models, history and settings">
      <Button
        variant="outline"
        size="sm"
        class="border-destructive dark:border-destructive text-destructive hover:text-destructive"
        disabled={deletingAll}
        onclick={() => (showDeleteAll = true)}
      >
        {deletingAll ? 'Deleting…' : 'Delete all data…'}
      </Button>
    </SettingsRow>
  {/if}
</SettingsGroup>

<Dialog.Root bind:open={showTelemetry}>
  <Dialog.Content class="max-h-[85vh] max-w-md overflow-y-auto">
    <Dialog.Header>
      <Dialog.Title>Telemetry (OTLP)</Dialog.Title>
      <Dialog.Description>
        Sends Thoth's own logs and traces to a collector you run. Nothing you dictate goes with them.
      </Dialog.Description>
    </Dialog.Header>
    <label class="flex flex-col gap-1 text-xs font-medium">
      Endpoint
      <Input
        type="url"
        class="h-7 font-mono text-xs"
        aria-label="Telemetry endpoint"
        bind:value={endpoint}
        disabled={!telemetry || telemetry.fromEnv}
        placeholder="https://otlp.example"
      />
      <span class="text-muted-foreground font-normal">
        The OTLP/HTTP base; /v1/logs and /v1/traces are appended.
      </span>
    </label>
    <label class="flex flex-col gap-1 text-xs font-medium">
      Authorisation helper
      <Input
        class="h-7 font-mono text-xs"
        aria-label="Authorisation helper command"
        bind:value={headersHelper}
        disabled={!telemetry || telemetry.fromEnv}
        placeholder="a command that prints JSON headers"
      />
      <span class="text-muted-foreground font-normal">
        Thoth runs it and sends the headers it prints, so the bearer never lands in its settings.
      </span>
    </label>
    <p class="text-muted-foreground m-0 text-xs">{telemetryState}</p>
    <div class="flex items-center gap-2">
      <Button
        variant="outline"
        size="sm"
        onclick={handleTestTelemetry}
        disabled={isTesting || endpoint.trim() === ''}
      >
        {isTesting ? 'Testing…' : 'Test'}
      </Button>
      {#if !telemetry?.fromEnv}
        <Button size="sm" onclick={handleSaveTelemetry} disabled={isSavingTelemetry || !telemetry}>
          {isSavingTelemetry ? 'Saving…' : 'Save'}
        </Button>
      {/if}
      {@render outcome(probe ? { ok: probe.ok, text: probe.message } : null)}
    </div>
  </Dialog.Content>
</Dialog.Root>

<AlertDialog.Root bind:open={showRotateDialog}>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Rotate API token</AlertDialog.Title>
      <AlertDialog.Description>
        This generates a new token and immediately invalidates the current one. Any client using the
        old token will stop working until reconfigured.
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action variant="destructive" onclick={handleRotateToken}>
        Rotate token
      </AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>

<AlertDialog.Root bind:open={showDeleteAll}>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Delete all Thoth data?</AlertDialog.Title>
      <AlertDialog.Description>
        This will permanently delete all Thoth data including models, recordings, transcription
        history, settings, and the Neural Engine cache. This cannot be undone.
      </AlertDialog.Description>
    </AlertDialog.Header>
    <AlertDialog.Footer>
      <AlertDialog.Cancel>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action variant="destructive" onclick={deleteAllData}>
        Delete Everything
      </AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
