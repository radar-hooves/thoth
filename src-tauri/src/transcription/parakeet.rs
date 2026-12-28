//! Parakeet TDT transcription using Sherpa-ONNX
//!
//! Uses the Parakeet V3 NeMo Transducer model for high-quality
//! offline speech recognition.
//!
//! Requires the `parakeet` Cargo feature to be enabled.

use anyhow::{Result, anyhow};
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig};
use std::path::Path;

/// Transcription service using Parakeet TDT model
pub struct TranscriptionService {
    recognizer: OfflineRecognizer,
}

impl TranscriptionService {
    /// Create a new transcription service with models from the given directory
    ///
    /// Expects the following files in the model directory:
    /// - `encoder.int8.onnx`
    /// - `decoder.int8.onnx`
    /// - `joiner.int8.onnx`
    /// - `tokens.txt`
    pub fn new(model_dir: &Path) -> Result<Self> {
        if !model_dir.exists() {
            return Err(anyhow!(
                "Model directory does not exist: {}",
                model_dir.display()
            ));
        }

        // Each model family has its own file layout, so the files name the family.
        let has = |name: &str| model_dir.join(name).exists();
        let required: &[&str] = if has("encoder_model.ort") {
            &[
                "encoder_model.ort",
                "decoder_model_merged.ort",
                "tokens.txt",
            ]
        } else if has("model.int8.onnx") {
            &["model.int8.onnx", "tokens.txt"]
        } else if has("encoder.int8.onnx") && !has("joiner.int8.onnx") {
            &["encoder.int8.onnx", "decoder.int8.onnx", "tokens.txt"]
        } else {
            &[
                "encoder.int8.onnx",
                "decoder.int8.onnx",
                "joiner.int8.onnx",
                "tokens.txt",
            ]
        };
        for name in required {
            if !has(name) {
                return Err(anyhow!(
                    "Required model file not found: {}",
                    model_dir.join(name).display()
                ));
            }
        }

        tracing::info!("Loading Sherpa-ONNX model from {}", model_dir.display());

        let file = |name: &str| Some(model_dir.join(name).to_string_lossy().to_string());
        let num_threads = num_cpus::get().min(8) as i32;

        let build_config = |provider: Option<String>| {
            let mut config = OfflineRecognizerConfig::default();
            let model = &mut config.model_config;
            match required[0] {
                // Moonshine
                "encoder_model.ort" => {
                    model.moonshine.encoder = file("encoder_model.ort");
                    model.moonshine.merged_decoder = file("decoder_model_merged.ort");
                }
                // NeMo CTC
                "model.int8.onnx" => model.nemo_ctc.model = file("model.int8.onnx"),
                // Canary has no joiner and no language detection: pinned to English.
                _ if required.len() == 3 => {
                    model.canary.encoder = file("encoder.int8.onnx");
                    model.canary.decoder = file("decoder.int8.onnx");
                    model.canary.src_lang = Some("en".into());
                    model.canary.tgt_lang = Some("en".into());
                    model.canary.use_pnc = true;
                }
                // NeMo transducer (Parakeet)
                _ => {
                    model.transducer = OfflineTransducerModelConfig {
                        encoder: file("encoder.int8.onnx"),
                        decoder: file("decoder.int8.onnx"),
                        joiner: file("joiner.int8.onnx"),
                    };
                    model.model_type = Some("nemo_transducer".into());
                }
            }
            model.tokens = file("tokens.txt");
            model.num_threads = num_threads;
            model.debug = false;
            model.provider = provider;
            config.decoding_method = Some("greedy_search".into());
            config
        };

        // Try CoreML on macOS for GPU acceleration, fall back to CPU if it fails.
        // OfflineRecognizer::create returns Option — None means init failed.
        #[cfg(target_os = "macos")]
        let recognizer = {
            tracing::info!("Attempting CoreML provider for GPU acceleration");
            match OfflineRecognizer::create(&build_config(Some("coreml".into()))) {
                Some(r) => {
                    tracing::info!("CoreML provider initialised successfully");
                    r
                }
                None => {
                    tracing::warn!("CoreML provider failed, falling back to CPU");
                    OfflineRecognizer::create(&build_config(Some("cpu".into()))).ok_or_else(
                        || anyhow!("Failed to create Parakeet recognizer with CPU provider"),
                    )?
                }
            }
        };

        // Linux/Windows: with the `parakeet-cuda` feature, try the CUDA execution
        // provider (NVIDIA GPU) first and fall back to CPU. Without it, CPU only.
        // Note: onnxruntime silently falls back to CPU if the CUDA EP/libs aren't
        // present, so confirm real GPU use via `nvidia-smi` during a transcription.
        #[cfg(all(not(target_os = "macos"), feature = "parakeet-cuda"))]
        let recognizer = {
            tracing::info!("Attempting CUDA provider for GPU acceleration");
            match OfflineRecognizer::create(&build_config(Some("cuda".into()))) {
                Some(r) => {
                    tracing::info!("CUDA provider initialised (verify GPU use with nvidia-smi)");
                    r
                }
                None => {
                    tracing::warn!("CUDA provider failed, falling back to CPU");
                    OfflineRecognizer::create(&build_config(Some("cpu".into())))
                        .ok_or_else(|| anyhow!("Failed to create Parakeet recognizer with CPU"))?
                }
            }
        };

        #[cfg(all(not(target_os = "macos"), not(feature = "parakeet-cuda")))]
        let recognizer = {
            tracing::info!("Using CPU provider");
            OfflineRecognizer::create(&build_config(Some("cpu".into())))
                .ok_or_else(|| anyhow!("Failed to create Parakeet recognizer"))?
        };

        tracing::info!("Parakeet model loaded successfully");
        Ok(Self { recognizer })
    }

    /// Transcribe audio from a WAV file
    ///
    /// The file should be 16kHz mono WAV. Returns the transcribed text.
    pub fn transcribe(&mut self, audio_path: &Path) -> Result<String> {
        let (samples, sample_rate) = crate::audio::wav::read_mono_f32(audio_path)?;

        tracing::info!(
            "Loaded audio: {} samples at {}Hz ({:.2}s), path: {}",
            samples.len(),
            sample_rate,
            samples.len() as f32 / sample_rate as f32,
            audio_path.display()
        );

        // Check audio levels for debugging
        let max_level = samples.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt();
        tracing::info!(
            "Audio levels - max: {:.4}, RMS: {:.4} (dB: {:.1})",
            max_level,
            rms,
            20.0 * (rms + 1e-10).log10()
        );

        if max_level < 0.001 {
            tracing::warn!(
                "Audio appears to be silent or extremely quiet (max level: {})",
                max_level
            );
        }

        if sample_rate != 16000 {
            tracing::warn!(
                "Audio sample rate is {}Hz, expected 16000Hz. Results may be affected.",
                sample_rate
            );
        }

        // Trim leading silence and pad with silence so the model can initialise
        // before the first word and finalise after the last.
        let samples = crate::audio::wav::trim_and_pad(&samples, sample_rate);

        let start = std::time::Instant::now();
        let text = self.transcribe_samples(&samples);
        let duration = start.elapsed();

        let audio_duration = samples.len() as f32 / sample_rate as f32;
        let rtf = duration.as_secs_f32() / audio_duration;

        tracing::info!(
            "Transcribed {:.2}s audio in {:.2}s (RTF: {:.3})",
            audio_duration,
            duration.as_secs_f32(),
            rtf
        );

        tracing::info!("Transcription result: {} chars", text.len());

        Ok(text)
    }

    /// Transcribe audio samples directly
    ///
    /// Samples should be 16kHz f32 mono audio.
    pub fn transcribe_samples(&mut self, samples: &[f32]) -> String {
        let stream = self.recognizer.create_stream();
        stream.accept_waveform(16000, samples);
        self.recognizer.decode(&stream);
        stream.get_result().map(|r| r.text).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Loads each downloaded model and transcribes its bundled sample.
    /// `THOTH_ASR_DIR=<unpacked archives> cargo test ... -- --ignored --nocapture`
    #[test]
    #[ignore = "needs downloaded models"]
    fn every_unpacked_model_transcribes_its_sample() {
        let root = std::env::var("THOTH_ASR_DIR").expect("THOTH_ASR_DIR");
        for entry in std::fs::read_dir(root).unwrap() {
            let dir = entry.unwrap().path();
            let wav = ["test_wavs/0.wav", "test_wavs/en.wav"]
                .iter()
                .map(|name| dir.join(name))
                .find(|path| path.exists())
                .expect("sample wav");
            let loading = std::time::Instant::now();
            let mut service = TranscriptionService::new(&dir).unwrap();
            let loaded = loading.elapsed();
            let (samples, rate) = crate::audio::wav::read_mono_f32(&wav).unwrap();
            let started = std::time::Instant::now();
            let text = service.transcribe(&wav).unwrap();
            println!(
                "{}: load {loaded:.1?}, {:.1}s audio in {:.2?}: {text}",
                dir.file_name().unwrap().to_string_lossy(),
                samples.len() as f32 / rate as f32,
                started.elapsed(),
            );
            assert!(!text.trim().is_empty());
        }
    }

    #[test]
    fn test_service_creation_missing_model() {
        let result = TranscriptionService::new(Path::new("/nonexistent/path"));
        assert!(result.is_err());
    }

    // Integration test - only runs if model is downloaded
}
