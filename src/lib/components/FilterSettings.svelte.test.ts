// The reset button must reset to the defaults the backend owns
// (TranscriptionConfig::default(), via get_default_config), not a copy this
// component carries, so a default changed in Rust cannot drift from the reset.
import { describe, expect, it, vi, beforeEach } from 'vitest';
import { render, screen, fireEvent } from '@testing-library/svelte';

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));

vi.mock('@tauri-apps/api/core', () => ({ invoke }));

import FilterSettings from './FilterSettings.svelte';

/** Filter options matching the Rust FilterOptions struct */
interface FilterOptions {
  normalise_whitespace: boolean;
  cleanup_punctuation: boolean;
  sentence_case: boolean;
  voice_formatting_commands: boolean;
  dictation_cleanup: boolean;
}

/** The filter defaults the mocked backend serves: Rust's own. */
const FILTER_DEFAULTS: FilterOptions = {
  normalise_whitespace: true,
  cleanup_punctuation: true,
  sentence_case: false,
  voice_formatting_commands: true,
  dictation_cleanup: true,
};

/** The raw config `get_default_config` returns, as the webview receives it, camelCase. */
function rawDefaultConfig() {
  return {
    version: 1,
    audio: { deviceId: null, sampleRate: 16000, playSounds: true, soundVolume: 1 },
    transcription: {
      autoCopy: false,
      autoPaste: true,
      addLeadingSpace: false,
      appendTrailingSpace: false,
      autoSubmit: 'off',
      normaliseWhitespace: true,
      cleanupPunctuation: true,
      sentenceCase: false,
      voiceFormattingCommands: true,
      dictationCleanup: true,
      liveWords: false,
      vocabularyBias: true,
      typingTool: 'auto',
      modelIdleUnloadSecs: null,
    },
    shortcuts: {
      toggleRecording: 'F13',
      toggleRecordingAlt: null,
      copyLast: null,
      toggleEnhancement: null,
      recordingMode: 'toggle',
      handsFreeSilenceSecs: 0,
    },
    enhancement: {
      enabled: false,
      model: 'llama3.2',
      promptId: 'fix-grammar',
      ollamaUrl: 'http://localhost:11434',
      backend: 'ollama',
      openaiCompatUrl: 'http://localhost:1234',
      apiKey: null,
    },
    general: {
      launchAtLogin: false,
      showInMenuBar: true,
      showInDock: true,
      checkForUpdates: true,
      showRecordingIndicator: true,
      indicatorStyle: 'cursor-dot',
      windowDecorations: true,
    },
    recorder: { position: 'top-right', offsetX: -20, offsetY: 20, autoHideDelay: 3000 },
    integrations: { apiEnabled: false, apiPort: 8765, mcpEnabled: false },
    telemetry: { endpoint: '', headersHelper: '' },
  };
}

describe('FilterSettings reset to defaults', () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_default_config') return Promise.resolve(rawDefaultConfig());
      if (cmd === 'filter_transcription') return Promise.resolve('preview text');
      return Promise.reject(new Error(`unexpected command: ${cmd}`));
    });
  });

  it('shows no reset button when the options already match the backend defaults', async () => {
    render(FilterSettings, {
      props: { initialOptions: { ...FILTER_DEFAULTS }, onchange: vi.fn() },
    });

    // Wait for the defaults fetch and the preview effect to have flushed, then
    // assert the button never appeared.
    await screen.findByText('preview text');
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(
      screen.queryByRole('button', { name: 'Reset to defaults' })
    ).not.toBeInTheDocument();
  });

  it('reports Dictation cleanup as false after the switch is clicked', async () => {
    const onchange = vi.fn();
    render(FilterSettings, {
      props: { initialOptions: { ...FILTER_DEFAULTS }, onchange },
    });

    await screen.findByText('preview text');
    const row = screen.getByText('Dictation cleanup').closest('div')!.parentElement!;
    const toggle = row.querySelector('[role="switch"]') as HTMLElement;
    expect(toggle.getAttribute('aria-checked')).toBe('true');

    await fireEvent.click(toggle);

    expect(onchange).toHaveBeenCalledWith({ ...FILTER_DEFAULTS, dictation_cleanup: false });
  });

  it('renders Dictation cleanup off when the config has it off', async () => {
    render(FilterSettings, {
      props: {
        initialOptions: { ...FILTER_DEFAULTS, dictation_cleanup: false },
        onchange: vi.fn(),
      },
    });

    await screen.findByText('preview text');
    const row = screen.getByText('Dictation cleanup').closest('div')!.parentElement!;
    const toggle = row.querySelector('[role="switch"]') as HTMLElement;
    expect(toggle.getAttribute('aria-checked')).toBe('false');
  });
});
