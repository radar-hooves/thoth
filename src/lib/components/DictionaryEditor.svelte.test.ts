// An edit or delete lands on the entry the person saw, even when a background
// sync has replaced the backend's list under the open editor.
import { describe, expect, it, vi, beforeEach } from 'vitest';
import { render, screen, waitFor, fireEvent, within } from '@testing-library/svelte';

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn(), save: vi.fn() }));
vi.mock('@tauri-apps/plugin-fs', () => ({ readTextFile: vi.fn(), writeTextFile: vi.fn() }));
vi.mock('svelte-sonner', () => ({ toast: { error: vi.fn(), success: vi.fn() } }));
// superforms hands each submission to SvelteKit's router, which no test starts.
vi.mock('$app/forms', async (original) => ({ ...(await original<object>()), applyAction: vi.fn() }));

import DictionaryEditor from './DictionaryEditor.svelte';
import type { DictionaryEntry } from '../stores/dictionary.svelte';
import { toast } from 'svelte-sonner';

const row = (from: string, to: string): DictionaryEntry => ({ from, to, caseSensitive: false });
const A = row('alpha', 'Alpha');
const B = row('bravo', 'Bravo');
const C = row('charlie', 'Charlie');

let held: DictionaryEntry[] = [];

/** The backend, addressed by position (`index`) or by the entry itself (`seen`). */
function position(args: { index?: number; seen?: DictionaryEntry }): number {
  if (args.index !== undefined) return args.index;
  const at = held.findIndex(
    (e) =>
      e.from === args.seen!.from &&
      e.to === args.seen!.to &&
      e.caseSensitive === args.seen!.caseSensitive
  );
  if (at < 0) throw 'That entry has changed or gone since you opened the list.';
  return at;
}

async function mount() {
  held = [A, B, C];
  invoke.mockImplementation(async (cmd: string, args: any) => {
    if (cmd === 'get_dictionary_entries') return held.map((e) => ({ ...e }));
    if (cmd === 'update_dictionary_entry') held[position(args)] = { ...args.entry };
    if (cmd === 'remove_dictionary_entry') held.splice(position(args), 1);
    return undefined;
  });
  render(DictionaryEditor);
  await screen.findByText('charlie');
}

const rowOf = (from: string) => screen.getByText(from).closest('tr')!;

async function remove(from: string) {
  await fireEvent.click(within(rowOf(from)).getByTitle('Delete entry'));
  await fireEvent.click(await screen.findByRole('button', { name: 'Delete' }));
}

async function edit(from: string, to: string) {
  await fireEvent.click(within(rowOf(from)).getByTitle('Edit entry'));
  await fireEvent.input(screen.getByPlaceholderText('Replacement text...'), {
    target: { value: to },
  });
}

const submit = () => fireEvent.click(screen.getByRole('button', { name: 'Update Entry' }));

describe('DictionaryEditor against a list replaced underneath it', () => {
  beforeEach(() => vi.clearAllMocks());

  it('delete removes the entry that was clicked', async () => {
    await mount();
    held = [B, C];
    await remove('bravo');
    await waitFor(() => expect(invoke.mock.calls.some(([c]) => c === 'remove_dictionary_entry')).toBe(true));
    expect(held).toEqual([C]);
  });

  it('an edit of an entry that changed is refused and the list refreshed', async () => {
    await mount();
    await edit('bravo', 'Mine');
    const theirs = row('bravo', 'Theirs');
    held = [A, theirs, C];
    await submit();
    await waitFor(() => expect(toast.error).toHaveBeenCalled());
    expect(held).toEqual([A, theirs, C]);
    expect(screen.getByText('Theirs')).toBeTruthy();
  });

  it('an ordinary delete and an ordinary edit still work', async () => {
    await mount();
    await remove('alpha');
    await waitFor(() => expect(screen.queryByText('alpha')).toBeNull());
    await edit('charlie', 'Chuck');
    await submit();
    await screen.findByText('Chuck');
    expect(held).toEqual([B, row('charlie', 'Chuck')]);
    expect(toast.error).not.toHaveBeenCalled();
  });
});
