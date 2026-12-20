//! Streaming transcription using a Sherpa-ONNX online transducer.
//!
//! Serves the dictation live session (see `live`) and, through `transcribe`,
//! file jobs and the dictation fallback.
//!
//! Requires the `parakeet` Cargo feature.

use super::gate::{Priority, gate};
use super::live::LiveDecoder;
use anyhow::{Result, anyhow};
use sherpa_onnx::{
    OnlineModelConfig, OnlineRecognizer, OnlineRecognizerConfig, OnlineStream,
    OnlineTransducerModelConfig,
};
use std::path::Path;
use std::sync::Arc;

const SAMPLE_RATE: i32 = 16_000;

pub struct TranscriptionService {
    recognizer: Arc<OnlineRecognizer>,
}

impl TranscriptionService {
    pub fn new(model_dir: &Path) -> Result<Self> {
        let file = |name: &str| -> Result<String> {
            let path = model_dir.join(name);
            if !path.exists() {
                return Err(anyhow!("Required model file not found: {}", path.display()));
            }
            Ok(path.to_string_lossy().to_string())
        };

        tracing::info!("Loading streaming model from {}", model_dir.display());

        let mut config = OnlineRecognizerConfig::default();
        config.feat_config.sample_rate = SAMPLE_RATE;
        config.feat_config.feature_dim = 80;
        config.model_config = OnlineModelConfig {
            transducer: OnlineTransducerModelConfig {
                encoder: Some(file("encoder.int8.onnx")?),
                decoder: Some(file("decoder.int8.onnx")?),
                joiner: Some(file("joiner.int8.onnx")?),
            },
            tokens: Some(file("tokens.txt")?),
            num_threads: 4,
            provider: Some("cpu".into()),
            ..Default::default()
        };
        config.decoding_method = Some("greedy_search".into());
        config.enable_endpoint = false;

        let recognizer = OnlineRecognizer::create(&config)
            .ok_or_else(|| anyhow!("Failed to create streaming recognizer"))?;
        tracing::info!("Streaming model loaded");
        Ok(Self {
            recognizer: Arc::new(recognizer),
        })
    }

    /// Transcribe a 16 kHz mono WAV as one streaming pass.
    pub fn transcribe(&mut self, audio_path: &Path) -> Result<String> {
        let (samples, sample_rate) = crate::audio::wav::read_mono_f32(audio_path)?;
        if sample_rate != SAMPLE_RATE as u32 {
            tracing::warn!("Audio sample rate is {sample_rate}Hz, expected 16000Hz");
        }
        let mut decoder = self.open_stream();
        // The caller already holds the gate permit.
        decoder.accept(&samples);
        decoder.finish_text()
    }

    pub fn open_stream(&self) -> SherpaDecoder {
        SherpaDecoder {
            stream: self.recognizer.create_stream(),
            recognizer: self.recognizer.clone(),
        }
    }
}

/// One recording's stream on a shared recogniser.
///
/// Every decode runs under an Interactive gate permit, taken per batch, so it
/// never overlaps another decode on the model and a previous dictation's
/// fallback is not held up for the length of this recording.
pub struct SherpaDecoder {
    // Declared first so the stream drops before the recogniser it belongs to.
    stream: OnlineStream,
    recognizer: Arc<OnlineRecognizer>,
}

impl SherpaDecoder {
    fn accept(&mut self, samples: &[f32]) {
        self.stream.accept_waveform(SAMPLE_RATE, samples);
        self.drain();
    }

    fn drain(&self) {
        while self.recognizer.is_ready(&self.stream) {
            self.recognizer.decode(&self.stream);
        }
    }

    fn text(&self) -> Option<String> {
        self.recognizer
            .get_result(&self.stream)
            .map(|r| r.text.trim().to_string())
    }

    fn finish_text(&mut self) -> Result<String> {
        self.stream.input_finished();
        self.drain();
        self.text()
            .ok_or_else(|| anyhow!("Streaming recogniser returned no result"))
    }
}

impl LiveDecoder for SherpaDecoder {
    fn step(&mut self, samples: &[f32]) -> Option<String> {
        let _permit = gate().acquire(Priority::Interactive);
        self.accept(samples);
        self.text()
    }

    fn finish(&mut self) -> Option<String> {
        let _permit = gate().acquire(Priority::Interactive);
        self.finish_text().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcription::live::{LiveSession, LiveText};
    use std::time::{Duration, Instant};

    /// Process CPU time (user + system, ms) and peak RSS (MB) so far.
    #[cfg(unix)]
    fn usage() -> (f64, f64) {
        // SAFETY: getrusage fills the zeroed struct it is given.
        let ru = unsafe {
            let mut ru = std::mem::zeroed::<libc::rusage>();
            libc::getrusage(libc::RUSAGE_SELF, &mut ru);
            ru
        };
        let ms = |t: libc::timeval| t.tv_sec as f64 * 1000.0 + t.tv_usec as f64 / 1000.0;
        // ru_maxrss is bytes on macOS and kilobytes elsewhere.
        let rss_unit = if cfg!(target_os = "macos") {
            1024.0 * 1024.0
        } else {
            1024.0
        };
        (
            ms(ru.ru_utime) + ms(ru.ru_stime),
            ru.ru_maxrss as f64 / rss_unit,
        )
    }

    #[cfg(not(unix))]
    fn usage() -> (f64, f64) {
        (0.0, 0.0)
    }

    #[test]
    fn missing_model_is_an_error() {
        assert!(TranscriptionService::new(Path::new("/nonexistent/path")).is_err());
    }

    /// Real-time run of the live session against a real model.
    ///
    /// `cargo test --lib live_bench -- --ignored --nocapture` with
    /// THOTH_STREAMING_MODEL_DIR, THOTH_STREAMING_WAV and THOTH_STREAMING_OUT.
    #[test]
    #[ignore]
    fn live_bench() {
        let dir = std::env::var("THOTH_STREAMING_MODEL_DIR").expect("THOTH_STREAMING_MODEL_DIR");
        let wav = std::env::var("THOTH_STREAMING_WAV").expect("THOTH_STREAMING_WAV");
        let out = std::env::var("THOTH_STREAMING_OUT").expect("THOTH_STREAMING_OUT");

        let load_started = Instant::now();
        let mut service = TranscriptionService::new(Path::new(&dir)).unwrap();
        let load_ms = load_started.elapsed().as_millis();
        let (_, rss_after_load) = usage();
        let batch = service.transcribe(Path::new(&wav)).unwrap();

        let (samples, _) = crate::audio::wav::read_mono_f32(Path::new(&wav)).unwrap();
        let pcm: Vec<i16> = samples
            .iter()
            .map(|s| (s * 32768.0).round() as i16)
            .collect();

        let first_words: Arc<parking_lot::Mutex<Option<(Instant, usize)>>> =
            Arc::new(parking_lot::Mutex::new(None));
        let fed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sink = (first_words.clone(), fed.clone());
        let emit = move |t: &LiveText| {
            if !(t.settled.is_empty() && t.draft.is_empty()) {
                let mut slot = sink.0.lock();
                if slot.is_none() {
                    *slot = Some((
                        Instant::now(),
                        sink.1.load(std::sync::atomic::Ordering::SeqCst),
                    ));
                }
            }
        };

        let mut decoder = Some(Box::new(service.open_stream()) as Box<dyn LiveDecoder>);
        let (session, feed) = LiveSession::spawn(Box::new(move || decoder.take()), emit).unwrap();

        let frame = 160;
        let (cpu_before, _) = usage();
        let start = Instant::now();
        for (i, chunk) in pcm.chunks(frame).enumerate() {
            let due = start + Duration::from_millis(10 * i as u64);
            if let Some(wait) = due.checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
            feed.send(chunk);
            fed.store(
                (i * frame + chunk.len()) / 16,
                std::sync::atomic::Ordering::SeqCst,
            );
        }
        let last_fed = Instant::now();
        drop(feed);
        let live = session.finish().expect("live session produced a final");
        let released = last_fed.elapsed();
        let (cpu_after, peak_rss) = usage();
        let span = start.elapsed();

        let (first_at, audio_ms) = first_words.lock().expect("no live text appeared");
        assert!(
            first_at < last_fed,
            "words must appear before the last frame is fed"
        );
        assert_eq!(live, batch, "live final must equal the whole-file final");

        std::fs::write(&out, &live).unwrap();
        let cpu_ms = cpu_after - cpu_before;
        // peak_rss_mb spans the load and whole-file pass too; only
        // peak_rss_mb_after_load predates them, so the streaming phase's own
        // growth shows as the difference.
        println!(
            "{{\"load_ms\":{load_ms},\"first_text_wall_ms\":{},\"first_text_audio_ms\":{audio_ms},\"audio_ms\":{},\"release_ms\":{:.1},\"cpu_ms_streaming\":{cpu_ms:.0},\"cpu_cores_streaming\":{:.2},\"peak_rss_mb_after_load\":{rss_after_load:.0},\"peak_rss_mb\":{peak_rss:.0},\"chars\":{}}}",
            first_at.duration_since(start).as_millis(),
            pcm.len() / 16,
            released.as_secs_f64() * 1000.0,
            cpu_ms / (span.as_secs_f64() * 1000.0),
            live.chars().count(),
        );
    }
}
