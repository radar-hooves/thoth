//! Live transcript: cut each track at pauses, transcribe, store and announce.
//!
//! Two threads, so a slow model only grows the queue between them: the cutter
//! keeps up with capture, the transcriber works through the backlog, and both
//! run to the end of the queue after the meeting stops.

use std::collections::VecDeque;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use serde::Serialize;

use super::{Chunk, SAMPLE_RATE, Segment, Track, store};
use crate::audio::speech_gate::{GateConfig, SpeechGate};
use crate::database::connection;

const RATE: u64 = SAMPLE_RATE as u64;
/// 30 ms, the gate's frame.
const FRAME: usize = 480;
/// Audio kept from before the gate opened.
const PRE_ROLL: usize = 8 * FRAME;
/// Silence, after the gate closes, that ends a line. With the gate's own 450 ms
/// this rides out the pauses inside a sentence.
const PAUSE: usize = RATE as usize;
/// A segment this long ends at the next gap, so the transcript keeps moving.
const LONG: usize = (RATE * 12) as usize;
// shortcut: cut mid-word after 20 s without a pause; cut at the quietest recent
// frame if split words show up.
const MAX_LEN: usize = (RATE * 20) as usize / FRAME * FRAME;
/// The gate stays open 15 frames after speech, so this is about 200 ms of it.
const MIN_VOICED: usize = 22;
/// A track this far behind the other is delivering nothing (WASAPI loopback
/// while nothing plays), not merely late.
const STALL: u64 = RATE * 3;
/// How far apart, in seconds, a line and its echo can be.
const ECHO_SLACK: f64 = 1.5;

/// A stretch of speech on one track. Times are samples from meeting start.
struct Utterance {
    track: Track,
    start: u64,
    end: u64,
    samples: Vec<i16>,
}

struct Open {
    start: u64,
    samples: Vec<i16>,
    voiced: usize,
    quiet: usize,
}

struct Cutter {
    track: Track,
    gate: SpeechGate,
    pending: Vec<i16>,
    pos: u64,
    pre: VecDeque<i16>,
    open: Option<Open>,
}

impl Cutter {
    fn new(track: Track) -> Self {
        Self {
            track,
            gate: SpeechGate::new(GateConfig::default()),
            pending: Vec::new(),
            pos: 0,
            pre: VecDeque::new(),
            open: None,
        }
    }

    fn push(&mut self, samples: &[i16], out: &mut Vec<Utterance>) {
        self.pending.extend_from_slice(samples);
        let whole = self.pending.len() / FRAME * FRAME;
        let frames: Vec<i16> = self.pending.drain(..whole).collect();
        for frame in frames.chunks_exact(FRAME) {
            self.frame(frame, out);
        }
    }

    fn frame(&mut self, frame: &[i16], out: &mut Vec<Utterance>) {
        let pcm: Vec<f32> = frame.iter().map(|&s| f32::from(s) / 32768.0).collect();
        self.gate.push(&pcm);
        let speaking = self.gate.is_speaking();
        let at = self.pos;
        self.pos += FRAME as u64;

        let open = match &mut self.open {
            Some(open) => open,
            None if speaking => self.open.insert(Open {
                start: at - self.pre.len() as u64,
                samples: self.pre.drain(..).collect(),
                voiced: 0,
                quiet: 0,
            }),
            None => {
                self.pre.extend(frame);
                let excess = self.pre.len().saturating_sub(PRE_ROLL);
                self.pre.drain(..excess);
                return;
            }
        };
        open.samples.extend_from_slice(frame);
        if speaking {
            open.voiced += 1;
            open.quiet = 0;
        } else {
            open.quiet += FRAME;
        }
        let len = open.samples.len();
        if len >= MAX_LEN || (!speaking && (open.quiet >= PAUSE || len >= LONG)) {
            self.close(out);
        }
    }

    fn close(&mut self, out: &mut Vec<Utterance>) {
        if let Some(open) = self.open.take()
            && open.voiced >= MIN_VOICED
        {
            out.push(Utterance {
                track: self.track,
                start: open.start,
                end: open.start + (open.samples.len() - open.quiet) as u64,
                samples: open.samples,
            });
        }
    }
}

/// Cuts both tracks, holding each mic utterance back until every call utterance
/// that could be its source has been emitted ahead of it.
struct Splitter {
    me: Cutter,
    them: Cutter,
    held: VecDeque<Utterance>,
}

impl Splitter {
    fn new() -> Self {
        Self {
            me: Cutter::new(Track::Me),
            them: Cutter::new(Track::Them),
            held: VecDeque::new(),
        }
    }

    fn push(&mut self, chunk: &Chunk) -> Vec<Utterance> {
        let (this, other) = match chunk.track {
            Track::Me => (&mut self.me, &mut self.them),
            Track::Them => (&mut self.them, &mut self.me),
        };
        let mut cut = Vec::new();
        this.push(&chunk.samples, &mut cut);
        let stalled = this.pos > other.pos + STALL;
        if stalled {
            other.close(&mut cut);
        }

        // Where the earliest call utterance still to come can start.
        let mut done = self.them.open.as_ref().map_or(self.them.pos, |o| o.start);
        if self.me.pos > self.them.pos + STALL {
            done = done.max(self.me.pos - STALL);
        }
        self.release(cut, done)
    }

    fn release(&mut self, cut: Vec<Utterance>, done: u64) -> Vec<Utterance> {
        let mut out = Vec::new();
        for u in cut {
            match u.track {
                Track::Me => self.held.push_back(u),
                Track::Them => out.push(u),
            }
        }
        let slack = (ECHO_SLACK * RATE as f64) as u64;
        while let Some(u) = self.held.pop_front() {
            if u.end.saturating_add(slack) > done {
                self.held.push_front(u);
                break;
            }
            out.push(u);
        }
        out
    }

    fn finish(mut self) -> Vec<Utterance> {
        let mut cut = Vec::new();
        self.them.close(&mut cut);
        self.me.close(&mut cut);
        self.release(cut, u64::MAX)
    }
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether a mic line is the speakers being picked up: most of its words are in
/// the call lines spoken around the same time.
// shortcut: lines under three words are always kept, so a short echo shows
// twice rather than the user's own "yes" vanishing.
fn is_echo(me: &Segment, them: &[Segment]) -> bool {
    let mine = words(&me.text);
    let mut heard: Vec<String> = them
        .iter()
        .filter(|t| t.start <= me.end + ECHO_SLACK && t.end + ECHO_SLACK >= me.start)
        .flat_map(|t| words(&t.text))
        .collect();
    let repeated = mine
        .iter()
        .filter(|w| {
            let found = heard.iter().position(|h| h == *w);
            found.map(|i| heard.swap_remove(i)).is_some()
        })
        .count();
    // A longer line tolerates more misheard words.
    let needed = if mine.len() < 5 { 7 } else { 6 };
    mine.len() >= 3 && repeated * 10 >= mine.len() * needed
}

/// Drop Whisper's stage directions (`*mimics*`) and dialogue dash.
fn clean(text: &str) -> String {
    let parts: Vec<&str> = text.split('*').collect();
    // An unpaired asterisk was said, or is part of a word.
    let spoken = if parts.len() % 2 == 1 {
        parts.into_iter().step_by(2).collect()
    } else {
        text.to_string()
    };
    let spoken = spoken.split_whitespace().collect::<Vec<_>>().join(" ");
    spoken.strip_prefix("- ").unwrap_or(&spoken).to_string()
}

/// What Whisper writes for noise that holds no words.
// shortcut: also drops a line that really was only "Thank you"; use the model's
// no-speech probability if the transcription API ever exposes it.
fn is_phantom(text: &str) -> bool {
    text.split(['.', '!', '?'])
        .map(|sentence| words(sentence).join(" "))
        .filter(|sentence| !sentence.is_empty())
        .all(|sentence| {
            matches!(
                sentence.as_str(),
                "you" | "thank you" | "thank you for watching" | "thanks for watching"
            )
        })
}

fn transcribe(samples: &[i16]) -> anyhow::Result<String> {
    let file = tempfile::Builder::new()
        .prefix("thoth_meeting_")
        .suffix(".wav")
        .tempfile()?;
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut wav = hound::WavWriter::create(file.path(), spec)?;
    for &s in samples {
        wav.write_sample(s)?;
    }
    wav.finalize()?;

    let raw = crate::transcription::transcribe_file_with_priority(
        file.path().to_string_lossy().into_owned(),
        crate::transcription::Priority::Background,
    )?;
    // The user's filters and dictionary, minus what only makes sense when
    // dictating.
    let mut config = crate::pipeline::effective_pipeline_config()?;
    config.voice_formatting_commands = false;
    config.dictation_cleanup = false;
    crate::pipeline::apply_text_post_processing(raw, &config).map_err(anyhow::Error::msg)
}

/// Never drops an utterance silently: a line that cannot be transcribed is
/// marked, and its audio is still in the track's file.
fn transcribe_or_mark(samples: &[i16]) -> String {
    for attempt in 1..=3 {
        match transcribe(samples) {
            Ok(text) => return text.trim().to_string(),
            Err(e) => tracing::warn!("Meeting transcription attempt {attempt} failed: {e:#}"),
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    "[could not transcribe]".into()
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SegmentEvent<'a> {
    meeting_id: &'a str,
    #[serde(flatten)]
    segment: &'a Segment,
}

static PENDING: parking_lot::Mutex<Vec<String>> = parking_lot::Mutex::new(Vec::new());

/// Meetings still being transcribed.
pub fn pending() -> Vec<String> {
    PENDING.lock().clone()
}

struct Pending(String);

impl Drop for Pending {
    fn drop(&mut self) {
        PENDING.lock().retain(|id| *id != self.0);
    }
}

/// Work through `rx` until capture ends. Emits `meeting-segment` per line and
/// `meeting-transcribed` (the meeting id) once the backlog is done.
// shortcut: quitting the app drops the backlog's lines (not its audio);
// re-transcribe from the WAV files if that matters.
pub fn spawn(meeting_id: String, rx: Receiver<Chunk>) {
    let (tx, utterances) = crossbeam_channel::unbounded();
    std::thread::spawn(move || cut(rx, tx));
    PENDING.lock().push(meeting_id.clone());
    std::thread::spawn(move || {
        // Dropped on every way out, so a meeting is never left "transcribing".
        let _pending = Pending(meeting_id.clone());
        let mut them: Vec<Segment> = Vec::new();
        for u in utterances {
            // Deleted while the backlog was still being worked through.
            if connection().is_ok_and(|c| matches!(store::get(&c, &meeting_id), Ok(None))) {
                return;
            }
            let segment = Segment {
                track: u.track,
                start: u.start as f64 / RATE as f64,
                end: u.end as f64 / RATE as f64,
                text: clean(&transcribe_or_mark(&u.samples)),
            };
            if is_phantom(&segment.text) {
                continue;
            }
            match segment.track {
                Track::Them => them.push(segment.clone()),
                Track::Me if is_echo(&segment, &them) => continue,
                Track::Me => {}
            }
            let saved = connection().map_err(|e| e.to_string()).and_then(|c| {
                store::add_segment(&c, &meeting_id, &segment).map_err(|e| e.to_string())
            });
            if let Err(e) = saved {
                tracing::error!("Failed to save a meeting line: {e}");
            }
            crate::app_handle::emit(
                "meeting-segment",
                SegmentEvent {
                    meeting_id: &meeting_id,
                    segment: &segment,
                },
            );
        }
        drop(_pending);
        crate::app_handle::emit("meeting-transcribed", &meeting_id);
    });
}

/// The gates live here: the WebRTC detector cannot move between threads.
fn cut(rx: Receiver<Chunk>, tx: Sender<Utterance>) {
    let mut splitter = Splitter::new();
    for chunk in rx {
        for u in splitter.push(&chunk) {
            let _ = tx.send(u);
        }
    }
    for u in splitter.finish() {
        let _ = tx.send(u);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech() -> Vec<i16> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/speech_no_custom_terms.wav");
        let mut wav = hound::WavReader::open(path).unwrap();
        wav.samples::<i16>().map(Result::unwrap).collect()
    }

    fn silence(secs: u64) -> Vec<i16> {
        vec![0; (secs * RATE) as usize]
    }

    fn feed(splitter: &mut Splitter, track: Track, samples: &[i16]) -> Vec<Utterance> {
        samples
            .chunks(1000)
            .flat_map(|c| {
                splitter.push(&Chunk {
                    track,
                    samples: c.to_vec(),
                })
            })
            .collect()
    }

    #[test]
    fn cuts_at_pauses_ignores_silence_and_keeps_times() {
        let mut splitter = Splitter::new();
        let audio = [silence(2), speech(), silence(3), speech()].concat();
        let mut got = feed(&mut splitter, Track::Them, &audio);
        got.extend(splitter.finish());
        assert!(got.len() >= 2, "{}", got.len());
        let first = got[0].start as f64 / RATE as f64;
        assert!((1.5..3.0).contains(&first), "{first}");
        assert!(got.iter().all(|u| u.samples.len() <= MAX_LEN));
        assert!(got.windows(2).all(|w| w[0].end <= w[1].start));

        let mut splitter = Splitter::new();
        assert!(feed(&mut splitter, Track::Me, &silence(30)).is_empty());
        assert!(splitter.finish().is_empty());
    }

    #[test]
    fn speech_without_a_pause_is_cut_at_the_limit() {
        let mut splitter = Splitter::new();
        let audio = speech().repeat((2 * MAX_LEN) / speech().len() + 1);
        let mut got = feed(&mut splitter, Track::Them, &audio);
        got.extend(splitter.finish());
        assert!(got.len() >= 2);
        assert!(got.iter().all(|u| u.samples.len() <= MAX_LEN));
    }

    #[test]
    fn mic_lines_wait_for_the_call_track() {
        let audio = [speech(), silence(3)].concat();
        let mut splitter = Splitter::new();
        // Mic ahead by less than a stall: held until the call track is cut.
        let head = &audio[..audio.len().min(STALL as usize)];
        assert!(feed(&mut splitter, Track::Me, head).is_empty());
        let mut got = feed(&mut splitter, Track::Me, &audio[head.len()..]);
        got.extend(feed(&mut splitter, Track::Them, &audio));
        got.extend(feed(&mut splitter, Track::Them, &silence(3)));
        got.extend(splitter.finish());
        let first_me = got.iter().position(|u| u.track == Track::Me).unwrap();
        assert!(got[..first_me].iter().any(|u| u.track == Track::Them));
    }

    #[test]
    fn a_silent_call_track_does_not_hold_mic_lines() {
        let mut splitter = Splitter::new();
        let audio = [speech(), silence(8)].concat();
        assert!(!feed(&mut splitter, Track::Me, &audio).is_empty());
    }

    #[test]
    fn drops_only_mic_lines_that_repeat_the_call() {
        let line = |track, start: f64, text: &str| Segment {
            track,
            start,
            end: start + 3.0,
            text: text.into(),
        };
        let them = [line(
            Track::Them,
            10.0,
            "Shall we ship the release on Friday?",
        )];
        let echo = line(Track::Me, 10.4, "shall we ship the release friday");
        assert!(is_echo(&echo, &them));
        let reply = line(Track::Me, 12.0, "I would rather wait until Monday");
        assert!(!is_echo(&reply, &them));
        let later = line(Track::Me, 40.0, "shall we ship the release on Friday");
        assert!(!is_echo(&later, &them));
        assert!(!is_echo(&line(Track::Me, 10.0, "Friday?"), &them));
    }

    #[test]
    fn strips_what_nobody_said() {
        assert_eq!(clean("*mimics* That sounds odd."), "That sounds odd.");
        assert_eq!(
            clean("- A release can - by itself."),
            "A release can - by itself."
        );
        assert_eq!(clean("2 * 3 is six"), "2 * 3 is six");
        assert_eq!(clean("*coughs*"), "");
    }

    #[test]
    fn drops_what_whisper_makes_of_noise() {
        assert!(is_phantom(""));
        assert!(is_phantom("Thank you."));
        assert!(is_phantom(" you"));
        assert!(is_phantom("Thank you. Thank you!"));
        assert!(!is_phantom("Thank you for joining."));
        assert!(!is_phantom("Can you?"));
    }

    #[test]
    fn a_misheard_echo_is_still_an_echo() {
        let line = |track, text: &str| Segment {
            track,
            start: 28.0,
            end: 36.0,
            text: text.into(),
        };
        let them = [line(
            Track::Them,
            "Copy, paste, resize, reschedule. Never again!",
        )];
        let echo = line(Track::Me, "Copy pastry size reschedule. Never again.");
        assert!(is_echo(&echo, &them));
    }

    #[test]
    fn a_breath_does_not_split_a_line() {
        let gap = vec![0; (RATE * 9 / 10) as usize];
        let mut splitter = Splitter::new();
        let clip = &speech()[..(RATE * 3) as usize];
        let audio = [clip, &gap, clip, &silence(3)].concat();
        let mut got = feed(&mut splitter, Track::Them, &audio);
        got.extend(splitter.finish());
        assert_eq!(got.len(), 1);
    }

    /// The worst-case wait for a dictation behind one meeting chunk:
    /// `cargo test meeting_chunk_timing -- --ignored --nocapture`
    #[test]
    #[ignore = "loads the configured transcription model"]
    fn meeting_chunk_timing() {
        let audio: Vec<i16> = speech().into_iter().cycle().take(MAX_LEN).collect();
        for _ in 0..2 {
            let started = std::time::Instant::now();
            let text = transcribe(&audio).unwrap();
            println!("20 s chunk: {:?}: {text}", started.elapsed());
        }
    }
}
