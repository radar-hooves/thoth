//! Streaming transcription using a Sherpa-ONNX online transducer.
//!
//! Serves the live words session (see `live`); it never produces final text.
//!
//! Requires the `parakeet` Cargo feature.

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

    pub fn open_stream(&self) -> SherpaDecoder {
        SherpaDecoder {
            stream: self.recognizer.create_stream(),
            recognizer: self.recognizer.clone(),
        }
    }
}

/// One recording's stream on a shared recogniser.
///
/// Decodes run off the gate: this recogniser is its own model, so a decode here
/// neither waits for nor delays the final pass.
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
}

impl LiveDecoder for SherpaDecoder {
    fn step(&mut self, samples: &[f32]) -> Option<String> {
        self.accept(samples);
        self.text()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_model_is_an_error() {
        assert!(TranscriptionService::new(Path::new("/nonexistent/path")).is_err());
    }
}
