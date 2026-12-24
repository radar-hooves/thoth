// The Microphone group tells one story per state: the warning, the select's
// shown value and the refresh control agree, and no raw device id or
// "Select device…" shows while a device is in effect. The microphone opens
// only from Test and closes with the tab or the window.
import { describe, expect, it, vi, beforeEach } from 'vitest';
import { render, screen, waitFor, fireEvent } from '@testing-library/svelte';

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock('svelte-sonner', () => ({ toast: { error: vi.fn(), success: vi.fn() } }));

import AudioDeviceSelector from './AudioDeviceSelector.svelte';
import { configStore } from '../stores/config.svelte';
import { settingsStore } from '../stores/settings.svelte';
import { toast } from 'svelte-sonner';

const PLANTRONICS = 'coreaudio:AppleUSBAudioEngine:Plantronics:Plantronics Blackwire 3220 Series:D0D3AA88166AA942A9AD34FF6FEA0410:1';
const DJI = { id: 'coreaudio:DJI', name: 'DJI MIC MINI', is_default: true };
const BLACKWIRE = { id: PLANTRONICS, name: 'Plantronics Blackwire 3220 Series', is_default: false };

/** The backend's resolution, computed here the way Rust's resolve_input does for these fixtures. */
function resolutionFor(saved: string | null, devices: Array<typeof DJI>, bluetoothDefault = false) {
  const systemDefault = devices.find((d) => d.is_default) ?? null;
  const found = devices.find((d) => d.id === saved);
  if (found) return { saved_missing: false, active: found, system_default: systemDefault, reason: 'saved' };
  if (bluetoothDefault) {
    const other = devices.find((d) => !d.is_default) ?? null;
    return {
      saved_missing: saved !== null,
      active: other ?? systemDefault,
      system_default: systemDefault,
      reason: other ? 'bluetooth_avoided' : 'bluetooth_only',
    };
  }
  return { saved_missing: saved !== null, active: systemDefault, system_default: systemDefault, reason: 'system_default' };
}

function mount(saved: string | null, devices: Array<typeof DJI>, bluetoothDefault = false) {
  invoke.mockImplementation(async (cmd: string) => {
    if (cmd === 'list_audio_devices') return devices;
    if (cmd === 'resolve_input_device') return resolutionFor(saved, devices, bluetoothDefault);
    return undefined;
  });
  configStore.updateAudio('deviceId', saved);
  return render(AudioDeviceSelector);
}

describe('AudioDeviceSelector states', () => {
  beforeEach(() => vi.clearAllMocks());

  const trigger = () => document.getElementById('audio-device-select')!;
  const shown = () => waitFor(() => expect(trigger().textContent).toContain('DJI MIC MINI'));
  const opened = () => invoke.mock.calls.filter(([c]) => c === 'start_audio_preview').length;

  it('saved device absent: names it, says what is used, shows it in the dropdown', async () => {
    mount(PLANTRONICS, [DJI]);
    await screen.findByText(/isn't connected, so Thoth is using DJI MIC MINI \(system default\)/);
    expect(trigger().textContent).toContain('Plantronics Blackwire 3220 Series (not connected)');
    expect(trigger().textContent).not.toContain('coreaudio:');
    expect(screen.getAllByTitle('Refresh device list')).toHaveLength(1);
  });

  it('saved device connected: dropdown shows its name, with no warning', async () => {
    mount(PLANTRONICS, [DJI, BLACKWIRE]);
    await waitFor(() =>
      expect(trigger().textContent).toContain('Plantronics Blackwire 3220 Series')
    );
    expect(screen.queryByText(/Active Device|connected/)).toBeNull();
  });

  it('system default: the dropdown never reads "Select device…"', async () => {
    mount(null, [DJI]);
    await waitFor(() => expect(trigger().textContent).toContain('System default (DJI MIC MINI)'));
    expect(trigger().textContent).not.toContain('Select device');
  });

  it('device returns: the group follows the store back to the saved device', async () => {
    mount(PLANTRONICS, [DJI]);
    await screen.findByText(/isn't connected/);
    invoke.mockImplementation(async (cmd: string) => (cmd === 'list_audio_devices' ? [DJI, BLACKWIRE] : resolutionFor(PLANTRONICS, [DJI, BLACKWIRE])));
    await settingsStore.loadAudioDevices();
    await waitFor(() => expect(screen.queryByText(/isn't connected/)).toBeNull());
  });

  it('Bluetooth default: the warning names the device recorded from', async () => {
    const PODS = { id: 'coreaudio:pods', name: 'AirPods Pro', is_default: true };
    const MAC = { id: 'coreaudio:mac', name: 'MacBook Microphone', is_default: false };
    mount(null, [PODS, MAC], true);
    await screen.findByText(/AirPods Pro is Bluetooth, so Thoth records from MacBook Microphone/);
  });

  it('no input at all: says so', async () => {
    mount(PLANTRONICS, []);
    await screen.findByText(/no other input device is available/);
  });

  it('opens the microphone only from Test, and closes it when the window hides', async () => {
    mount(null, [DJI]);
    await shown();
    expect(opened()).toBe(0);
    await fireEvent.click(screen.getByRole('button', { name: 'Test' }));
    await waitFor(() => expect(opened()).toBe(1));
    vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden');
    await fireEvent(document, new Event('visibilitychange'));
    expect(invoke).toHaveBeenCalledWith('stop_audio_preview');
    expect(screen.getByRole('button', { name: 'Test' })).toBeTruthy();
  });

  it('closes the microphone when the tab unmounts', async () => {
    const { unmount } = mount(null, [DJI]);
    await shown();
    await fireEvent.click(screen.getByRole('button', { name: 'Test' }));
    await waitFor(() => expect(opened()).toBe(1));
    unmount();
    expect(invoke).toHaveBeenCalledWith('stop_audio_preview');
  });

  it('refresh re-enumerates and confirms', async () => {
    mount(PLANTRONICS, [DJI]);
    await screen.findByText(/isn't connected/);
    await fireEvent.click(screen.getByTitle('Refresh device list'));
    await waitFor(() => expect(toast.success).toHaveBeenCalledWith('Devices refreshed: 1 input device found'));
    expect(invoke.mock.calls.filter(([c]) => c === 'list_audio_devices').length).toBeGreaterThan(1);
  });
});
