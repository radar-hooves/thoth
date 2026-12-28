//! Two-track meeting capture: the microphone and the call audio, each written to
//! its own 16 kHz mono WAV and optionally tapped live.
//!
//! The mic has its own cpal stream rather than a second `AudioRecorder`: that
//! writer drives dictation's global speech gate.

use std::path::Path;
use std::thread::JoinHandle;
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender};

use crate::audio::format::{AudioConverter, f32_to_i16};

/// Sample rate of the files and of every [`Chunk`].
pub const SAMPLE_RATE: u32 = 16_000;
const RESAMPLE_FRAMES: usize = 1024;
/// Gaps shorter than this are delivery jitter, not missing audio.
const MAX_JITTER: u64 = SAMPLE_RATE as u64 / 2;

/// Which side of the call a track holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Track {
    Me,
    Them,
}

impl Track {
    pub fn as_str(self) -> &'static str {
        match self {
            Track::Me => "me",
            Track::Them => "them",
        }
    }
}

/// A block of 16 kHz mono audio. Blocks of one track are contiguous from the
/// start of the meeting (gaps arrive as silence), so a sample count is a time.
#[derive(Debug, Clone)]
pub struct Chunk {
    pub track: Track,
    pub samples: Vec<i16>,
}

/// Where live audio goes. The channel disconnects once both tracks have ended.
pub type Tap = Sender<Chunk>;

enum Msg {
    /// When it was captured, and interleaved samples in the source's format.
    Audio(Instant, Vec<f32>),
    Stop,
}

/// What feeds one track. Dropping it ends the capture.
enum Source {
    Cpal(Option<cpal::Stream>, Sender<Msg>),
    #[cfg(target_os = "linux")]
    PwRecord(std::process::Child),
}

impl Drop for Source {
    fn drop(&mut self) {
        match self {
            Source::Cpal(stream, tx) => {
                drop(stream.take());
                let _ = tx.send(Msg::Stop);
            }
            // The reader thread sends Stop when the pipe closes.
            #[cfg(target_os = "linux")]
            Source::PwRecord(child) => {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

struct Running {
    source: Option<Source>,
    writer: Option<JoinHandle<Result<()>>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.source.take();
        if let Some(writer) = self.writer.take() {
            match writer.join() {
                Ok(Ok(())) => {}
                Ok(Err(e)) => tracing::error!("Meeting track writer failed: {e:#}"),
                Err(_) => tracing::error!("Meeting track writer panicked"),
            }
        }
    }
}

/// Both tracks of a meeting in progress. Dropping it stops them and finalises
/// the files.
pub struct Recording {
    _tracks: [Running; 2],
}

impl Recording {
    /// Record `me.wav` and `them.wav` into `dir`. Either both start or neither.
    pub fn start(device_id: Option<&str>, dir: &Path, tap: Option<Tap>) -> Result<Self> {
        let started = Instant::now();
        let them = start_system(dir, tap.clone(), started).context("call audio")?;
        let me = start_mic(device_id, dir, tap, started).context("microphone")?;
        Ok(Self {
            _tracks: [me, them],
        })
    }
}

fn start_mic(
    device_id: Option<&str>,
    dir: &Path,
    tap: Option<Tap>,
    started: Instant,
) -> Result<Running> {
    let device = crate::audio::device::get_recording_device(device_id)
        .ok_or_else(|| anyhow!("No audio input device available"))?;
    let config = device.default_input_config()?;
    start_cpal(&device, config, Track::Me, dir, tap, started)
}

fn start_cpal(
    device: &cpal::Device,
    config: cpal::SupportedStreamConfig,
    track: Track,
    dir: &Path,
    tap: Option<Tap>,
    started: Instant,
) -> Result<Running> {
    let (tx, rx) = crossbeam_channel::unbounded();
    let callback_tx = tx.clone();
    let writer = spawn_writer(
        rx,
        dir,
        track,
        config.sample_rate(),
        config.channels().into(),
        tap,
        started,
    )?;
    // shortcut: a device lost mid-meeting is only logged and its track ends;
    // reopen it when the UI can show recording state.
    let stream = device.build_input_stream(
        config.into(),
        move |data: &[f32], _: &cpal::InputCallbackInfo| {
            let _ = callback_tx.send(Msg::Audio(Instant::now(), data.to_vec()));
        },
        move |e| tracing::warn!("Meeting {} stream error: {e}", track.as_str()),
        None,
    )?;
    stream.play()?;
    Ok(Running {
        source: Some(Source::Cpal(Some(stream), tx)),
        writer: Some(writer),
    })
}

/// Core Audio process taps, which cpal's loopback needs, arrived in macOS 14.6.
#[cfg(any(target_os = "macos", test))]
fn supports_loopback(macos_version: &str) -> bool {
    let mut parts = macos_version
        .split('.')
        .map(|p| p.parse::<u32>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= (14, 6)
}

/// Loopback: an input stream on the default output device.
#[cfg(not(target_os = "linux"))]
fn start_system(dir: &Path, tap: Option<Tap>, started: Instant) -> Result<Running> {
    use cpal::traits::HostTrait;

    #[cfg(target_os = "macos")]
    if !sysinfo::System::os_version().is_some_and(|v| supports_loopback(&v)) {
        return Err(anyhow!(
            "Meetings need macOS 14.6 or later to record call audio"
        ));
    }
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| anyhow!("No audio output device available"))?;
    // cpal only taps an output-only device; on any other it would record its mic.
    #[cfg(target_os = "macos")]
    if device.supports_input() {
        return Err(anyhow!(
            "The current output device also has a microphone, so its audio cannot be \
             captured. Choose another output device."
        ));
    }
    let config = device.default_output_config()?;
    start_cpal(&device, config, Track::Them, dir, tap, started)
}

/// The default sink's monitor, as raw mono s16 on `pw-record`'s stdout.
#[cfg(target_os = "linux")]
fn start_system(dir: &Path, tap: Option<Tap>, started: Instant) -> Result<Running> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let (tx, rx) = crossbeam_channel::unbounded();
    let writer = spawn_writer(rx, dir, Track::Them, SAMPLE_RATE, 1, tap, started)?;
    let mut child = Command::new("pw-record")
        .args(["--raw", "--format", "s16", "--channels", "1", "--rate"])
        .arg(SAMPLE_RATE.to_string())
        .args(["-P", "{ stream.capture.sink = true }", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .context("Could not run pw-record (is PipeWire installed?)")?;
    let stdout = child.stdout.take();
    // From here the child is killed on every early return.
    let source = Source::PwRecord(child);
    let mut stdout = stdout.context("pw-record has no stdout")?;

    let (ready_tx, ready_rx) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        let mut buf = [0u8; 3200];
        let mut held = 0; // an odd byte carried to the next read
        loop {
            let n = match stdout.read(&mut buf[held..]) {
                Ok(0) | Err(_) => break,
                Ok(n) => held + n,
            };
            let samples = buf[..n - n % 2]
                .chunks_exact(2)
                .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
                .collect();
            let _ = ready_tx.try_send(());
            let _ = tx.send(Msg::Audio(Instant::now(), samples));
            held = n % 2;
            if held == 1 {
                buf[0] = buf[n - 1];
            }
        }
        let _ = tx.send(Msg::Stop);
    });
    let running = Running {
        source: Some(source),
        writer: Some(writer),
    };
    ready_rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .map_err(|_| anyhow!("pw-record delivered no audio"))?;
    Ok(running)
}

/// Silence to insert so that a block ends no earlier than its capture time.
/// WASAPI loopback delivers nothing while nothing plays.
fn gap(elapsed: u64, written: u64, len: u64) -> u64 {
    let gap = elapsed.saturating_sub(written + len);
    if gap > MAX_JITTER { gap } else { 0 }
}

fn spawn_writer(
    rx: Receiver<Msg>,
    dir: &Path,
    track: Track,
    rate: u32,
    channels: usize,
    tap: Option<Tap>,
    started: Instant,
) -> Result<JoinHandle<Result<()>>> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut wav = hound::WavWriter::create(dir.join(format!("{}.wav", track.as_str())), spec)?;
    // Downmixed here: AudioConverter only folds stereo.
    let mut converter = (rate != SAMPLE_RATE)
        .then(|| AudioConverter::new(rate, SAMPLE_RATE, 1, RESAMPLE_FRAMES))
        .transpose()?;

    Ok(std::thread::spawn(move || {
        let mut pending: Vec<f32> = Vec::new();
        let mut written = 0u64;
        let mut flushed = 0u64;
        let mut put = |mut samples: Vec<i16>, at: Instant| -> Result<()> {
            if samples.is_empty() {
                return Ok(());
            }
            let elapsed =
                (at.duration_since(started).as_secs_f64() * f64::from(SAMPLE_RATE)) as u64;
            let silence = gap(elapsed, written, samples.len() as u64) as usize;
            samples.splice(0..0, std::iter::repeat_n(0, silence));
            for &s in &samples {
                wav.write_sample(s)?;
            }
            written += samples.len() as u64;
            // Keeps the header valid, so a crash loses about a second at most.
            if written - flushed >= u64::from(SAMPLE_RATE) {
                wav.flush()?;
                flushed = written;
            }
            if let Some(tap) = &tap {
                let _ = tap.send(Chunk { track, samples });
            }
            Ok(())
        };
        let mut last = started;
        while let Ok(Msg::Audio(at, block)) = rx.recv() {
            last = at;
            let mono = block
                .chunks_exact(channels)
                .map(|f| f.iter().sum::<f32>() / channels as f32);
            match &mut converter {
                None => put(f32_to_i16(&mono.collect::<Vec<_>>()), at)?,
                Some(converter) => {
                    pending.extend(mono);
                    // Put once per block: a gap is measured against all of it.
                    let mut out = Vec::new();
                    while pending.len() >= RESAMPLE_FRAMES {
                        let frames: Vec<f32> = pending.drain(..RESAMPLE_FRAMES).collect();
                        out.extend(converter.process_to_i16(&frames)?);
                    }
                    put(out, at)?;
                }
            }
        }
        if let Some(converter) = &mut converter {
            put(converter.finish_to_i16(&pending)?, last)?;
        }
        wav.finalize()?;
        Ok(())
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn loopback_needs_macos_14_6() {
        assert!(!supports_loopback("14.5.1"));
        assert!(!supports_loopback("14"));
        assert!(supports_loopback("14.6"));
        assert!(supports_loopback("26.0"));
    }

    #[test]
    fn writer_downmixes_resamples_pads_and_taps() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = crossbeam_channel::unbounded();
        let (tap_tx, tap_rx) = crossbeam_channel::unbounded();
        let started = Instant::now();
        let writer = spawn_writer(
            rx,
            dir.path(),
            Track::Them,
            48_000,
            6,
            Some(tap_tx),
            started,
        )
        .unwrap();
        // One second of 5.1 audio that arrives after two seconds of nothing.
        let at = started + Duration::from_secs(3);
        tx.send(Msg::Audio(at, vec![0.5; 48_000 * 6])).unwrap();
        tx.send(Msg::Stop).unwrap();
        writer.join().unwrap().unwrap();

        let tapped: Vec<i16> = tap_rx.iter().flat_map(|c| c.samples).collect();
        let file = hound::WavReader::open(dir.path().join("them.wav")).unwrap();
        assert_eq!(file.len() as usize, tapped.len());
        let secs = tapped.len() as f64 / f64::from(SAMPLE_RATE);
        assert!((2.9..3.1).contains(&secs), "{secs}");
        assert_eq!(tapped[0], 0);
        assert!(tapped[tapped.len() - 8_000] > 16_000);
    }

    /// `cargo test meeting_capture_smoke -- --ignored --nocapture`
    #[test]
    #[ignore = "records the microphone and system audio for three seconds"]
    fn meeting_capture_smoke() {
        let dir = tempfile::tempdir().unwrap();
        let recording = Recording::start(None, dir.path(), None).unwrap();
        std::thread::sleep(Duration::from_secs(3));
        drop(recording);
        for name in ["me.wav", "them.wav"] {
            let mut wav = hound::WavReader::open(dir.path().join(name)).unwrap();
            let len = wav.len();
            let peak = wav
                .samples::<i16>()
                .map(|s| s.unwrap().unsigned_abs())
                .max();
            println!("{name}: {len} samples, peak {peak:?}");
            assert!(len > SAMPLE_RATE * 2, "{name} is short: {len}");
        }
    }
}
