# Thoth Architecture Overview

## System Overview

Thoth is a voice-to-text application built with Tauri 2, with a Rust backend and a Svelte 5 frontend, for macOS, Linux and Windows. It runs from the menu bar or tray: it records audio, transcribes it locally (FluidAudio, whisper.cpp or Sherpa-ONNX) and optionally rewrites the result with a local model.

## State Machine

![Architecture](../diagrams/architecture.svg)

`PipelineState` (`pipeline.rs`) names each stage: `idle`, `recording`, `converting` (file imports), `transcribing`, `filtering`, `enhancing`, `outputting`, `completed`, `failed`.

## Rust Backend Modules

In `src-tauri/src/`:

| Module                   | Description                                                                 |
| ------------------------ | --------------------------------------------------------------------------- |
| `lib.rs`                 | Entry point, Tauri setup, plugins, command registration                     |
| `pipeline.rs`            | Recording → transcription → output orchestration                            |
| `config.rs`, `config/`   | Configuration and its webview commands                                      |
| `audio/`                 | Capture, devices, decoding, resampling, metering, speech gate, silence trim |
| `transcription/`         | Backends, models, live words, output filtering                              |
| `enhancement/`           | Ollama and OpenAI-compatible clients, prompt templates                      |
| `database/`              | SQLite: transcriptions, statistics, trash                                   |
| `shortcuts/`             | Global shortcut registration, Wayland portal, Hyprland                      |
| `keyboard_service.rs`    | Modifier-only shortcuts and shortcut capture                                |
| `clipboard.rs`           | Clipboard save and restore                                                  |
| `text_insert.rs`, `text_insert/` | Paste or typing at the cursor                                       |
| `dictionary.rs`, `canonical.rs`  | Word replacements and canonical terms                               |
| `publish.rs`             | Publishes the word lists to a WebDAV file                                   |
| `external_dictionary.rs` | Takes the word lists from an external dictionary service                    |
| `export.rs`              | Export to JSON, CSV or TXT                                                  |
| `storage.rs`             | Storage usage and data deletion                                             |
| `control_api/`, `mcp_server/` | Local HTTP API and MCP server                                          |
| `platform/`              | Permissions, GPU detection, and on macOS the live words input method        |
| `recording_indicator.rs`, `mouse_tracker.rs` | Indicator window and cursor following                   |
| `tray.rs`, `menus.rs`    | Tray and macOS menu bar                                                     |
| `sound.rs`               | Recording cues                                                              |
| `commands/`              | Miscellaneous Tauri commands                                                |
| `changelog.rs`           | Release notes shown after an update                                         |
| `telemetry_metrics.rs`   | Process metric samples                                                      |
| `app_handle.rs`, `error.rs` | Shared app handle and command error type                                 |

## Frontend Structure

In `src/`:

- **Windows** (`lib/windows/`): `History.svelte` (History and Statistics views) and `Settings.svelte`, whose four tabs (Recording, Speech, Words, App) are in `settings/`.
- **Components** (`lib/components/`): the panes, dialogues and editors those windows compose.
- **Stores** (`lib/stores/`): runes-based state, such as `pipeline.svelte.ts`, `config.svelte.ts` and `history.svelte.ts`.
- **Routes** (`routes/`): `/` (History), `/settings`, and `/recording-indicator` (overlay, in the `(indicator)` group).

## Communication

The frontend calls Rust commands with `invoke` and listens for events the backend emits through `tauri::Emitter`:

```typescript
const state = await invoke<PipelineState>('get_pipeline_state');
const result = await invoke<PipelineResult>('pipeline_transcribe_file', { filePath });

await listen<PipelineState>('recording-state', (event) => { /* ... */ });
```

## Data Flow

```
Hotkey → Recording → WAV file → Transcription → Filtering
       → Enhancement (optional) → Output at cursor → History
```

See [audio-pipeline.md](audio-pipeline.md) for each stage.

## Data Storage

User data lives in `~/.thoth` (`THOTH_DATA_DIR` overrides it); [data-model.md](data-model.md) lists the files. FluidAudio's model cache is outside it.

### Uninstall

Delete `~/.thoth` and the application.

## Threading Model

| Work              | Where it runs                                  |
| ----------------- | ---------------------------------------------- |
| Svelte UI         | Webview main thread                            |
| Async commands    | Tokio runtime                                  |
| Audio callback    | cpal's real-time thread                        |
| WAV writing       | A writer thread per recording                  |
| Transcription     | Tokio blocking thread                          |
| Live words        | `live-dictation` thread                        |
| Cursor tracking   | `mouse-tracker` thread                         |
| AI enhancement    | Async task (HTTP)                              |

## External Dependencies

| Dependency    | Purpose                                  |
| ------------- | ---------------------------------------- |
| tauri         | Desktop app framework                    |
| cpal          | Audio capture                            |
| rubato, hound | Resampling and WAV files                 |
| webrtc-vad    | Speech detection                         |
| whisper-rs    | whisper.cpp bindings                     |
| sherpa-onnx   | Parakeet and streaming models            |
| fluidaudio-rs | Apple Neural Engine transcription        |
| rusqlite      | SQLite                                   |
| reqwest       | Enhancement APIs and model downloads     |
| serde         | Configuration and IPC                    |
| tracing       | Logging                                  |
