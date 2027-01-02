//! Whisper on real takes: no repetition loop on a long one, no invented
//! "Thank you" on the silence after the last word.
//!
//! Run with:
//! `THOTH_TEST_WHISPER_MODEL=/path/to/ggml-large-v3-turbo.bin \
//!  THOTH_TEST_WAVS=/path/a.wav:/path/b.wav \
//!  cargo test --test whisper_long_take -- --ignored --nocapture`

use thoth_lib::transcription::whisper::WhisperTranscriptionService;

/// Longest run of one sentence repeated back to back.
fn longest_repeat(text: &str) -> usize {
    let sentences: Vec<&str> = text
        .split_inclusive(['.', '?', '!'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let (mut best, mut run) = (usize::from(!sentences.is_empty()), 1);
    for pair in sentences.windows(2) {
        run = if pair[0].eq_ignore_ascii_case(pair[1]) {
            run + 1
        } else {
            1
        };
        best = best.max(run);
    }
    best
}

#[test]
fn longest_repeat_counts_back_to_back_sentences() {
    assert_eq!(longest_repeat("A b. A b. A b. C."), 3);
    assert_eq!(longest_repeat("A. B. A."), 1);
    assert_eq!(longest_repeat(""), 0);
}

#[test]
#[ignore = "needs THOTH_TEST_WHISPER_MODEL and THOTH_TEST_WAVS"]
fn real_takes_neither_loop_nor_thank_the_silence() {
    let model = std::env::var("THOTH_TEST_WHISPER_MODEL").expect("THOTH_TEST_WHISPER_MODEL");
    let wavs = std::env::var("THOTH_TEST_WAVS").expect("THOTH_TEST_WAVS");
    let service =
        WhisperTranscriptionService::new(std::path::Path::new(&model)).expect("model loads");
    let mut failures = Vec::new();
    for wav in wavs.split(':') {
        let text = service
            .transcribe(std::path::Path::new(wav))
            .expect("transcribes");
        let repeat = longest_repeat(&text);
        let thanks = text.trim_end().to_lowercase().ends_with("thank you.");
        let tail: String = text
            .chars()
            .rev()
            .take(120)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        println!(
            "{wav}: {} words, longest repeat {repeat}, ends in thanks {thanks}\n  …{tail}",
            text.split_whitespace().count()
        );
        if repeat > 3 || thanks {
            failures.push(wav.to_string());
        }
    }
    assert!(failures.is_empty(), "failed: {failures:?}");
}
