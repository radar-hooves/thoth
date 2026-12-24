# Data Model and Persistence

## Overview

Thoth keeps transcriptions in SQLite and configuration and word lists in JSON, all in `~/.thoth/` (`THOTH_DATA_DIR` overrides it).

```
~/.thoth/
├── thoth.db              # Transcriptions and trash
├── config.json           # Configuration
├── dictionary.json       # Word replacements
├── canonical_terms.json  # Canonical terms
├── prompts.json          # Custom enhancement prompts
├── control_api_token     # Local API token
├── models/               # Downloaded models
└── Recordings/           # thoth_recording_YYYYMMDD_HHMMSS.wav (UTC), 16 kHz mono
```

## SQLite Database

One connection (WAL, `busy_timeout = 5000`, `foreign_keys = ON`), opened at startup by `initialise_database`, which also runs pending migrations (tracked in the `migrations` table).

### `transcriptions`

| Column                           | Type    | Description                                         |
| -------------------------------- | ------- | --------------------------------------------------- |
| `id`                             | TEXT    | UUID primary key                                    |
| `text`                           | TEXT    | Final text                                          |
| `raw_text`                       | TEXT    | The recogniser's words, when anything changed them  |
| `duration_seconds`               | REAL    | Audio duration (nullable)                           |
| `created_at`                     | TEXT    | ISO 8601 timestamp                                  |
| `audio_path`                     | TEXT    | Recording path (nullable)                           |
| `is_enhanced`                    | INTEGER | 1 if AI-enhanced                                    |
| `enhancement_prompt`             | TEXT    | Prompt used (nullable)                              |
| `transcription_model_name`       | TEXT    | Model used (nullable)                               |
| `transcription_duration_seconds` | REAL    | Time to transcribe (nullable)                       |
| `enhancement_model_name`         | TEXT    | Enhancement model (nullable)                        |
| `enhancement_duration_seconds`   | REAL    | Time to enhance (nullable)                          |

The Rust `Transcription` struct serialises these in camelCase. The `trash` table holds the same columns plus `original_path`, `deleted_at` and `audio_moved`, so an entry can be restored.

## Configuration

`config.json` carries a schema `version` and the sections below.

### `audio`

| Field          | Default | Description                              |
| -------------- | ------- | ---------------------------------------- |
| `device_id`    | none    | Input device (none = system default)     |
| `sample_rate`  | 16000   | Sample rate in Hz                        |
| `play_sounds`  | true    | Play recording cues                      |
| `sound_volume` | 1.0     | Cue volume, 0.0 to 1.0                   |
| `warm_stream`  | true    | Keep the input stream open between takes |

### `transcription`

| Field                       | Default | Description                                |
| --------------------------- | ------- | ------------------------------------------ |
| `model_id`                  | none    | Model (none = the manifest's recommended)  |
| `live_words`                | false   | Show words while speaking                  |
| `auto_copy`                 | false   | Copy to clipboard                          |
| `auto_paste`                | true    | Paste at cursor                            |
| `auto_submit`               | off     | `off`, `enter`, `ctrl_enter`, `cmd_enter`  |
| `normalise_whitespace`      | true    | Collapse and trim whitespace               |
| `cleanup_punctuation`       | true    | Fix spacing around punctuation             |
| `sentence_case`             | false   | Capitalise sentences                       |
| `voice_formatting_commands` | true    | "new line" / "new paragraph" become breaks |
| `dictation_cleanup`         | true    | Numbers, units, fillers, AU spelling       |
| `vocabulary_bias`           | true    | Feed the word lists to Whisper             |
| `typing_tool`               | auto    | Preferred Linux typing tool                |
| `model_idle_unload_secs`    | none    | Unload the model after idle (none = never) |

### `shortcuts`

| Field                     | Default                                 | Description                       |
| ------------------------- | --------------------------------------- | --------------------------------- |
| `toggle_recording`        | `ShiftRight` on macOS, `F13` elsewhere  | Primary record key                |
| `toggle_recording_alt`    | `CommandOrControl+Shift+Space`          | Alternative                       |
| `copy_last`               | `F14`                                   | Copy last transcription           |
| `toggle_enhancement`      | none                                    | Toggle AI enhancement             |
| `open_history`            | `CommandOrControl+Shift+H`              | Show History                      |
| `recording_mode`          | `toggle`                                | See below                         |
| `hands_free_silence_secs` | 2.0                                     | Silence that ends hands-free (0.8–10) |

`recording_mode` is `toggle` (press to start and stop), `hands_free` (silence stops), `hold_to_record` (record while held) or `tap_or_hold` (tap latches, a hold stops on release).

### `enhancement`

| Field               | Default                  | Description                  |
| ------------------- | ------------------------ | ---------------------------- |
| `enabled`           | false                    | AI enhancement               |
| `backend`           | `ollama`                 | `ollama` or `openai_compat`  |
| `model`             | `llama3.2`               | Model name                   |
| `prompt_id`         | `fix-grammar`            | Prompt                       |
| `ollama_url`        | `http://localhost:11434` | Ollama server                |
| `openai_compat_url` | `http://localhost:1234`  | OpenAI-compatible server     |
| `api_key`           | none                     | Key for that server          |

### `general`

| Field                      | Default      | Description                                  |
| -------------------------- | ------------ | -------------------------------------------- |
| `show_in_dock`             | false        | Dock icon (macOS)                            |
| `check_for_updates`        | true         | Check automatically                          |
| `show_recording_indicator` | true         | Show the indicator                           |
| `indicator_style`          | `cursor-dot` | `cursor-dot`, `fixed-float` or `pill`        |
| `window_decorations`       | true         | Native decorations (Linux)                   |
| `appearance`               | `dark`       | `system`, `light` or `dark`                  |
| `last_run_version`         | none         | Version last run                             |
| `whats_new_seen_version`   | none         | Version whose release notes were shown       |

### Other sections

- `recorder.position`: `cursor`, `tray-icon`, `top-left`, `top-right` (default), `bottom-left`, `bottom-right` or `centre`.
- `integrations`: local API and MCP server.
- `telemetry`: OTLP exporter endpoint.
- `publish`: WebDAV publishing of the word lists.
- `external_dictionary`: external word-list service.

## Dictionary

```json
{
  "entries": [{ "from": "teh", "to": "the", "caseSensitive": false }]
}
```

## Tauri Commands

| Area          | Commands                                                                                                                                                                  |
| ------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| History       | `list_all_transcriptions`, `delete_transcription_by_id`, `delete_all_transcriptions_cmd`, `get_transcription_stats_cmd`, `get_insights`, `get_cruft_candidates`             |
| Trash         | `quarantine_recordings`, `restore_recordings`, `list_trash`, `purge_trash`                                                                                                  |
| Configuration | `get_config`, `get_default_config`, `patch_config`, `set_enhancement_api_key`                                                                                               |
| Dictionary    | `get_dictionary_entries`, `add_dictionary_entry`, `update_dictionary_entry`, `remove_dictionary_entry`, `import_dictionary`, `export_dictionary` |

The tables above name fields as `config.json` stores them (snake_case). `get_config`, `get_default_config` and `patch_config` return camelCase keys (`device_id` is `deviceId`); `patch_config` accepts either. MCP `setting` and HTTP `/settings` stay snake_case.
