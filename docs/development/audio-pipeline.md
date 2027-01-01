# Audio Recording and Transcription Pipeline

## Overview

Thoth captures from any input device with cpal, writes a 16 kHz mono WAV, then transcribes it.

```
Microphone → cpal callback → channel → writer thread → WAV
           → transcription → filtering → [enhancement] → output → history
```

## Audio Capture

`AudioRecorder` (`audio/capture.rs`) never changes the system default device.

- While armed, the audio callback copies each block into an **unbounded** channel, so no captured sample is dropped.
- A writer thread mixes to mono, resamples to 16 kHz (`AudioConverter`), writes Int16 PCM with hound, and feeds the speech gate and any live words session.
- The stream stays open ("warm") for 45 s after a recording, so the next start is instant. `audio.warm_stream = false` opens it per recording, and a Bluetooth input is closed at once.
- A separate `AudioRingBuffer` (65,536 samples) carries samples for level metering only.

## Speech Detection

- `speech_gate.rs` runs webrtc-vad over the live 16 kHz stream; hands-free mode ends a recording on its silence count.
- `vad::trim_silence` strips leading silence from recordings of 20 s or more, keeping a 500 ms margin. The tail is never trimmed.

## Audio Metering

`AudioMeter` yields `AudioLevel { rms, peak, db }`; peak decays by 0.95 per update. The preview emits `audio-level`, a recording emits `recording-audio-level`.

## Transcription

The loaded backend is FluidAudio (Apple Neural Engine), whisper.cpp or Sherpa-ONNX Parakeet. Input that is not 16 kHz mono Int16 WAV is transcoded to a temporary file, and silent audio is skipped. A priority gate puts dictation ahead of background file jobs.

The engines can close a take with a word nobody said. FluidAudio decodes a long take in segments, and a last segment of at most 2 s that starts after the last sustained speech is not decoded (`tail::is_trailing_quiet`). Both FluidAudio and whisper.cpp drop a closing "Mm-hmm" or "Hmm" after a finished sentence; whisper.cpp also drops a closing "thank you" or "thanks for watching" segment its no-speech signal marks as silent.

## Post-Processing

- **Filtering** (`transcription/filter.rs`, `itn.rs`): whitespace, punctuation, spoken formatting commands and dictation cleanup.
- **Word lists** (`canonical::apply_installed_list`): dictionary replacements and canonical terms.
- **Enhancement** (optional): Ollama or an OpenAI-compatible endpoint with the chosen prompt. On failure the filtered text is used.

## Output

With live words on, the input method replaces the provisional words at the cursor. Otherwise, with auto-paste on, Thoth saves the clipboard, pastes, and restores it; a failed paste leaves the text on the clipboard.

## Audio Format

| Stage        | Sample rate | Channels | Format    |
| ------------ | ----------- | -------- | --------- |
| Device input | Variable    | Variable | Float32   |
| WAV file     | 16,000 Hz   | Mono     | Int16 PCM |

Recordings are written to `~/.thoth/Recordings/`.
