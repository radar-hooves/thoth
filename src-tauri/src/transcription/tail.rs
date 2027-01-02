//! The end of a take: recover words the engine dropped, and keep out words it
//! invented.
//!
//! FluidAudio sometimes ends a take early. Decoding the last few seconds on
//! their own recovers the words, so the engine decodes that clip and
//! [`splice_tail`] appends whatever the main transcript lacks. Deterministic
//! word matching, no model.
//!
//! The engines also close a take with a word nobody said. FluidAudio writes it
//! over a last segment holding only the quiet, clicks or knocks after the last
//! word ([`is_trailing_quiet`]), which is therefore not decoded. A closing hum
//! from any other audio is dropped by [`drop_closing_filler`].

#![cfg_attr(
    not(all(target_os = "macos", feature = "fluidaudio")),
    allow(dead_code)
)]

use crate::audio::speech_gate::{GATE_SAMPLE_RATE, sustained_speech_end};
use regex::Regex;
use std::sync::LazyLock;

/// Seconds of audio at the end of a take decoded on its own.
pub(crate) const TAIL_SECS: f32 = 5.0;

/// Takes at most this long (seconds) are skipped: the tail clip would be the
/// whole take and decode identically.
pub(crate) const TAIL_MIN_TOTAL_SECS: f32 = TAIL_SECS + 1.0;

/// Quantile of the frame levels that stands for a take's speech level.
const SPEECH_QUANTILE: f32 = 0.90;

/// Frame length (seconds) for the end-of-take level check.
const LEVEL_FRAME_SECS: f32 = 0.05;

/// Seconds at the end of the take whose level decides whether it ends in speech.
const END_WINDOW_SECS: f32 = 1.0;

/// The end window's median level must reach this fraction of the take's
/// speech level (90th percentile). Measured on 1,491 takes: splices onto a
/// ratio below 0.22 were invented endings; real recoveries sat at 0.31 or more.
const END_MIN_REL: f32 = 0.30;

/// Consecutive 30 ms voice-detector frames that count as a spoken word. The
/// detector reads a burst about two frames longer than it is: a 0.1 s click
/// reads as 5 or 6, a 0.2 s word as 10 or 11.
const SUSTAINED_FRAMES: u32 = 8;

/// A longer last segment is decoded whatever the detector says, which can miss
/// quiet speech: over 591 takes, every word invented on a segment without
/// speech came from one of at most 1.8 s, and a 6 s one held 14 real words.
const QUIET_MAX_SECS: f32 = 2.0;

/// True when `samples[begin..]`, the end of a take, is short and starts after
/// the take's last sustained speech.
pub(crate) fn is_trailing_quiet(samples: &[f32], begin: usize, rate: u32) -> bool {
    rate == GATE_SAMPLE_RATE
        && (samples.len() - begin) as f32 <= QUIET_MAX_SECS * rate as f32
        && sustained_speech_end(samples, SUSTAINED_FRAMES).is_some_and(|end| end <= begin)
}

/// Longest segment (words) written over a quiet ending that is still treated
/// as invented: the stock closers ("Thank you.") are this short, and a longer
/// segment is more likely real speech the detector missed.
const INVENTED_MAX_WORDS: usize = 4;

/// True when a segment starting at `begin` is a closing phrase invented over
/// quiet: [`is_trailing_quiet`], or a few words over an ending of any length
/// that starts after the last sustained speech or is far quieter than the
/// take's speech. A long ending of many words stays.
pub(crate) fn is_invented_ending(samples: &[f32], begin: usize, rate: u32, text: &str) -> bool {
    is_trailing_quiet(samples, begin, rate)
        || (text.split_whitespace().count() <= INVENTED_MAX_WORDS
            && (is_far_quieter_than_speech(samples, begin, rate)
                || (rate == GATE_SAMPLE_RATE
                    && sustained_speech_end(samples, SUSTAINED_FRAMES)
                        .is_some_and(|end| end <= begin))))
}

/// True when the speech level of `samples[begin..]` is below [`END_MIN_REL`]
/// of the whole take's. Catches an ending of low-level noise (movement,
/// keyboard) that the voice detector reads as speech. An empty or
/// sub-frame range is not quiet.
fn is_far_quieter_than_speech(samples: &[f32], begin: usize, rate: u32) -> bool {
    let Some(rest) = samples.get(begin..) else {
        return false;
    };
    let rest = frame_rms(rest, rate);
    !rest.is_empty()
        && percentile(&rest, SPEECH_QUANTILE)
            < percentile(&frame_rms(samples, rate), SPEECH_QUANTILE) * END_MIN_REL
}

/// A closing hum after a finished sentence. Nobody dictates these on purpose,
/// unlike "yeah" or "thank you", which are never dropped for their text.
static CLOSING_FILLER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)([.!?])\s+(?:mm(?:[- ]?(?:hm+|mm+))?|mhm|hmm+)[.!?]?\s*$")
        .expect("valid regex")
});

/// Remove a lone closing hum. A take that is only that word is kept whole.
pub(crate) fn drop_closing_filler(text: &str) -> String {
    CLOSING_FILLER.replace(text, "$1").into_owned()
}

/// RMS of each whole 50 ms frame of `samples`.
fn frame_rms(samples: &[f32], rate: u32) -> Vec<f32> {
    let frame = ((LEVEL_FRAME_SECS * rate as f32) as usize).max(1);
    samples
        .chunks_exact(frame)
        .map(|f| (f.iter().map(|s| s * s).sum::<f32>() / frame as f32).sqrt())
        .collect()
}

/// The `q` quantile of `v`, which must not be empty.
fn percentile(v: &[f32], q: f32) -> f32 {
    let mut v = v.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() as f32 * q) as usize).min(v.len() - 1)]
}

/// True when the last second of the take carries speech-level audio.
///
/// The decoder invents words ("the first time", "Thank you") on a silent or
/// near-silent ending, so a tail clip is only trusted when the take itself
/// ends in speech. Level alone cannot tell speech from steady noise.
pub(crate) fn ends_in_speech(samples: &[f32], rate: u32) -> bool {
    let rms = frame_rms(samples, rate);
    let end_frames = (END_WINDOW_SECS / LEVEL_FRAME_SECS) as usize;
    if rms.len() < end_frames * 2 {
        return false;
    }
    let speech = percentile(&rms, SPEECH_QUANTILE);
    let level = percentile(&rms[rms.len() - end_frames..], 0.50);
    level >= speech * END_MIN_REL
}

/// True when `stem` (at least four letters) is a strict prefix of `word`.
fn is_stem(stem: &str, word: &str) -> bool {
    stem.chars().count() >= 4 && word.len() > stem.len() && word.starts_with(stem)
}

/// A whitespace token with its comparison form and byte range.
struct Word {
    norm: String,
    start: usize,
    end: usize,
}

fn words(text: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut start = None;
    let mut push = |s: usize, e: usize| {
        let norm: String = text[s..e]
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        if !norm.is_empty() {
            out.push(Word {
                norm,
                start: s,
                end: e,
            });
        }
    };
    for (i, c) in text.char_indices() {
        if c.is_whitespace() {
            if let Some(s) = start.take() {
                push(s, i);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        push(s, text.len());
    }
    out
}

/// Append to `main` the words at the end of `tail` that `main` lacks.
///
/// `tail` is the transcript of the last seconds of the same take. The words
/// are aligned where `tail` repeats the end of `main` (two or more words, or
/// one long word that occurs once in `tail`); what follows that overlap is
/// appended. When `tail` ends where `main` ends, has no overlap with the end of
/// `main`, or the overlap is ambiguous, `main` is returned unchanged.
pub(crate) fn splice_tail(main: &str, tail: &str) -> String {
    let main = main.trim_end();
    let mw = words(main);
    let tw = words(tail);
    if mw.is_empty() || tw.is_empty() {
        return main.to_string();
    }

    // Longest L such that the last L words of main equal tail[e-L..e].
    let mut best_len = 0;
    let mut ends: Vec<usize> = Vec::new();
    let mut stems: Vec<usize> = Vec::new();
    for e in 1..=tw.len() {
        let max_l = e.min(mw.len());
        let mut l = 0;
        while l < max_l && mw[mw.len() - 1 - l].norm == tw[e - 1 - l].norm {
            l += 1;
        }
        // The engine can end main mid-word ("everyone" for "everyone's"):
        // let main's last word match a longer tail word it prefixes.
        if l == 0 && is_stem(&mw[mw.len() - 1].norm, &tw[e - 1].norm) {
            l = 1;
            let max_l = e.min(mw.len());
            while l < max_l && mw[mw.len() - 1 - l].norm == tw[e - 1 - l].norm {
                l += 1;
            }
            stems.push(e);
        }
        if l == 0 {
            continue;
        }
        if l > best_len {
            best_len = l;
            ends.clear();
        }
        if l == best_len {
            ends.push(e);
        }
    }
    let anchored = best_len >= 2
        || (best_len == 1 && {
            let w = &mw[mw.len() - 1].norm;
            w.chars().count() >= 5
                && tw.iter().filter(|t| t.norm.starts_with(w.as_str())).count() == 1
        });
    if !anchored || ends.contains(&tw.len()) {
        return main.to_string();
    }
    // Several equally good alignments: take the one that appends least.
    let e = *ends.last().unwrap_or(&tw.len());
    // A stem match replaces main's cut-off last word with the tail's whole one.
    let (extra_from, head_to) = if stems.contains(&e) {
        (e - 1, mw[mw.len() - 1].start)
    } else {
        (e, mw[mw.len() - 1].end)
    };
    let extra = &tail[tw[extra_from].start..tw[tw.len() - 1].end];
    let head = main[..head_to].trim_end();
    let head = if stems.contains(&e) {
        head
    } else {
        head.trim_end_matches(['.', '?', '!', ',', ';', ':'])
    };
    format!("{head} {extra}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_dropped_tail() {
        assert_eq!(
            splice_tail(
                "Check with the orchestrator who's",
                "orchestrator who's currently on the job as well."
            ),
            "Check with the orchestrator who's currently on the job as well."
        );
    }

    #[test]
    fn strips_main_terminal_punctuation_at_the_seam() {
        assert_eq!(
            splice_tail(
                "We ship it on Friday.",
                "ship it on Friday afternoon, I think."
            ),
            "We ship it on Friday afternoon, I think."
        );
    }

    #[test]
    fn unchanged_when_tail_ends_where_main_ends() {
        let main = "We ship it on Friday.";
        assert_eq!(splice_tail(main, "ship it on Friday."), main);
        assert_eq!(splice_tail(main, "So we ship it on friday"), main);
    }

    #[test]
    fn unchanged_without_overlap_or_when_main_has_more() {
        let main = "We ship it on Friday.";
        assert_eq!(splice_tail(main, "something else entirely here"), main);
        assert_eq!(splice_tail(main, "Thank you."), main);
        assert_eq!(splice_tail(main, ""), main);
    }

    #[test]
    fn single_short_word_is_not_an_anchor() {
        let main = "We went to the shop";
        assert_eq!(splice_tail(main, "the dog barked loudly"), main);
    }

    #[test]
    fn single_long_word_anchors_when_unique() {
        assert_eq!(
            splice_tail("Ask the orchestrator", "orchestrator is busy now"),
            "Ask the orchestrator is busy now"
        );
    }

    #[test]
    fn never_duplicates_overlap() {
        assert_eq!(splice_tail("a b c d e f", "d e f g h"), "a b c d e f g h");
    }

    #[test]
    fn cut_off_last_word_is_replaced_by_the_whole_one() {
        assert_eq!(
            splice_tail("and on it goes. Everyone", "on it goes. Everyone's got a"),
            "and on it goes. Everyone's got a"
        );
    }

    fn tone(secs: f32, amp: f32) -> Vec<f32> {
        (0..(16_000.0 * secs) as usize)
            .map(|i| amp * ((i as f32) * 0.3).sin())
            .collect()
    }

    #[test]
    fn take_ending_in_speech_passes_the_guard() {
        let mut take = tone(4.0, 0.2);
        take.extend(tone(2.0, 0.002));
        take.extend(tone(4.0, 0.2));
        assert!(ends_in_speech(&take, 16_000));
    }

    #[test]
    fn take_ending_in_silence_fails_the_guard() {
        let mut take = tone(8.0, 0.2);
        take.extend(tone(3.0, 0.002));
        assert!(!ends_in_speech(&take, 16_000));
    }

    #[test]
    fn closing_hum_is_dropped_after_a_finished_sentence() {
        for hum in ["Mm-hmm.", "Mm hmm.", "Mm-mm.", "Mm.", "Hmm.", "mhm"] {
            assert_eq!(
                drop_closing_filler(&format!("Send it today. {hum}")),
                "Send it today.",
                "{hum}"
            );
        }
    }

    #[test]
    fn a_lone_hum_or_a_spoken_word_is_kept() {
        for text in [
            "Mm-hmm.",
            "The gap is 5 mm.",
            "I said, mm.",
            "It is done. Yeah.",
            "It is done. Thank you.",
        ] {
            assert_eq!(drop_closing_filler(text), text);
        }
    }

    /// A buzz with the harmonics of a voice, which the detector reads as speech.
    fn voice(secs: f32) -> Vec<f32> {
        (0..(16_000.0 * secs) as usize)
            .map(|i| {
                let t = i as f32 / 16_000.0 * std::f32::consts::TAU * 140.0;
                (1..20)
                    .map(|k| (t * k as f32).sin() / k as f32)
                    .sum::<f32>()
                    * 0.1
            })
            .collect()
    }

    fn quiet(secs: f32) -> Vec<f32> {
        vec![0.0; (16_000.0 * secs) as usize]
    }

    /// A decaying 0.1 s burst of noise.
    fn click() -> Vec<f32> {
        let mut seed = 1u32;
        (0..1_600)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 16) as f32 / 32_768.0 - 1.0;
                noise * 0.5 * (-(i as f32) / 320.0).exp()
            })
            .collect()
    }

    /// Whether what follows one second of speech and half a second of quiet is
    /// trailing quiet.
    fn after_speech_is_quiet(rest: &[Vec<f32>]) -> bool {
        let head = [voice(1.0), quiet(0.5)].concat();
        let take = [head.clone(), rest.concat()].concat();
        is_trailing_quiet(&take, head.len(), 16_000)
    }

    #[test]
    fn quiet_and_clicks_after_the_last_word_are_trailing_quiet() {
        assert!(after_speech_is_quiet(&[quiet(0.5)]));
        assert!(after_speech_is_quiet(&[quiet(0.2), click(), quiet(0.7)]));
        let three = [click(), quiet(0.3), click(), quiet(0.3), click()];
        assert!(after_speech_is_quiet(&three));
    }

    #[test]
    fn a_short_word_after_a_pause_is_not_trailing_quiet() {
        assert!(!after_speech_is_quiet(&[
            quiet(0.2),
            voice(0.2),
            quiet(0.7)
        ]));
    }

    #[test]
    fn a_long_ending_or_a_take_without_speech_is_decoded() {
        assert!(!after_speech_is_quiet(&[quiet(3.0)]));
        assert!(!is_trailing_quiet(&quiet(1.5), 8_000, 16_000));
    }

    #[test]
    fn a_short_phrase_over_a_long_quiet_ending_is_invented() {
        let head = [voice(1.0), quiet(0.5)].concat();
        let take = [head.clone(), quiet(4.0), click(), quiet(4.0)].concat();
        assert!(!is_trailing_quiet(&take, head.len(), 16_000));
        assert!(is_invented_ending(&take, head.len(), 16_000, "Thank you."));
    }

    /// `secs` of back-to-back clicks at 5% amplitude: about 5% of the voice
    /// helper's level, and the kind of noise the detector may read as speech.
    fn low_noise(secs: f32) -> Vec<f32> {
        let clicks = (secs * 10.0) as usize;
        (0..clicks)
            .flat_map(|_| click())
            .map(|s| s * 0.05)
            .collect()
    }

    /// Three seconds of speech, a pause, then a long quiet ending whose last
    /// `tail` is appended; returns the take and where the ending begins.
    fn long_take_with_ending(tail: Vec<f32>) -> (Vec<f32>, usize) {
        let head = [voice(3.0), quiet(0.5)].concat();
        let take = [head.clone(), quiet(10.0), tail].concat();
        (take, head.len())
    }

    #[test]
    fn a_short_phrase_over_quiet_ending_in_low_noise_is_invented() {
        let (take, begin) = long_take_with_ending(low_noise(2.0));
        // The detector reads the noise as sustained speech, so only the level
        // check can catch this ending.
        assert!(sustained_speech_end(&take, SUSTAINED_FRAMES).is_some_and(|end| end > begin));
        assert!(is_far_quieter_than_speech(&take, begin, 16_000));
        assert!(is_invented_ending(&take, begin, 16_000, "Thank you."));
    }

    #[test]
    fn a_short_phrase_over_voice_at_normal_level_is_kept() {
        let (take, begin) = long_take_with_ending(voice(2.0));
        assert!(!is_far_quieter_than_speech(&take, begin, 16_000));
        assert!(!is_invented_ending(&take, begin, 16_000, "Thank you."));
    }

    #[test]
    fn a_long_segment_over_quiet_ending_in_low_noise_is_kept() {
        let (take, begin) = long_take_with_ending(low_noise(2.0));
        let text = "one two three four five six seven eight nine ten eleven";
        assert!(!is_invented_ending(&take, begin, 16_000, text));
    }

    #[test]
    fn an_empty_or_sub_frame_range_is_not_far_quieter() {
        let (take, _) = long_take_with_ending(quiet(1.0));
        assert!(!is_far_quieter_than_speech(&take, take.len(), 16_000));
        assert!(!is_far_quieter_than_speech(&take, take.len() - 100, 16_000));
        assert!(!is_far_quieter_than_speech(&take, take.len() + 1, 16_000));
    }

    #[test]
    fn a_long_segment_over_a_long_quiet_ending_is_kept() {
        let head = [voice(1.0), quiet(0.5)].concat();
        let take = [head.clone(), quiet(8.0)].concat();
        let text = "one two three four five six seven eight nine ten eleven";
        assert!(!is_invented_ending(&take, head.len(), 16_000, text));
    }

    #[test]
    fn a_short_phrase_starting_before_the_last_speech_is_kept() {
        let take = [voice(1.0), quiet(0.5), voice(1.0), quiet(8.0)].concat();
        assert!(!is_invented_ending(&take, 16_000, 16_000, "Thank you."));
    }

    #[test]
    fn empty_main_stays_empty() {
        assert_eq!(splice_tail("", "hello there"), "");
    }
}
