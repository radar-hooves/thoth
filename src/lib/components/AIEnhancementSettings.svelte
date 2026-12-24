<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount, untrack } from 'svelte';
  import { toast } from 'svelte-sonner';
  import { superForm, defaults } from 'sveltekit-superforms';
  import { zod4 } from 'sveltekit-superforms/adapters';
  import { SettingsGroup } from '@poodle64/ui/settings-window';
  import { SettingsRow } from '@poodle64/ui/settings-row';
  import { Button } from '@poodle64/ui/button';
  import * as Dialog from '@poodle64/ui/dialog';
  import * as Form from '@poodle64/ui/form';
  import { Input } from '@poodle64/ui/input';
  import { Textarea } from '@poodle64/ui/textarea';
  import { Switch } from '@poodle64/ui/switch';
  import Eye from '@lucide/svelte/icons/eye';
  import EyeOff from '@lucide/svelte/icons/eye-off';
  import { configStore } from '../stores/config.svelte';
  import CompactSelect from '../windows/settings/CompactSelect.svelte';
  import { promptSchema } from '#lib/schemas/prompt.js';

  interface PromptTemplate {
    id: string;
    name: string;
    template: string;
    isBuiltin: boolean;
  }

  const BACKENDS = [
    { value: 'ollama', label: 'Ollama' },
    { value: 'openai_compat', label: 'OpenAI-compatible' },
  ];

  let available = $state(false);
  let models = $state<string[]>([]);
  let isChecking = $state(false);
  let showApiKey = $state(false);
  let showServer = $state(false);
  let showPrompts = $state(false);
  let prompts = $state<PromptTemplate[]>([]);
  let error = $state<string | null>(null);
  let isEditing = $state(false);
  let editingPrompt = $state<PromptTemplate | null>(null);

  const promptForm = superForm(defaults(zod4(promptSchema)), {
    SPA: true,
    validators: zod4(promptSchema),
    async onUpdate({ form: f }) {
      if (!f.valid) return;
      const prompt: PromptTemplate = {
        id: editingPrompt?.id || generateId(f.data.name),
        name: f.data.name.trim(),
        template: f.data.template.trim(),
        isBuiltin: false,
      };
      try {
        await invoke('save_custom_prompt_cmd', { prompt });
        await loadPrompts();
        isEditing = false;
        editingPrompt = null;
        invoke('refresh_tray_menu').catch(() => {});
      } catch (e) {
        toast.error(e instanceof Error ? e.message : 'Failed to save prompt');
      }
    },
  });

  const { form: formData, enhance, reset } = promptForm;

  const enhancement = $derived(configStore.config.enhancement);
  const openai = $derived(enhancement.backend === 'openai_compat');
  const selectedPrompt = $derived(prompts.find((p) => p.id === enhancement.promptId));
  const modelOptions = $derived(
    models.length === 0
      ? [{ value: enhancement.model, label: enhancement.model }]
      : [...new Set([...models, ...(openai ? [enhancement.model] : [])])].map((m) => ({
          value: m,
          label: m,
        }))
  );
  const status = $derived.by(() => {
    if (isChecking) return 'Checking…';
    if (available) return '● Connected';
    if (error) return error;
    return openai ? 'Not connected. Is your server running?' : 'Not connected. Is Ollama running?';
  });

  async function checkConnection(): Promise<void> {
    const kind = openai ? 'openai_compat' : 'ollama';
    isChecking = true;
    error = null;
    models = [];
    try {
      available = await invoke<boolean>(`check_${kind}_available`);
      if (available) {
        models = await invoke<string[]>(`list_${kind}_models`).catch(() => []);
      }
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
      available = false;
    } finally {
      isChecking = false;
    }
  }

  async function loadPrompts(): Promise<void> {
    try {
      prompts = await invoke<PromptTemplate[]>('get_all_prompts');
    } catch (e) {
      console.error('Failed to load prompts:', e);
      prompts = [];
    }
  }

  async function saveSettings(): Promise<void> {
    if (!(await configStore.save())) toast.error('Failed to save settings');
  }

  async function setEnabled(on: boolean): Promise<void> {
    configStore.updateEnhancement('enabled', on);
    await saveSettings();
    invoke('refresh_tray_menu').catch(() => {});
  }

  async function setBackend(value: string): Promise<void> {
    configStore.updateEnhancement('backend', value);
    await saveSettings();
    await checkConnection();
  }

  async function setModel(value: string): Promise<void> {
    configStore.updateEnhancement('model', value);
    await saveSettings();
  }

  async function setPrompt(value: string): Promise<void> {
    configStore.updateEnhancement('promptId', value);
    await saveSettings();
    invoke('refresh_tray_menu').catch(() => {});
  }

  async function saveUrl(): Promise<void> {
    await saveSettings();
    await checkConnection();
  }

  // Only an edit persists the key, so leaving an untouched field never wipes it.
  let apiKeyDirty = $state(false);

  function handleApiKeyInput(event: Event): void {
    apiKeyDirty = true;
    configStore.updateEnhancement('apiKey', (event.target as HTMLInputElement).value || null);
  }

  async function handleApiKeyBlur(): Promise<void> {
    if (!apiKeyDirty) return;
    apiKeyDirty = false;
    // The dedicated command: the generic save never sends the key.
    if (!(await configStore.setEnhancementApiKey(configStore.config.enhancement.apiKey))) {
      toast.error('Failed to save API key', { description: configStore.error ?? undefined });
    }
  }

  /** Closing unmounts the focused field, and no engine promises a blur for that. */
  async function closeServer(open: boolean): Promise<void> {
    if (open) return;
    await handleApiKeyBlur();
    await saveSettings();
  }

  function startNewPrompt(): void {
    isEditing = true;
    editingPrompt = null;
    reset({
      data: { name: '', template: 'Enhance the following text:\n\n{text}' },
      keepMessage: false,
    });
  }

  function startEditPrompt(prompt: PromptTemplate): void {
    isEditing = true;
    editingPrompt = prompt;
    reset({ data: { name: prompt.name, template: prompt.template }, keepMessage: false });
  }

  function cancelEdit(): void {
    isEditing = false;
    editingPrompt = null;
    reset({ keepMessage: false });
  }

  function generateId(name: string): string {
    return name
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-|-$/g, '');
  }

  async function deletePrompt(promptId: string): Promise<void> {
    try {
      await invoke('delete_custom_prompt_cmd', { promptId });
      await loadPrompts();
      if (configStore.enhancement.promptId === promptId) {
        configStore.updateEnhancement('promptId', 'fix-grammar');
        await saveSettings();
      }
      invoke('refresh_tray_menu').catch(() => {});
    } catch (e) {
      console.error('Failed to delete prompt:', e);
    }
  }

  // On mount and whenever AI is turned on, here or from the tray or a shortcut.
  const enabled = $derived(enhancement.enabled);
  $effect(() => {
    if (enabled) untrack(() => void checkConnection());
  });

  onMount(() => void loadPrompts());
</script>

<SettingsGroup title="AI rewrite">
  <SettingsRow
    label="Rewrite with local AI"
    description="Polish grammar or format text after transcription"
    controlId="ai-enabled"
  >
    <Switch id="ai-enabled" checked={enhancement.enabled} onCheckedChange={setEnabled} />
  </SettingsRow>
  {#if enhancement.enabled}
    <SettingsRow label="Provider & model" description={status}>
      <CompactSelect
        label="Provider"
        value={enhancement.backend}
        options={BACKENDS}
        onchange={setBackend}
      />
      <CompactSelect
        label="Model"
        value={enhancement.model}
        options={modelOptions}
        onchange={setModel}
        disabled={isChecking || models.length === 0}
        class="w-32"
      />
      <Button variant="outline" size="sm" onclick={() => (showServer = true)}>Server…</Button>
    </SettingsRow>
    <SettingsRow label="Prompt style">
      <CompactSelect
        label="Prompt style"
        value={enhancement.promptId}
        options={prompts.map((p) => ({
          value: p.id,
          label: `${p.name}${p.isBuiltin ? '' : ' (Custom)'}`,
        }))}
        onchange={setPrompt}
        class="w-44"
      />
      <Button variant="outline" size="sm" onclick={() => (showPrompts = true)}>Edit prompts…</Button>
    </SettingsRow>
  {/if}
</SettingsGroup>

<Dialog.Root bind:open={showServer} onOpenChange={closeServer}>
  <Dialog.Content class="max-h-[85vh] max-w-md overflow-y-auto">
    <Dialog.Header>
      <Dialog.Title>{openai ? 'OpenAI-compatible server' : 'Ollama server'}</Dialog.Title>
      <Dialog.Description>
        {openai
          ? 'Text goes wherever this URL points, local or remote.'
          : 'Ollama runs on this computer.'}
      </Dialog.Description>
    </Dialog.Header>

    <label class="flex flex-col gap-1 text-xs font-medium">
      Server URL
      {#if openai}
        <Input
          type="url"
          class="h-7 font-mono text-xs"
          value={enhancement.openaiCompatUrl}
          oninput={(e) =>
            configStore.updateEnhancement('openaiCompatUrl', e.currentTarget.value)}
          onblur={saveUrl}
          placeholder="http://localhost:1234"
        />
      {:else}
        <Input
          type="url"
          class="h-7 font-mono text-xs"
          value={enhancement.ollamaUrl}
          oninput={(e) => configStore.updateEnhancement('ollamaUrl', e.currentTarget.value)}
          onblur={saveUrl}
          placeholder="http://localhost:11434"
        />
      {/if}
    </label>
    <div class="flex items-center gap-2">
      <Button variant="outline" size="sm" onclick={checkConnection} disabled={isChecking}>
        {isChecking ? 'Testing…' : 'Test connection'}
      </Button>
      <span class="text-muted-foreground text-xs" role="status">{status}</span>
    </div>

    {#if openai}
      <div class="flex flex-col gap-1">
        <label class="text-xs font-medium" for="ai-api-key">API key (optional)</label>
        <div class="flex gap-2">
          <Input
            id="ai-api-key"
            type={showApiKey ? 'text' : 'password'}
            class="h-7 flex-1 font-mono text-xs"
            value={enhancement.apiKey ?? ''}
            oninput={handleApiKeyInput}
            onblur={handleApiKeyBlur}
            placeholder="(none)"
            autocomplete="off"
          />
          <Button
            variant="outline"
            size="icon-sm"
            onclick={() => (showApiKey = !showApiKey)}
            aria-label={showApiKey ? 'Hide API key' : 'Show API key'}
          >
            {#if showApiKey}<EyeOff />{:else}<Eye />{/if}
          </Button>
        </div>
      </div>
      <label class="flex flex-col gap-1 text-xs font-medium">
        Model
        <Input
          class="h-7 font-mono text-xs"
          value={enhancement.model}
          oninput={(e) => configStore.updateEnhancement('model', e.currentTarget.value)}
          onblur={saveSettings}
          placeholder="e.g. mistral, llama3, phi3"
        />
      </label>
      {#if models.length > 0}
        <div class="flex flex-wrap gap-1.5" aria-label="Models on the server">
          {#each models as model (model)}
            <Button
              variant={enhancement.model === model ? 'secondary' : 'outline'}
              size="xs"
              onclick={() => setModel(model)}>{model}</Button
            >
          {/each}
        </div>
      {/if}
    {:else if !available}
      <p class="text-muted-foreground text-xs">
        Download models with
        <code class="bg-muted rounded px-1 py-0.5 font-mono">ollama pull &lt;model&gt;</code>
        in a terminal.
      </p>
    {/if}
  </Dialog.Content>
</Dialog.Root>

<Dialog.Root
  bind:open={showPrompts}
  onOpenChange={(open) => {
    if (!open) cancelEdit();
  }}
>
  <Dialog.Content class="max-h-[85vh] max-w-lg overflow-y-auto">
    <Dialog.Header>
      <Dialog.Title
        >{isEditing ? (editingPrompt ? 'Edit prompt' : 'New prompt') : 'Prompts'}</Dialog.Title
      >
      <Dialog.Description>
        <code class="bg-muted rounded px-1 py-0.5 font-mono text-xs">{'{text}'}</code> stands for the
        transcription.
      </Dialog.Description>
    </Dialog.Header>

    {#if isEditing}
      <form method="POST" use:enhance class="flex flex-col gap-3">
        <Form.Field form={promptForm} name="name">
          {#snippet children({ constraints })}
            <Form.Control>
              {#snippet children({ props })}
                <Form.Label>Name</Form.Label>
                <Input
                  {...props}
                  {...constraints}
                  type="text"
                  class="h-7 text-xs"
                  bind:value={$formData.name}
                  placeholder="My prompt"
                />
              {/snippet}
            </Form.Control>
            <Form.FieldErrors />
          {/snippet}
        </Form.Field>
        <Form.Field form={promptForm} name="template">
          {#snippet children({ constraints })}
            <Form.Control>
              {#snippet children({ props })}
                <Form.Label>Template</Form.Label>
                <Textarea
                  {...props}
                  {...constraints}
                  bind:value={$formData.template}
                  rows={5}
                  class="resize-y font-mono text-xs"
                />
              {/snippet}
            </Form.Control>
            <Form.FieldErrors />
          {/snippet}
        </Form.Field>
        <Dialog.Footer>
          <Button type="button" variant="outline" size="sm" onclick={cancelEdit}>Cancel</Button>
          <Button type="submit" size="sm">{editingPrompt ? 'Update' : 'Create'} prompt</Button>
        </Dialog.Footer>
      </form>
    {:else}
      <ul class="m-0 flex max-h-48 list-none flex-col overflow-y-auto p-0">
        {#each prompts as prompt (prompt.id)}
          <li class="border-border/60 flex min-h-8 items-center gap-1 border-b last:border-b-0">
            <span class="flex-1 text-xs font-medium">
              {prompt.name}
              {#if prompt.id === enhancement.promptId}
                <span class="text-muted-foreground font-normal">· in use</span>
              {/if}
            </span>
            {#if !prompt.isBuiltin}
              <Button variant="ghost" size="sm" onclick={() => startEditPrompt(prompt)}>Edit</Button>
              <Button variant="ghost" size="sm" onclick={() => deletePrompt(prompt.id)}>
                Delete
              </Button>
            {/if}
          </li>
        {/each}
      </ul>
      {#if selectedPrompt}
        <pre
          class="bg-muted text-muted-foreground max-h-28 overflow-y-auto rounded px-3 py-2 font-mono text-xs break-words whitespace-pre-wrap">{selectedPrompt.template}</pre>
      {/if}
      <div>
        <Button variant="outline" size="sm" onclick={startNewPrompt}>+ New prompt</Button>
      </div>
    {/if}

    <details class="text-xs">
      <summary class="cursor-pointer font-medium">Writing a good prompt</summary>
      <div class="text-muted-foreground mt-2 flex flex-col gap-2">
        <p class="m-0">
          The transcription replaces {'{text}'}, and what the model answers is what gets pasted.
        </p>
        <ul class="m-0 list-disc pl-4">
          <li>Name one task: "fix grammar", not "make this better".</li>
          <li>Say what must not change: meaning, length, tone.</li>
          <li>End by asking for the text alone, so no preamble is pasted.</li>
        </ul>
        {#each ['Fix grammar and punctuation. Keep the meaning and length. Only output the corrected text:\n\n{text}', 'Rewrite as a short, friendly email. Do not add facts. Only output the email:\n\n{text}', 'List the action items as bullet points. Only output the list:\n\n{text}'] as example (example)}
          <pre
            class="bg-muted m-0 rounded px-3 py-2 font-mono break-words whitespace-pre-wrap">{example}</pre>
        {/each}
      </div>
    </details>
  </Dialog.Content>
</Dialog.Root>
