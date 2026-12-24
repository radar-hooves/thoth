# Concurrency Patterns

Async, thread safety and synchronisation in Thoth's Rust backend.

## Overview

- **Tokio** for async commands and network I/O
- **Dedicated threads** for audio writing and other long-running loops
- **parking_lot** `Mutex` and `RwLock` (no poisoning)
- **Atomics** for flags and counters
- **OnceLock** for lazy globals
- **Tauri events** to reach the frontend

## Pipeline State

```
idle → recording → transcribing → [filtering] → [enhancing] → outputting → completed
                      ↑
file import: converting
```

A failure emits `failed`; cancel returns to `idle`.

Capture and processing are tracked apart (`pipeline.rs`):

- `PIPELINE_RUNNING` (`AtomicBool`) is true only while a capture stream is open. It is cleared as soon as capture stops, so a new recording can start while the last one is processed.
- `PROCESSING_COUNT` counts detached processing tasks; `ProcessingGuard` keeps it balanced even on a panic.
- `get_pipeline_state` reports `Recording` first, then `Transcribing`, then `Idle`.
- `OUTPUT_LOCK` (a Tokio mutex) serialises clipboard save, paste and restore.
- Record key presses queue on a channel (`hotkey_toggle`) and are handled in order.

## Globals

```rust
static TRANSCRIPTION_SERVICE: OnceLock<Mutex<Option<TranscriptionService>>> = OnceLock::new();

fn get_service() -> &'static Mutex<Option<TranscriptionService>> {
    TRANSCRIPTION_SERVICE.get_or_init(|| Mutex::new(None))
}
```

Read-heavy state takes an `RwLock` instead, as the shortcut manager does. The model is one instance, so `transcription/gate.rs` orders callers by priority before they take its lock.

Delayed work checks a generation counter so a newer press supersedes it (`IDLE_GENERATION` for the warm stream teardown, `HANDS_FREE_GENERATION` for the silence watcher).

## Audio Thread

The cpal callback must not block. While armed it sends each block down an unbounded `crossbeam_channel`; the writer thread drains it, resamples and writes the WAV until it receives `Stop`. A slow consumer delays the file but never shortens it. Metering uses a lock-free ring buffer, where dropping samples is acceptable.

## Tokio

Processing is spawned as a detached task by `pipeline_stop_and_process`, and inference runs under `tokio::task::spawn_blocking`. Clone a client out of its lock before awaiting:

```rust
let client = get_backend().lock().ollama.clone();
client.is_available().await
```

## Events

| Event                   | Payload or meaning                        |
| ----------------------- | ----------------------------------------- |
| `pipeline-progress`     | `PipelineProgress` (state, message, device name) |
| `recording-state`       | Authoritative `PipelineState`             |
| `pipeline-complete`     | `PipelineResult`                          |
| `pipeline-cancelled`    | Cancelled                                 |
| `enhancement-skipped`   | Why the text was pasted unenhanced        |
| `recording-audio-level` | Meter levels while recording              |
| `dictation-notice`      | A problem to show the user                |

## Memory Ordering

Flags that hand off between threads use `Ordering::SeqCst` for simplicity.

## See Also

- [audio-pipeline.md](audio-pipeline.md)
- [service-patterns.md](service-patterns.md)
