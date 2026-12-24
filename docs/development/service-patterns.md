# Service Architecture Patterns

Patterns for Thoth's Rust backend. The module list is in [architecture-overview.md](architecture-overview.md); locking and threads are in [concurrency-patterns.md](concurrency-patterns.md).

## Global State

- `OnceLock<Mutex<Option<T>>>` for a service initialised later with runtime parameters (the transcription service).
- `OnceLock<Mutex<T>>` for one that has defaults (the enhancement backend).

### Database Connection Pattern

One connection, opened by `initialise_database` with `journal_mode = WAL`, `busy_timeout = 5000` and `foreign_keys = ON`, behind a mutex (`database::connection()`), as Bragi's `db/mod.rs` does. Hold the guard only for the queries: decode audio or walk directories after dropping it (`insights.rs` `get_cruft_candidates`), and never call a function that takes it while holding it.

## Tauri Commands

Commands are the frontend's interface. A fallible one returns `Result<T, crate::error::Error>`, which serialises to its message string:

```rust
#[tauri::command]
pub fn init_fluidaudio_transcription() -> Result<(), Error> { /* ... */ }

#[tauri::command]
pub async fn check_ollama_available() -> bool { /* ... */ }
```

Register each in the `tauri::generate_handler!` list in `lib.rs`. Startup work goes in the `.setup` hook there.

## Error Handling

- `thiserror` for domain errors (`DatabaseError`, and the command boundary's `Error`, which folds in database and `anyhow` errors).
- `anyhow` inside services, where context matters more than type.

## Logging

Use `tracing`: `info!` for state changes, `warn!` for recoverable problems, `error!` for failures. Only events with `target: TELEMETRY_TARGET` leave the device, so never put transcript text on one.

## Backend Selection

Multiple implementations sit behind an enum: `TranscriptionService` wraps the Whisper, Parakeet or FluidAudio service (the last two feature-gated) and dispatches `transcribe` to it.

## Module Re-exports

Use `pub use` for a module's public API, as `database/mod.rs` does.
