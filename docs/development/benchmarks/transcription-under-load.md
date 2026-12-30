# Transcription Under CPU Load (macOS)

Transcribing at the user-initiated thread class removes the slowdown a niced CPU load causes, and costs nothing on a quiet Mac. The change below is **not built yet**.

## Run 2026-12-30 23:05 AEST

- Hardware: Apple M1 Max, macOS 27.3
- Model: `fluidaudio-parakeet-tdt-coreml` (FluidAudio 0.15.0), loaded and warm
- Audio: the synthetic fixtures `speech_no_custom_terms.wav` (4.1 s), and the two speech fixtures joined twice over (13.3 s)
- Load: 20 `nice -n 15 yes` processes on 10 cores
- 20 runs per cell, one process, a fresh thread per run, the two classes alternating (ABBA), quiet and loaded blocks alternating

| clip   | Mac    | default (today): median (p10–p90) | user-initiated: median (p10–p90) |
| ------ | ------ | --------------------------------- | -------------------------------- |
| 13.3 s | quiet  | 208 ms (188–231)                  | 205 ms (184–222)                 |
| 13.3 s | loaded | 528 ms (363–766)                  | 199 ms (186–238)                 |
| 4.1 s  | quiet  | 116 ms (106–130)                  | 117 ms (105–130)                 |
| 4.1 s  | loaded | 191 ms (165–266)                  | 125 ms (114–141)                 |

Every run of a clip gave the same transcript.

These time FluidAudio's bridge call, `fluidaudio_transcribe_file`, not a Thoth build. Not measured: Thoth's own segmentation and tail decode around that call, the paste, a load that is not niced, and the Whisper and Sherpa-ONNX backends.

## Which threads do the work

- `transcribe_file` runs on a Tokio blocking thread. Nothing sets its class, so it is `default`.
- The FluidAudio bridge starts a Swift `Task` from that thread and waits. The task and Core ML's queues take the caller's class: sampled on `default-qos` queues from a default caller, on `user-initiated-qos` from a user-initiated one. A user-interactive caller also lands on `user-initiated-qos`, so it buys nothing more.
- Whisper's CPU threads and Sherpa-ONNX's pool are plain pthreads the libraries create, which should not take the caller's class (read from source, not measured).
- AI enhancement runs in another process over HTTP; no thread class in Thoth reaches it.

## The change

In `src-tauri/Cargo.toml`, under the macOS dependencies (already in the lockfile transitively):

```toml
libc = "0.2"
```

In `src-tauri/src/transcription/mod.rs`, first line of `transcribe_file_with_priority`, so background file jobs stay at default:

```rust
#[cfg(target_os = "macos")]
let _raised = RaisedThread::for_priority(priority);
```

and beside it:

```rust
/// Runs a live dictation's thread at the user-initiated class, so builds give
/// way to it; FluidAudio's tasks and Core ML inherit the class. Tokio reuses
/// the thread, so dropping this puts the default class back.
#[cfg(target_os = "macos")]
struct RaisedThread;

#[cfg(target_os = "macos")]
impl RaisedThread {
    fn for_priority(priority: Priority) -> Option<Self> {
        // SAFETY: sets the calling thread's own class; no pointers.
        (priority == Priority::Interactive
            && unsafe {
                libc::pthread_set_qos_class_self_np(
                    libc::qos_class_t::QOS_CLASS_USER_INITIATED,
                    0,
                )
            } == 0)
            .then_some(Self)
    }
}

#[cfg(target_os = "macos")]
impl Drop for RaisedThread {
    fn drop(&mut self) {
        // SAFETY: as above.
        unsafe {
            libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_DEFAULT, 0);
        }
    }
}
```

Its test, on a fresh thread, reads the class with `pthread_get_qos_class_np`: user-initiated while an `Interactive` guard is held, default after it drops, default throughout for `Background`.
