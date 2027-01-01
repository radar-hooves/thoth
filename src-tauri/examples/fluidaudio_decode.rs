//! Run the real FluidAudio decode path over WAV files, without the app or a
//! microphone: one JSON line per file with its transcript and decode time.
//!
//! The engine writes temporary files beside each WAV, so point it at copies.
//!
//! Usage:
//!   cargo run --release --example fluidaudio_decode -- <audio.wav>...

#[cfg(all(target_os = "macos", feature = "fluidaudio"))]
fn main() -> anyhow::Result<()> {
    use std::path::Path;

    let service = thoth_lib::transcription::fluidaudio::TranscriptionService::new()?;
    for path in std::env::args().skip(1) {
        let start = std::time::Instant::now();
        let text = service.transcribe(Path::new(&path))?;
        println!(
            "{}",
            serde_json::json!({
                "path": path,
                "text": text,
                "ms": start.elapsed().as_secs_f64() * 1000.0,
            })
        );
    }
    Ok(())
}

#[cfg(not(all(target_os = "macos", feature = "fluidaudio")))]
fn main() {
    eprintln!("Needs macOS and the fluidaudio feature.");
    std::process::exit(2);
}
