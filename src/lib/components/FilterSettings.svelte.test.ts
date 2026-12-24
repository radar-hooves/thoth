// The tidying switches show what the config holds and save only the leaf a
// person changes.
import { describe, expect, it, vi, beforeEach } from 'vitest';
import { render, screen, fireEvent, waitFor } from '@testing-library/svelte';

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke }));
vi.mock('@tauri-apps/api/event', () => ({ emit: vi.fn(async () => {}) }));

import FilterSettings from './FilterSettings.svelte';
import { configStore } from '../stores/config.svelte';

async function mount(dictationCleanup: boolean) {
  invoke.mockImplementation(async (cmd: string) =>
    cmd === 'get_config'
      ? {
          transcription: {
            dictationCleanup,
            appendTrailingSpace: false,
            autoSubmit: 'off',
          },
        }
      : undefined
  );
  await configStore.load();
  render(FilterSettings);
}

const cleanup = () => screen.getByRole('switch', { name: 'Smart dictation cleanup' });
const patches = () => invoke.mock.calls.filter(([cmd]) => cmd === 'patch_config');

describe('FilterSettings', () => {
  beforeEach(() => vi.clearAllMocks());

  it('writes nothing on mount', async () => {
    await mount(true);
    expect(cleanup().getAttribute('aria-checked')).toBe('true');
    expect(patches()).toEqual([]);
  });

  it('renders a filter off when the config has it off', async () => {
    await mount(false);
    expect(cleanup().getAttribute('aria-checked')).toBe('false');
  });

  it('saves only the leaf that changed', async () => {
    await mount(true);
    await fireEvent.click(cleanup());
    await waitFor(() =>
      expect(patches()).toEqual([
        ['patch_config', { patch: { transcription: { dictationCleanup: false } } }],
      ])
    );
  });
});
