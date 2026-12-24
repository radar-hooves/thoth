<script lang="ts">
  import { dictionaryStore, type DictionaryEntry } from '../stores/dictionary.svelte';
  import { open, save } from '@tauri-apps/plugin-dialog';
  import { readTextFile, writeTextFile } from '@tauri-apps/plugin-fs';
  import { toast } from 'svelte-sonner';
  import { superForm, defaults } from 'sveltekit-superforms';
  import { zod4 } from 'sveltekit-superforms/adapters';
  import { dictionarySchema } from '#lib/schemas/dictionary.js';
  import { Button } from '@poodle64/ui/button';
  import { Input } from '@poodle64/ui/input';
  import { Checkbox } from '@poodle64/ui/checkbox';
  import { Label } from '@poodle64/ui/label';
  import { Switch } from '@poodle64/ui/switch';
  import { SettingsGroup } from '@poodle64/ui/settings-window';
  import { SettingsRow } from '@poodle64/ui/settings-row';
  import { configStore } from '../stores/config.svelte';
  import * as Table from '@poodle64/ui/table';
  import * as Form from '@poodle64/ui/form';
  import { Alert, AlertDescription } from '@poodle64/ui/alert';
  import * as AlertDialog from '@poodle64/ui/alert-dialog';
  import Pencil from '@lucide/svelte/icons/pencil';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import ChevronUp from '@lucide/svelte/icons/chevron-up';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import ChevronsUpDown from '@lucide/svelte/icons/chevrons-up-down';

  // The entry being edited, as it read when editing began (null = add mode)
  let editing = $state.raw<DictionaryEntry | null>(null);

  // Entry captured at delete-click time, held until the AlertDialog confirms
  let pendingDelete = $state.raw<DictionaryEntry | null>(null);

  function sameEntry(a: DictionaryEntry | null, b: DictionaryEntry): boolean {
    return a?.from === b.from && a.to === b.to && a.caseSensitive === b.caseSensitive;
  }

  // Column sorting (display-only)
  type SortKey = 'from' | 'to' | 'caseSensitive';
  const COLUMNS: { key: SortKey; label: string }[] = [
    { key: 'from', label: 'Heard' },
    { key: 'to', label: 'Written as' },
    { key: 'caseSensitive', label: 'Case' },
  ];
  let sortKey = $state<SortKey | null>(null);
  let sortDir = $state<'asc' | 'desc'>('asc');

  function toggleSort(key: SortKey): void {
    if (sortKey === key) {
      sortDir = sortDir === 'asc' ? 'desc' : 'asc';
    } else {
      sortKey = key;
      sortDir = 'asc';
    }
  }

  let sortedEntries = $derived.by(() => {
    const rows = [...dictionaryStore.entries];
    const key = sortKey;
    if (key === null) return rows;
    const dir = sortDir === 'asc' ? 1 : -1;
    return rows.sort((a, b) => {
      if (key === 'caseSensitive') {
        return (Number(a.caseSensitive) - Number(b.caseSensitive)) * dir;
      }
      return a[key].localeCompare(b[key]) * dir;
    });
  });

  // Load entries on mount
  $effect(() => {
    dictionaryStore.load();
  });

  const form = superForm(defaults(zod4(dictionarySchema)), {
    SPA: true,
    validators: zod4(dictionarySchema),
    async onUpdate({ form: f }) {
      if (!f.valid) return;
      const entry: DictionaryEntry = {
        from: (f.data.from as string).trim(),
        to: (f.data.to as string).trim(),
        caseSensitive: f.data.caseSensitive as boolean,
      };
      try {
        if (editing) {
          await dictionaryStore.update(editing, entry);
          toast.success('Entry updated successfully');
        } else {
          await dictionaryStore.add(entry);
          toast.success('Entry added successfully');
        }
        resetForm();
      } catch (e) {
        toast.error(e instanceof Error ? e.message : String(e));
      }
    },
  });

  const { form: formData, enhance, reset } = form;

  function resetForm(): void {
    editing = null;
    reset({ data: { from: '', to: '', caseSensitive: false } });
  }

  function startEdit(entry: DictionaryEntry): void {
    editing = { ...entry };
    reset({ data: { ...editing } });
  }

  function requestDelete(entry: DictionaryEntry): void {
    pendingDelete = { ...entry };
  }

  async function confirmDelete(): Promise<void> {
    if (!pendingDelete) return;
    const entry = pendingDelete;
    pendingDelete = null;
    try {
      await dictionaryStore.remove(entry);
      if (sameEntry(editing, entry)) {
        resetForm();
      }
      toast.success(`Removed "${entry.from}"`);
    } catch (e) {
      toast.error(e instanceof Error ? e.message : String(e));
    }
  }

  function cancelDelete(): void {
    pendingDelete = null;
  }

  async function importFromFile(): Promise<void> {
    try {
      const selected = await open({
        multiple: false,
        filters: [{ name: 'JSON', extensions: ['json'] }],
      });
      if (selected) {
        const content = await readTextFile(selected);
        const count = await dictionaryStore.importEntries(content, true);
        toast.success(`Imported ${count} entries`);
      }
    } catch (e) {
      toast.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function exportToFile(): Promise<void> {
    try {
      const content = await dictionaryStore.exportEntries();
      const path = await save({
        filters: [{ name: 'JSON', extensions: ['json'] }],
        defaultPath: 'thoth-dictionary.json',
      });
      if (path) {
        await writeTextFile(path, content);
        toast.success('Dictionary exported successfully');
      }
    } catch (e) {
      toast.error(e instanceof Error ? e.message : String(e));
    }
  }
</script>

{#snippet sortIcon(key: SortKey)}
  {#if sortKey !== key}
    <ChevronsUpDown class="size-3.5 opacity-50" />
  {:else if sortDir === 'asc'}
    <ChevronUp class="size-3.5" />
  {:else}
    <ChevronDown class="size-3.5" />
  {/if}
{/snippet}

<SettingsGroup
  title="Dictionary · {dictionaryStore.entries.length} {dictionaryStore.entries.length === 1
    ? 'entry'
    : 'entries'}"
>
  <SettingsRow label="Use while listening (Whisper)">
    <Switch
      aria-label="Use these words while listening"
      checked={configStore.transcription.vocabularyBias}
      onCheckedChange={async (on) => {
        configStore.updateTranscription('vocabularyBias', on);
        await configStore.save();
      }}
    />
    <Button variant="outline" size="sm" onclick={importFromFile}>Import…</Button>
    <Button variant="outline" size="sm" onclick={exportToFile}>Export…</Button>
  </SettingsRow>

  {#if dictionaryStore.error}
    <Alert variant="destructive" class="m-2 w-auto">
      <AlertDescription>{dictionaryStore.error}</AlertDescription>
    </Alert>
  {/if}

  <form use:enhance class="border-border/60 flex items-start gap-2 border-b px-3.5 py-1.5">
    <Form.Field {form} name="from" class="min-w-0 flex-1 space-y-0">
      {#snippet children({ constraints })}
        <Form.Control>
          {#snippet children({ props })}
            <Input
              {...props}
              {...constraints}
              type="text"
              bind:value={$formData.from}
              aria-label="Heard as"
              placeholder="Heard as…"
            />
          {/snippet}
        </Form.Control>
        <Form.FieldErrors class="text-xs" />
      {/snippet}
    </Form.Field>
    <span class="text-muted-foreground flex h-7 items-center" aria-hidden="true">→</span>
    <Form.Field {form} name="to" class="min-w-0 flex-1 space-y-0">
      {#snippet children({ constraints })}
        <Form.Control>
          {#snippet children({ props })}
            <Input
              {...props}
              {...constraints}
              type="text"
              bind:value={$formData.to}
              aria-label="Written as"
              placeholder="Written as…"
            />
          {/snippet}
        </Form.Control>
        <Form.FieldErrors class="text-xs" />
      {/snippet}
    </Form.Field>
    <Form.ElementField {form} name="caseSensitive">
      {#snippet children({ value, constraints })}
        <div class="flex h-7 items-center gap-1.5">
          <Checkbox
            id="case-sensitive"
            {...constraints}
            checked={value as boolean}
            onCheckedChange={(checked) => ($formData.caseSensitive = checked === true)}
          />
          <Label for="case-sensitive" class="cursor-pointer text-xs font-normal">Case</Label>
        </div>
      {/snippet}
    </Form.ElementField>
    {#if editing}
      <Button type="button" variant="ghost" size="sm" onclick={resetForm}>Cancel</Button>
    {/if}
    <Button type="submit" size="sm">{editing ? 'Update' : '+ Add'}</Button>
  </form>

  {#if dictionaryStore.loading || dictionaryStore.entries.length === 0}
    <p class="text-muted-foreground px-3.5 py-3 text-xs">
      {dictionaryStore.loading
        ? 'Loading dictionary…'
        : 'No entries yet. Add one to replace text in your transcriptions.'}
    </p>
  {:else}
    <!-- Scrolls inside itself, so the tab holds still whatever the dictionary's size. -->
    <div
      class="max-h-[max(5rem,calc(100dvh_-_30.75rem))] overflow-hidden rounded-b-lg [&>[data-slot=table-container]]:max-h-[inherit] [&>[data-slot=table-container]]:overflow-y-auto"
    >
      <Table.Root class="text-xs">
        <Table.Header class="bg-card sticky top-0 z-10">
          <Table.Row>
            {#each COLUMNS as column (column.key)}
              <Table.Head class="h-7 px-3.5">
                <button
                  type="button"
                  class="hover:text-foreground flex items-center gap-1"
                  onclick={() => toggleSort(column.key)}
                >
                  {column.label}
                  {@render sortIcon(column.key)}
                </button>
              </Table.Head>
            {/each}
            <Table.Head class="h-7 w-[1%]"><span class="sr-only">Actions</span></Table.Head>
          </Table.Row>
        </Table.Header>
        <Table.Body>
          {#each sortedEntries as entry, position (position)}
            <Table.Row data-state={sameEntry(editing, entry) ? 'selected' : undefined}>
              <Table.Cell class="px-3.5 py-0.5 font-mono">{entry.from}</Table.Cell>
              <Table.Cell class="px-3.5 py-0.5">{entry.to}</Table.Cell>
              <Table.Cell class="text-muted-foreground px-3.5 py-0.5">
                {entry.caseSensitive ? 'Exact case' : '—'}
              </Table.Cell>
              <Table.Cell class="py-0.5 text-right">
                <div class="flex justify-end">
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    onclick={() => startEdit(entry)}
                    title="Edit entry"
                    aria-label="Edit {entry.from}"
                  >
                    <Pencil class="size-3.5" />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    onclick={() => requestDelete(entry)}
                    title="Delete entry"
                    aria-label="Delete {entry.from}"
                  >
                    <Trash2 class="size-3.5" />
                  </Button>
                </div>
              </Table.Cell>
            </Table.Row>
          {/each}
        </Table.Body>
      </Table.Root>
    </div>
  {/if}
</SettingsGroup>

<AlertDialog.Root
  open={pendingDelete !== null}
  onOpenChange={(open) => {
    if (!open) cancelDelete();
  }}
>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title>Delete Dictionary Entry</AlertDialog.Title>
      <AlertDialog.Description>
        Are you sure you want to delete this entry? This action cannot be undone.
      </AlertDialog.Description>
    </AlertDialog.Header>
    {#if pendingDelete}
      <p class="rounded-md bg-muted px-3 py-2 text-sm italic text-muted-foreground">
        "{pendingDelete.from}" &rarr; "{pendingDelete.to}"
      </p>
    {/if}
    <AlertDialog.Footer>
      <AlertDialog.Cancel onclick={cancelDelete}>Cancel</AlertDialog.Cancel>
      <AlertDialog.Action onclick={confirmDelete} variant="destructive">Delete</AlertDialog.Action>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
