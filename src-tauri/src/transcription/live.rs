//! Live dictation: a streaming recogniser decodes while the user is still
//! speaking and the indicator shows the words as they arrive.
//!
//! The capture writer thread feeds 16 kHz mono samples through a [`LiveFeed`];
//! one worker thread decodes them. The writer never waits on the worker.

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

/// Audio, in 16 kHz samples, that may wait for the worker before the session
/// gives up and the dictation falls back to the saved WAV.
const MAX_QUEUED_SAMPLES: usize = 5 * 60 * 16_000;

/// Audio time a hypothesis must stay unchanged before it counts as settled.
const QUIET_MS: u64 = 800;

/// How often the worker retries for a recogniser, and re-checks for cancel.
const POLL: Duration = Duration::from_millis(50);

/// Event carrying the live text to the recording indicator.
pub const LIVE_TEXT_EVENT: &str = "recording-live-text";

/// What the indicator shows: text the model has committed to, then the
/// still-changing tail.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LiveText {
    pub settled: String,
    pub draft: String,
}

/// One streaming decode of a recording.
pub trait LiveDecoder: Send {
    /// Feed samples, decode what is ready and return the trimmed hypothesis.
    /// `None` means the decoder failed.
    fn step(&mut self, samples: &[f32]) -> Option<String>;
    /// Mark the end of input, decode the rest and return the trimmed final.
    fn finish(&mut self) -> Option<String>;
}

/// Tries to open a decoder without blocking; `None` while no recogniser is ready.
pub type DecoderSource = Box<dyn FnMut() -> Option<Box<dyn LiveDecoder>> + Send>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settle {
    pub settled: String,
    pub draft: String,
    pub hypothesis: String,
    pub grew_at_ms: u64,
    pub settled_at_ms: u64,
}

/// Fold one hypothesis into the settled/draft split.
///
/// A hypothesis that still extends the settled text updates the draft; one that
/// stays unchanged for `quiet_ms` of audio is promoted to settled.
pub fn settle(prev: Settle, heard: &str, audio_ms: u64, quiet_ms: u64) -> Settle {
    let consistent = heard.starts_with(&prev.settled);
    if heard != prev.hypothesis {
        let draft = if consistent {
            heard[prev.settled.len()..].to_string()
        } else {
            prev.draft.clone()
        };
        return Settle {
            draft,
            hypothesis: heard.to_string(),
            grew_at_ms: audio_ms,
            ..prev
        };
    }
    if consistent && !prev.draft.is_empty() && audio_ms - prev.grew_at_ms >= quiet_ms {
        return Settle {
            settled: heard.to_string(),
            draft: String::new(),
            settled_at_ms: prev.grew_at_ms,
            ..prev
        };
    }
    prev
}

/// The text a dictation uses once input has ended, or `None` to fall back to
/// the whole-file transcription.
pub fn choose_final(failed: bool, overflowed: bool, heard: &str, state: &Settle) -> Option<String> {
    if failed || overflowed {
        return None;
    }
    if heard.starts_with(&state.settled) {
        Some(heard.to_string())
    } else if !state.settled.is_empty() {
        Some(format!("{}{}", state.settled, state.draft))
    } else {
        Some(heard.to_string())
    }
}

struct Shared {
    queued: AtomicUsize,
    overflowed: AtomicBool,
    cancelled: AtomicBool,
}

/// Cheap handle the capture writer uses to hand samples to the worker.
#[derive(Clone)]
pub struct LiveFeed {
    tx: Sender<Vec<i16>>,
    shared: Arc<Shared>,
}

impl LiveFeed {
    /// Queue samples. Never blocks; past the cap the session is marked
    /// overflowed and the samples are dropped.
    pub fn send(&self, samples: &[i16]) {
        if self.shared.overflowed.load(Ordering::Relaxed) {
            return;
        }
        let queued = self
            .shared
            .queued
            .fetch_add(samples.len(), Ordering::Relaxed);
        if queued + samples.len() > MAX_QUEUED_SAMPLES {
            self.shared.overflowed.store(true, Ordering::Relaxed);
            self.shared
                .queued
                .fetch_sub(samples.len(), Ordering::Relaxed);
            return;
        }
        if self.tx.send(samples.to_vec()).is_err() {
            self.shared
                .queued
                .fetch_sub(samples.len(), Ordering::Relaxed);
        }
    }
}

/// A running live decode. Dropping it cancels the worker.
pub struct LiveSession {
    shared: Arc<Shared>,
    handle: Option<JoinHandle<Option<String>>>,
}

impl LiveSession {
    /// Start the worker. Returns at once; the worker finds its own recogniser.
    ///
    /// The session keeps no sender: the worker sees end of input when the
    /// capture writer drops its feed.
    pub fn spawn(
        source: DecoderSource,
        emit: impl Fn(&LiveText) + Send + 'static,
    ) -> std::io::Result<(Self, LiveFeed)> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let shared = Arc::new(Shared {
            queued: AtomicUsize::new(0),
            overflowed: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
        });
        let worker_shared = shared.clone();
        let handle = std::thread::Builder::new()
            .name("live-dictation".into())
            .spawn(move || Worker::new(rx, worker_shared, source, emit).run())?;
        Ok((
            Self {
                shared: shared.clone(),
                handle: Some(handle),
            },
            LiveFeed { tx, shared },
        ))
    }

    /// Wait for the worker to drain the queue and return the final text, or
    /// `None` when the dictation must use the saved WAV instead.
    ///
    /// Call after the capture writer has stopped, so no feed is left sending.
    pub fn finish(mut self) -> Option<String> {
        self.handle.take()?.join().ok().flatten()
    }

    /// Stop without decoding further. Does not wait for the worker.
    pub fn cancel(self) {}
}

impl Drop for LiveSession {
    fn drop(&mut self) {
        if self.handle.is_some() {
            self.shared.cancelled.store(true, Ordering::Relaxed);
        }
    }
}

struct Worker<E: Fn(&LiveText)> {
    rx: Receiver<Vec<i16>>,
    shared: Arc<Shared>,
    source: DecoderSource,
    emit: E,
    decoder: Option<Box<dyn LiveDecoder>>,
    pending: Vec<Vec<i16>>,
    state: Settle,
    shown: LiveText,
    fed_samples: u64,
    failed: bool,
}

impl<E: Fn(&LiveText)> Worker<E> {
    fn new(rx: Receiver<Vec<i16>>, shared: Arc<Shared>, source: DecoderSource, emit: E) -> Self {
        Self {
            rx,
            shared,
            source,
            emit,
            decoder: None,
            pending: Vec::new(),
            state: Settle::default(),
            shown: LiveText::default(),
            fed_samples: 0,
            failed: false,
        }
    }

    fn cancelled(&self) -> bool {
        self.shared.cancelled.load(Ordering::Relaxed)
    }

    fn run(mut self) -> Option<String> {
        (self.emit)(&self.shown);
        loop {
            if self.cancelled() {
                return None;
            }
            self.ensure_decoder();
            match self.rx.recv_timeout(POLL) {
                Ok(chunk) => self.accept(chunk),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        self.ensure_decoder();
        if self.cancelled() {
            return None;
        }
        let decoder = self.decoder.as_mut()?;
        let heard = if self.failed { None } else { decoder.finish() };
        let heard = heard?;
        let overflowed = self.shared.overflowed.load(Ordering::Relaxed);
        choose_final(self.failed, overflowed, &heard, &self.state)
    }

    fn ensure_decoder(&mut self) {
        if self.decoder.is_some() {
            return;
        }
        self.decoder = (self.source)();
        if self.decoder.is_some() {
            for chunk in std::mem::take(&mut self.pending) {
                if self.cancelled() {
                    return;
                }
                self.decode(&chunk);
            }
        }
    }

    fn accept(&mut self, chunk: Vec<i16>) {
        if self.decoder.is_some() {
            self.decode(&chunk);
        } else {
            self.pending.push(chunk);
        }
    }

    fn decode(&mut self, chunk: &[i16]) {
        let queued_len = chunk.len();
        if !self.failed {
            let samples: Vec<f32> = chunk.iter().map(|&s| f32::from(s) / 32768.0).collect();
            let heard = self.decoder.as_mut().and_then(|d| d.step(&samples));
            self.fed_samples += queued_len as u64;
            match heard {
                Some(heard) => self.update(&heard),
                None => self.failed = true,
            }
        }
        self.shared.queued.fetch_sub(queued_len, Ordering::Relaxed);
    }

    fn update(&mut self, heard: &str) {
        let audio_ms = self.fed_samples * 1000 / 16_000;
        let next = settle(self.state.clone(), heard, audio_ms, QUIET_MS);
        if next.settled.len() > self.state.settled.len() {
            tracing::debug!(
                audio_ms,
                settled_at_ms = next.settled_at_ms,
                settled_chars = next.settled.chars().count(),
                "live text settled"
            );
        }
        self.state = next;
        let text = LiveText {
            settled: self.state.settled.clone(),
            draft: self.state.draft.clone(),
        };
        if text != self.shown {
            (self.emit)(&text);
            self.shown = text;
        }
    }
}

/// Start a live session for the selected streaming model, emitting its text to
/// the recording indicator. `None` when the selected model does not stream.
pub fn start_for_selected_model(app: tauri::AppHandle) -> Option<(LiveSession, LiveFeed)> {
    if !super::manifest::selected_model_streams() {
        return None;
    }
    let emit = move |text: &LiveText| emit_to_indicator(&app, text);
    LiveSession::spawn(Box::new(super::open_streaming_decoder), emit)
        .map_err(|e| tracing::warn!("Live dictation worker failed to start: {e}"))
        .ok()
}

fn emit_to_indicator(app: &tauri::AppHandle, text: &LiveText) {
    use tauri::{Emitter, Manager};
    let sent = app
        .get_webview_window("recording-indicator")
        .is_some_and(|w| w.emit(LIVE_TEXT_EVENT, text).is_ok());
    if !sent {
        let _ = app.emit(LIVE_TEXT_EVENT, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;
    use std::sync::atomic::AtomicBool;

    fn fold(steps: &[(&str, u64)]) -> Settle {
        steps.iter().fold(Settle::default(), |s, (heard, ms)| {
            settle(s, heard, *ms, QUIET_MS)
        })
    }

    #[test]
    fn growth_extends_the_draft() {
        let s = fold(&[("hello", 100), ("hello world", 300)]);
        assert_eq!(s.settled, "");
        assert_eq!(s.draft, "hello world");
        assert_eq!(s.grew_at_ms, 300);
    }

    #[test]
    fn a_quiet_hypothesis_settles() {
        let s = fold(&[("hello world", 300), ("hello world", 1099)]);
        assert_eq!(s.settled, "");
        let s = settle(s, "hello world", 1100, QUIET_MS);
        assert_eq!(s.settled, "hello world");
        assert_eq!(s.draft, "");
        assert_eq!(s.settled_at_ms, 300);
    }

    #[test]
    fn growth_after_settling_drafts_only_the_new_words() {
        let s = fold(&[
            ("hello", 100),
            ("hello", 1000),
            ("hello there friend", 1200),
        ]);
        assert_eq!(s.settled, "hello");
        assert_eq!(s.draft, " there friend");
    }

    #[test]
    fn divergence_keeps_the_settled_text_and_the_old_draft() {
        let s = fold(&[("hello", 100), ("hello", 1000), ("yellow", 1200)]);
        assert_eq!(s.settled, "hello");
        assert_eq!(s.draft, "");
        assert_eq!(s.hypothesis, "yellow");
    }

    #[test]
    fn nothing_settles_without_a_draft() {
        let s = fold(&[("", 100), ("", 5000)]);
        assert_eq!(
            s,
            Settle {
                grew_at_ms: 0,
                ..Settle::default()
            }
        );
    }

    #[test]
    fn final_prefers_the_heard_text_when_it_extends_the_settled() {
        let st = fold(&[("hello", 100), ("hello", 1000)]);
        assert_eq!(
            choose_final(false, false, "hello world", &st).as_deref(),
            Some("hello world")
        );
    }

    #[test]
    fn final_keeps_settled_text_when_the_final_diverges() {
        let st = fold(&[("hello", 100), ("hello", 1000), ("hello wide", 1200)]);
        assert_eq!(
            choose_final(false, false, "yellow world", &st).as_deref(),
            Some("hello wide")
        );
    }

    #[test]
    fn final_uses_the_heard_text_when_nothing_settled() {
        assert_eq!(
            choose_final(false, false, "yellow", &Settle::default()).as_deref(),
            Some("yellow")
        );
    }

    #[test]
    fn failure_and_overflow_have_no_final() {
        let st = Settle::default();
        assert_eq!(choose_final(true, false, "a", &st), None);
        assert_eq!(choose_final(false, true, "a", &st), None);
    }

    /// Hears one more word per chunk fed; the final adds a closing word.
    struct Fake {
        words: Vec<&'static str>,
        steps: usize,
        delay: Duration,
        dropped: Arc<AtomicBool>,
    }

    impl Fake {
        fn boxed(words: &[&'static str], dropped: Arc<AtomicBool>) -> Box<dyn LiveDecoder> {
            Box::new(Self {
                words: words.to_vec(),
                steps: 0,
                delay: Duration::ZERO,
                dropped,
            })
        }
    }

    impl LiveDecoder for Fake {
        fn step(&mut self, _samples: &[f32]) -> Option<String> {
            std::thread::sleep(self.delay);
            self.steps += 1;
            Some(self.words[..self.steps.min(self.words.len() - 1)].join(" "))
        }
        fn finish(&mut self) -> Option<String> {
            Some(self.words.join(" "))
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    fn collector() -> (
        Arc<Mutex<Vec<LiveText>>>,
        impl Fn(&LiveText) + Send + 'static,
    ) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let sink = log.clone();
        (log, move |t: &LiveText| sink.lock().push(t.clone()))
    }

    fn wait_for(flag: &AtomicBool) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !flag.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        flag.load(Ordering::SeqCst)
    }

    #[test]
    fn chunks_stream_to_live_events_then_the_final() {
        let (log, emit) = collector();
        let dropped = Arc::new(AtomicBool::new(false));
        let d = dropped.clone();
        let mut once = Some(Fake::boxed(&["one", "two", "three"], d));
        let (session, feed) = LiveSession::spawn(Box::new(move || once.take()), emit).unwrap();
        for _ in 0..3 {
            feed.send(&[0; 160]);
        }
        drop(feed);
        assert_eq!(session.finish().as_deref(), Some("one two three"));
        let drafts: Vec<String> = log.lock().iter().map(|t| t.draft.clone()).collect();
        assert_eq!(drafts, ["", "one", "one two"]);
    }

    #[test]
    fn audio_sent_before_the_recogniser_is_ready_is_decoded_in_order() {
        let (log, emit) = collector();
        let dropped = Arc::new(AtomicBool::new(false));
        let ready = Arc::new(AtomicBool::new(false));
        let gate = ready.clone();
        let mut decoder = Some(Fake::boxed(&["a", "b", "c"], dropped));
        let (session, feed) = LiveSession::spawn(
            Box::new(move || {
                if gate.load(Ordering::SeqCst) {
                    decoder.take()
                } else {
                    None
                }
            }),
            emit,
        )
        .unwrap();
        feed.send(&[0; 160]);
        feed.send(&[0; 160]);
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(log.lock().len(), 1, "only the empty start event so far");
        ready.store(true, Ordering::SeqCst);
        drop(feed);
        assert_eq!(session.finish().as_deref(), Some("a b c"));
        let drafts: Vec<String> = log.lock().iter().map(|t| t.draft.clone()).collect();
        assert_eq!(drafts, ["", "a", "a b"]);
    }

    #[test]
    fn overflow_has_no_final() {
        let (_log, emit) = collector();
        let dropped = Arc::new(AtomicBool::new(false));
        let mut once = Some(Fake::boxed(&["x", "y"], dropped));
        let (session, feed) = LiveSession::spawn(Box::new(move || once.take()), emit).unwrap();
        feed.send(&[0; 160]);
        feed.send(&vec![0; MAX_QUEUED_SAMPLES]);
        drop(feed);
        assert_eq!(session.finish(), None);
    }

    #[test]
    fn cancel_stops_the_worker() {
        let (_log, emit) = collector();
        let dropped = Arc::new(AtomicBool::new(false));
        let mut once = Some(Fake::boxed(&["x", "y"], dropped.clone()));
        let (session, feed) = LiveSession::spawn(Box::new(move || once.take()), emit).unwrap();
        feed.send(&[0; 160]);
        std::thread::sleep(Duration::from_millis(100));
        session.cancel();
        assert!(
            wait_for(&dropped),
            "the worker must exit and drop its decoder"
        );
        feed.send(&[0; 160]);
    }

    #[test]
    fn finish_before_a_recogniser_is_ready_has_no_final() {
        let (_log, emit) = collector();
        let (session, feed) = LiveSession::spawn(Box::new(|| None), emit).unwrap();
        feed.send(&[0; 160]);
        drop(feed);
        assert_eq!(session.finish(), None);
    }

    #[test]
    fn a_failing_decoder_has_no_final() {
        struct Broken;
        impl LiveDecoder for Broken {
            fn step(&mut self, _: &[f32]) -> Option<String> {
                None
            }
            fn finish(&mut self) -> Option<String> {
                Some("late".into())
            }
        }
        let (_log, emit) = collector();
        let mut once: Option<Box<dyn LiveDecoder>> = Some(Box::new(Broken));
        let (session, feed) = LiveSession::spawn(Box::new(move || once.take()), emit).unwrap();
        feed.send(&[0; 160]);
        drop(feed);
        assert_eq!(session.finish(), None);
    }

    /// The capture writer must never wait on the worker, however slow it is.
    #[test]
    fn the_feed_never_blocks_on_a_slow_worker() {
        let (_log, emit) = collector();
        let dropped = Arc::new(AtomicBool::new(false));
        let slow = Box::new(Fake {
            words: vec!["a", "b"],
            steps: 0,
            delay: Duration::from_millis(200),
            dropped,
        });
        let mut once: Option<Box<dyn LiveDecoder>> = Some(slow);
        let (session, feed) = LiveSession::spawn(Box::new(move || once.take()), emit).unwrap();
        let started = std::time::Instant::now();
        for _ in 0..100 {
            feed.send(&[0; 160]);
        }
        assert!(started.elapsed() < Duration::from_millis(100));
        session.cancel();
    }
}
