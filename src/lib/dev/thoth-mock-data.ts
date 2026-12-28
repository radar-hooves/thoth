/**
 * Thoth-specific Tauri command mock map for browser-only dev mode.
 *
 * Casing notes (verified against store source files):
 * - get_config, get_default_config and patch_config return camelCase (Config in config.svelte.ts)
 * - list_all_transcriptions returns camelCase (TranscriptionRecordRaw in history.svelte.ts)
 * - list_audio_devices returns snake_case id/name/is_default (AudioDevice in settings.svelte.ts)
 * - get_dictionary_entries returns DictionaryEntry with camelCase caseSensitive
 * - fetch_model_manifest returns ModelInfo with all snake_case fields (ModelManager.svelte)
 * - get_all_prompts returns PromptTemplate with isBuiltin camelCase (AIEnhancementSettings.svelte)
 * - get_storage_usage returns camelCase (StoragePane.svelte)
 */

import type { CommandMap } from './tauri-mock';

// ---------------------------------------------------------------------------
// Seed data
// ---------------------------------------------------------------------------

const MOCK_CONFIG = {
  version: 1,
  audio: { deviceId: null, sampleRate: 16000, playSounds: true, soundVolume: 1 },
  transcription: {
    autoCopy: false,
    autoPaste: true,
    autoSubmit: 'off' as const,
    normaliseWhitespace: true,
    cleanupPunctuation: true,
    sentenceCase: false,
    voiceFormattingCommands: true,
    dictationCleanup: true,
    liveWords: false,
    vocabularyBias: true,
    typingTool: 'auto' as const,
    modelIdleUnloadSecs: null,
  },
  shortcuts: {
    toggleRecording: 'F13',
    toggleRecordingAlt: 'CommandOrControl+Shift+Space',
    copyLast: 'F14',
    toggleEnhancement: null,
    openHistory: 'CommandOrControl+Shift+H',
    cancelRecording: null,
    recordingMode: 'toggle' as const,
    handsFreeSilenceSecs: 2.0,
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
    showInDock: false,
    checkForUpdates: true,
    showRecordingIndicator: true,
    indicatorStyle: 'cursor-dot' as const,
    windowDecorations: true,
    uiScale: 100,
    historyMaxAgeMinutes: 0,
    appearance: 'dark' as const,
  },
  recorder: { position: 'top-right' as const },
  integrations: {
    apiEnabled: false,
    apiPort: 8765,
    mcpEnabled: false,
    cliControl: false,
  },
  telemetry: { endpoint: '', headersHelper: '' },
  publish: { enabled: false, url: '', username: '' },
  externalDictionary: { enabled: false, url: '', username: '', device: '', credentialHelper: '' },
  meetings: { enabled: false },
};

const MOCK_MODELS = [
  {
    id: 'whisper-base-en',
    name: 'Whisper Base (English)',
    size_mb: 148,
    downloaded: true,
    disk_size: 155000000,
    recommended: false,
    languages: ['en'],
    update_available: false,
    selected: true,
    model_type: 'whisper',
    backend_available: true,
    accelerator: 'whisper.cpp (Metal GPU)',
  },
  {
    id: 'whisper-small-en',
    name: 'Whisper Small (English)',
    size_mb: 461,
    downloaded: false,
    disk_size: null,
    recommended: true,
    languages: ['en'],
    update_available: false,
    selected: false,
    model_type: 'whisper',
    backend_available: true,
    accelerator: 'whisper.cpp (Metal GPU)',
  },
];

const HOUR = 3600 * 1000;

interface MockRecord {
  id: string;
  text: string;
  createdAt: string;
  durationSeconds: number | null;
  audioPath: string | null;
  isEnhanced: boolean;
  rawText: string | null;
  enhancementPrompt: string | null;
  transcriptionModelName: string | null;
  transcriptionDurationSeconds: number | null;
  enhancementModelName: string | null;
  enhancementDurationSeconds: number | null;
}

function mockRecord(
  id: string,
  hoursAgo: number,
  seconds: number,
  text: string,
  { enhanced = false, imported = false } = {}
): MockRecord {
  const stem = imported ? 'thoth_import' : 'thoth_recording';
  return {
    id,
    text,
    createdAt: new Date(Date.now() - hoursAgo * HOUR).toISOString(),
    durationSeconds: seconds,
    audioPath: `/Users/dev/.thoth/Recordings/${stem}_${id}.wav`,
    isEnhanced: enhanced,
    rawText: enhanced ? text.toLowerCase().replace(/[.,?!]/g, '') : text,
    enhancementPrompt: enhanced ? 'Fix grammar and punctuation.' : null,
    transcriptionModelName: 'fluidaudio-parakeet-tdt-coreml',
    transcriptionDurationSeconds: Math.max(0.1, seconds / 200),
    enhancementModelName: enhanced ? 'llama3.2' : null,
    enhancementDurationSeconds: enhanced ? 0.7 : null,
  };
}

const FILLER = [
  'Move the planning session to the afternoon and book the small meeting room.',
  'The invoice total looks right, so send it through to accounts today.',
  'Add a retry with a short delay before the upload reports a failure.',
  'Pick up the parcel on the way home and water the herbs tonight.',
  'Draft a reply thanking them for the report and ask for the raw figures.',
  'The second prototype runs cooler once the vent is widened.',
];

const mockRecords: MockRecord[] = [
  mockRecord(
    'r1',
    0.4,
    24,
    'Can we push the schema cutover to Thursday morning after the staging backup finishes? I want a clean rollback script verified before anyone touches the production tables.\n\nIf the dry run passes by midday, send the sign-off note to the platform team and lock the release branch.',
    { enhanced: true }
  ),
  mockRecord('r2', 1.8, 9, 'Remind me to order two bags of espresso beans and check whether the veranda light needs a new globe.'),
  mockRecord('r3', 26, 16, 'The structural footing on the northern boundary needs another twenty millimetres of packing before the slab goes down.'),
  mockRecord('r4', 28, 862, 'Workshop notes from the kickoff: three priorities agreed for January, offline sync, the audit trail and installer size.', { imported: true }),
  mockRecord('r5', 75, 11, 'Looks good to merge once the flaky timeout test in the audio ring buffer is fixed.'),
  mockRecord('r6', 140, 13, "Double-check the migration rollback steps for the billing ledger before Monday's release."),
  mockRecord('r7', 340, 18, 'Confirmed the feature flag rollback works cleanly without restarting the worker pool.', { enhanced: true }),
  mockRecord('s1', 400, 47, 'Thank you.'),
  mockRecord('s2', 450, 23, 'Okay.'),
  ...Array.from({ length: 605 }, (_, i) =>
    mockRecord(`f${i}`, 480 + i * 13, 8 + (i % 23), FILLER[i % FILLER.length]!, {
      enhanced: i % 4 === 0,
    })
  ),
];

const trashed = new Map<string, { record: MockRecord; deletedAt: string }>(
  [
    mockRecord('t1', 90, 31, 'Um.'),
    mockRecord('t2', 260, 19, 'Yeah, right.'),
  ].map((record) => [record.id, { record, deletedAt: new Date().toISOString() }])
);

const ids = (args: unknown) => (args as { ids?: string[] } | undefined)?.ids ?? [];

function takeRecord(id: string): MockRecord | undefined {
  const at = mockRecords.findIndex((r) => r.id === id);
  return at < 0 ? undefined : mockRecords.splice(at, 1)[0];
}

const newestFirst = () =>
  mockRecords.sort((a, b) => b.createdAt.localeCompare(a.createdAt));

/** A quiet synthetic WAV, so the player has a waveform to draw. */
function mockWav(): ArrayBuffer {
  const rate = 8000;
  const samples = rate * 24;
  const view = new DataView(new ArrayBuffer(44 + samples * 2));
  const tag = (at: number, text: string) =>
    [...text].forEach((c, i) => view.setUint8(at + i, c.charCodeAt(0)));
  tag(0, 'RIFF');
  view.setUint32(4, 36 + samples * 2, true);
  tag(8, 'WAVEfmt ');
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, rate, true);
  view.setUint32(28, rate * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  tag(36, 'data');
  view.setUint32(40, samples * 2, true);
  for (let i = 0; i < samples; i++) {
    const swell = 0.3 + 0.7 * Math.abs(Math.sin(i / 2900) * Math.sin(i / 7300));
    view.setInt16(44 + i * 2, Math.sin(i / 3) * swell * 3000, true);
  }
  return view.buffer;
}

const MOCK_AUDIO_DEVICES = [
  { id: 'default', name: 'MacBook Pro Microphone', is_default: true },
  { id: 'usb-1', name: 'DJI MIC MINI', is_default: false },
];

const MOCK_DICTIONARY_ENTRIES = [
  { from: 'github', to: 'GitHub', caseSensitive: false },
  { from: 'postgres', to: 'PostgreSQL', caseSensitive: false },
  { from: 'kubernetes', to: 'Kubernetes', caseSensitive: false },
  { from: 'im', to: "I'm", caseSensitive: false },
];

const MOCK_PROMPTS = [
  {
    id: 'fix-grammar',
    name: 'Fix Grammar',
    template: 'Fix grammar and punctuation in the following text.\n\nText: {text}',
    isBuiltin: true,
  },
  {
    id: 'summarise',
    name: 'Summarise',
    template: 'Summarise the following text in one sentence.\n\nText: {text}',
    isBuiltin: true,
  },
];

const MOCK_STORAGE_USAGE = {
  modelsBytes: 155000000,
  recordingsBytes: 0,
  databaseBytes: 32768,
  configBytes: 1024,
  fluidaudioBytes: 0,
  totalBytes: 155033792,
  recordingCount: 0,
};

// ---------------------------------------------------------------------------
// Insights mock data
// ---------------------------------------------------------------------------

/** Build ~14 months of realistic activity ending today, so heatmap month labels span multiple months */
function buildMockActivity(): Array<{ day: string; count: number; words: number }> {
  const activity = [];
  const today = new Date();
  // Seed the RNG deterministically so the heatmap looks the same each load
  let seed = 42;
  const rand = () => {
    seed = (seed * 1664525 + 1013904223) & 0xffffffff;
    return (seed >>> 0) / 0xffffffff;
  };

  // 365 days = one full year of data so all month labels appear
  for (let i = 364; i >= 0; i--) {
    const d = new Date(today);
    d.setDate(d.getDate() - i);
    const day = [
      d.getFullYear(),
      String(d.getMonth() + 1).padStart(2, '0'),
      String(d.getDate()).padStart(2, '0'),
    ].join('-');
    // Realistic pattern: weekdays heavier, occasional weekends, some gaps
    const dow = d.getDay();
    const isWeekend = dow === 0 || dow === 6;
    const base = isWeekend ? 2 : 8;
    const r = rand();
    if (r < 0.15) {
      // Day off
      continue;
    }
    const count = Math.round(base * r * 2 + 1);
    const words = count * Math.round(30 + rand() * 80);
    activity.push({ day, count, words });
  }
  return activity;
}

const MOCK_INSIGHTS_DATA = {
  totals: {
    totalCount: 1842,
    totalAudioSeconds: 28560,
    totalWords: 183400,
    enhancedCount: 312,
    typingTimeSavedSeconds: 275100, // 183400 words / 40 wpm * 60s
    firstRecordingAt: new Date(Date.now() - 90 * 24 * 3600 * 1000).toISOString(),
  },
  activity: buildMockActivity(),
  currentStreak: 14,
  longestStreak: 31,
  throughput: [
    {
      name: 'fluidaudio-parakeet-tdt-coreml',
      count: 1200,
      avgAudioDuration: 8.2,
      avgProcessingTime: 0.12,
      speedFactor: 67,
    },
    {
      name: 'ggml-large-v3-turbo',
      count: 580,
      avgAudioDuration: 11.4,
      avgProcessingTime: 0.67,
      speedFactor: 17,
    },
    {
      name: 'parakeet-tdt-1.1',
      count: 62,
      avgAudioDuration: 6.1,
      avgProcessingTime: 1.05,
      speedFactor: 5.8,
    },
  ],
  modelUsage: {
    backendCounts: [
      { name: 'fluidaudio-parakeet-tdt-coreml', count: 1200 },
      { name: 'ggml-large-v3-turbo', count: 580 },
      { name: 'parakeet-tdt-1.1', count: 62 },
    ],
    enhancementPrompts: [
      { prompt: 'Fix grammar and punctuation', count: 210 },
      { prompt: 'Summarise', count: 102 },
    ],
    enhancedPct: 17,
  },
  lengthHistogram: [
    { bucketLabel: '0-5s', count: 412 },
    { bucketLabel: '5-10s', count: 690 },
    { bucketLabel: '10-20s', count: 420 },
    { bucketLabel: '20-40s', count: 196 },
    { bucketLabel: '40-60s', count: 74 },
    { bucketLabel: '60-120s', count: 36 },
    { bucketLabel: '120s+', count: 14 },
  ],
  timeOfDay: [
    2, 0, 0, 0, 0, 1, 4, 18, 72, 95, 112, 98, 85, 76, 88, 102, 94, 68, 42, 28, 14, 8, 4, 2,
  ],
  storage: {
    recordingsBytes: 412 * 1024 * 1024,
    modelsBytes: 155 * 1024 * 1024,
    dbBytes: 2.4 * 1024 * 1024,
    totalBytes: (412 + 155 + 2.4) * 1024 * 1024,
    oldestRecordingAt: new Date(Date.now() - 90 * 24 * 3600 * 1000).toISOString(),
  },
};

const MOCK_MEETING = {
  id: 'm1',
  title: 'Meeting 2026-01-12 10:00',
  startedAt: '2026-01-12T00:00:00Z',
  endedAt: '2026-01-12T00:30:00Z',
  folder: null,
};

const MOCK_SEGMENTS = [
  { track: 'them', start: 2, end: 8, text: 'Can we move the schema cutover to Thursday?' },
  { track: 'me', start: 9, end: 14, text: 'Yes, once the rollback script is verified.' },
];

// ---------------------------------------------------------------------------
// Command map
// ---------------------------------------------------------------------------

export const thothMockCommands: CommandMap = {
  // -- Startup-critical (must resolve for initialise() to complete) --
  get_config: () => MOCK_CONFIG,
  // The frontend's only source of defaults (#127). Mocked with the same shape as
  // get_config so the dev harness exercises the real code path.
  get_default_config: () => MOCK_CONFIG,
  get_model_directory: () => '/Users/dev/.thoth/models',
  check_model_downloaded: () => true,
  init_transcription: () => undefined,
  get_pipeline_state: () => 'idle',

  // -- What's new (#113). Null keeps the dev shell free of the modal; the
  //    real command answers only when the running version's notes are unseen.
  whats_new: () => null,
  mark_whats_new_seen: () => undefined,

  // -- Sounds (called during soundStore.load()) --
  are_sounds_enabled: () => true,
  get_sound_volume: () => 1,
  set_sound_volume: () => undefined,

  // -- Settings store initialise() (loads audio devices) --
  list_audio_devices: () => MOCK_AUDIO_DEVICES,

  // -- Model manager --
  fetch_model_manifest: () => MOCK_MODELS,
  get_download_progress: () => 'Idle',
  get_manifest_update_time: () => new Date(Date.now() - 3600 * 1000).toISOString(),

  // -- History --
  list_all_transcriptions: (args) => {
    const { offset = 0, limit = 100 } = (args ?? {}) as { offset?: number; limit?: number };
    return newestFirst().slice(offset, offset + limit);
  },
  paste_target: () => 'Notes',
  paste_to_previous_app: () => undefined,
  open_settings: () => undefined,
  'plugin:fs|read_file': () => mockWav(),

  // -- Dictionary --
  get_dictionary_entries: () => MOCK_DICTIONARY_ENTRIES,

  // -- AI rewrite --
  get_all_prompts: () => MOCK_PROMPTS,

  // -- Counts --
  get_transcription_stats_cmd: () => ({ totalCount: mockRecords.length }),

  // -- Storage pane --
  get_storage_usage: () => MOCK_STORAGE_USAGE,

  // -- Settings window --
  resolve_input_device: () => ({
    saved_missing: false,
    active: MOCK_AUDIO_DEVICES[0],
    system_default: MOCK_AUDIO_DEVICES[0],
    reason: 'system_default',
  }),
  'plugin:app|version': () => '2026.1.0',
  'plugin:telemetry|telemetry_get': () => ({
    endpoint: '',
    headersHelper: '',
    started: false,
    fromEnv: false,
    savedEndpoint: '',
    savedHeadersHelper: '',
  }),
  get_publish_status: () => ({ hasPassword: false, lastPublishAt: null, lastError: null }),
  get_external_dictionary_status: () => ({ hasPassword: false, lastSyncAt: null, lastError: null }),

  // -- Statistics, Short and Trash --
  get_insights: () => MOCK_INSIGHTS_DATA,
  get_cruft_candidates: () =>
    mockRecords
      .filter((r) => r.text.length / (r.durationSeconds || 1) < 1)
      .map(({ id }) => ({ id })),
  quarantine_recordings: (args) => {
    for (const id of ids(args)) {
      const record = takeRecord(id);
      if (record) trashed.set(id, { record, deletedAt: new Date().toISOString() });
    }
    return ids(args).length;
  },
  restore_recordings: (args) => {
    for (const id of ids(args)) {
      const entry = trashed.get(id);
      if (entry) mockRecords.push(entry.record);
      trashed.delete(id);
    }
    return ids(args).length;
  },
  purge_trash: (args) => {
    ids(args).forEach((id) => trashed.delete(id));
  },
  list_trash: () =>
    [...trashed.values()].map(({ record, deletedAt }) => ({
      id: record.id,
      textPreview: record.text.slice(0, 80),
      createdAt: record.createdAt,
      deletedAt,
      durationSeconds: record.durationSeconds,
      fileBytes: 524800,
      audioMoved: true,
      audioPath: record.audioPath,
    })),

  // -- Permissions pane --
  get_permissions: () => ({ microphone: true, accessibility: true }),
  request_permissions: () => undefined,

  // -- Settings: Show in Dock --
  get_show_in_dock: () => false,

  // -- No-ops: write commands (set_*, delete_*, play_*, etc.) --
  patch_config: () => MOCK_CONFIG,
  set_audio_device: () => undefined,
  set_sounds_enabled: () => undefined,
  set_selected_model_id: () => undefined,
  set_show_in_dock: () => undefined,
  reregister_shortcuts: () => [],
  add_dictionary_entry: () => undefined,
  update_dictionary_entry: () => undefined,
  remove_dictionary_entry: () => undefined,
  import_dictionary: () => 0,
  export_dictionary: () => '[]',
  save_custom_prompt_cmd: () => undefined,
  delete_custom_prompt_cmd: () => undefined,
  download_model: () => undefined,
  delete_model: () => undefined,
  reset_download_state: () => undefined,
  delete_fluidaudio_cache: () => undefined,
  init_fluidaudio_transcription: () => undefined,
  delete_transcription_by_id: (args) => {
    takeRecord((args as { id: string }).id);
  },
  delete_all_transcriptions_cmd: () => {
    mockRecords.length = 0;
  },
  pipeline_retranscribe: () => ({ success: false, error: 'No model in the browser' }),
  play_error_sound: () => undefined,
  pipeline_cancel: () => undefined,
  // Slow enough to see the working state.
  pipeline_transcribe_file: async (args) => {
    await new Promise((done) => setTimeout(done, 1500));
    const record = mockRecord(
      `imported-${mockRecords.length}`,
      0,
      862,
      'Workshop notes from the kickoff: three priorities agreed for January, offline sync, the audit trail and installer size. First, keep local recordings searchable without any network dependency.',
      { imported: true }
    );
    mockRecords.unshift(record);
    return {
      success: true,
      ...record,
      transcriptionId: record.id,
      error: null,
      fileName: (args as { filePath: string }).filePath,
    };
  },
  show_recording_indicator: () => undefined,
  hide_recording_indicator: () => undefined,
  refresh_tray_menu: () => undefined,
  open_url: () => undefined,
  delete_all_data: () => undefined,
  delete_all_recordings: () => 0,
  export_to_csv: () => 0,
  export_to_json: () => 0,
  export_to_txt: () => 0,
  enter_capture_mode: () => 'F13',
  exit_capture_mode: () => [],
  report_key_event: () => undefined,
  start_audio_preview: () => undefined,
  stop_audio_preview: () => undefined,

  // -- Meetings (set MOCK_CONFIG.meetings.enabled to see the tab) --
  meeting_list: () => [MOCK_MEETING],
  meeting_status: () => ({ active: null, transcribing: [] }),
  meeting_get: () => ({ ...MOCK_MEETING, segments: MOCK_SEGMENTS }),
  meeting_notes: () =>
    '## Summary\n\nAgreed to move the cutover to **Thursday**.\n\n## Actions\n\n- Me: write the rollback script\n- Them: send the sign-off note',
  meeting_model_problem: () => null,
  meeting_images: () => [],
  'plugin:window|get_all_windows': () => [],
  'plugin:webview|set_webview_zoom': () => null,
  meeting_add_image: () => null,
  meeting_delete_image: () => null,
  meeting_save_notes: () => null,
  meeting_folders: () => [],
  meeting_create_folder: () => undefined,
  meeting_rename: () => undefined,
  meeting_set_folder: () => undefined,
  meeting_rename_folder: () => undefined,
  meeting_note_options: () => ({
    templates: ['Standard meeting', 'Stand-up', '1:1'],
    templatesDir: '/Users/dev/.thoth/meeting-templates',
    remoteEndpoint: null,
  }),

  // -- Integrations (Local Control API + MCP server) --
  get_integrations_status: () => ({
    apiEnabled: false,
    apiRunning: false,
    apiPort: 8765,
    mcpEnabled: false,
    hasToken: true,
  }),
  get_api_token: () => 'thoth-dev-0000-1111-2222-3333-444455556666',
  set_api_enabled: () => undefined,
  set_mcp_enabled: () => undefined,
  rotate_api_token: () => 'thoth-dev-rotated-aaaa-bbbb-cccc-ddddeeeeffff',
};
