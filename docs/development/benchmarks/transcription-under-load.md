# Transcription Under CPU Load (macOS)

A dictation is transcribed at the user-initiated thread class. Under a CPU load, niced or not, that keeps most of the speed of a quiet Mac, and on a quiet Mac it costs nothing.

## The change

`transcribe_file_with_priority` (`src-tauri/src/transcription/mod.rs`) raises its own thread for `Priority::Interactive` and puts back the class and relative priority it found. That covers dictation, and History's re-transcribe and file transcription in the window. MCP and HTTP file jobs are `Background` and are left alone.

## Run 2026-12-30 23:22 AEST

- Hardware: Apple M1 Max (10 cores), macOS 27.3
- Model: `fluidaudio-parakeet-tdt-coreml` (FluidAudio 0.15.0), loaded and warm
- Builds: release builds of `thoth_lib` without and with the change, each calling `transcribe_file` from a throwaway harness on a Tokio blocking thread
- Audio: the synthetic fixture `speech_no_custom_terms.wav` (4.1 s), and the two speech fixtures joined twice over (13.3 s)
- Load: 20 `yes` processes, either `nice -n 15` or at normal priority
- 20 runs per cell, the two builds alternating (ABBA), in two halves with the conditions in opposite order

| clip   | load   | without: median (p10–p90) | with: median (p10–p90) |
| ------ | ------ | ------------------------- | ---------------------- |
| 13.3 s | none   | 328 ms (304–350)          | 315 ms (302–338)       |
| 13.3 s | niced  | 902 ms (834–1045)         | 357 ms (331–366)       |
| 13.3 s | normal | 962 ms (825–1095)         | 352 ms (329–376)       |
| 4.1 s  | none   | 106 ms (103–120)          | 107 ms (105–120)       |
| 4.1 s  | niced  | 198 ms (164–225)          | 124 ms (119–144)       |
| 4.1 s  | normal | 212 ms (180–260)          | 123 ms (117–141)       |

Every run of a clip gave the same transcript in both builds. "None" means no added load; other work on the Mac was not stopped.

Not measured: the paste and post-processing, a real dictation in the running app, the Whisper and Sherpa-ONNX backends, and a dictation waiting behind a background job that holds the model at the default class.

## Which threads do the work

- `transcribe_file` runs on a Tokio blocking thread, which starts at the `default` class.
- The FluidAudio bridge starts a Swift `Task` from that thread and waits. The task and Core ML's queues take the caller's class: sampled on `default-qos` queues from a default caller, on `user-initiated-qos` from a user-initiated one. A user-interactive caller also lands on `user-initiated-qos`, so it buys nothing more.
- Whisper's CPU threads and Sherpa-ONNX's pool are plain pthreads the libraries create, which should not take the caller's class (read from source, not measured).
- AI enhancement runs in another process over HTTP; no thread class in Thoth reaches it.
