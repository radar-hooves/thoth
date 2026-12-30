//! Live words: a streaming recogniser decodes while the user is still speaking
//! and the words appear at the text cursor as they arrive (macOS, through the
//! Thoth Live Words input method). Display only: the final text is the selected
//! model's pass over the saved recording.
//!
//! The capture writer thread feeds 16 kHz mono samples through a [`LiveFeed`];
//! one worker thread decodes them. The writer never waits on the worker.

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// Audio, in 16 kHz samples, that may wait for the worker before the session
/// stops taking more.
const MAX_QUEUED_SAMPLES: usize = 5 * 60 * 16_000;

/// Audio time a hypothesis must stay unchanged before it counts as settled.
const QUIET_MS: u64 = 800;

/// How often the worker retries for a recogniser, and re-checks for cancel.
const POLL: Duration = Duration::from_millis(50);

/// How an attempt to insert the final text through the input method ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Commit {
    /// The input method confirmed the insertion.
    Inserted,
    /// Nothing was inserted: no input method, no client, or it said no. The
    /// caller may insert by another route.
    Refused,
    /// No answer in time. The input method may have inserted the text already,
    /// so the caller must not insert it again.
    Unknown,
}

/// What the text cursor shows: text the model has committed to, then the
/// still-changing tail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveText {
    pub settled: String,
    pub draft: String,
}

/// One streaming decode of a recording.
pub trait LiveDecoder: Send {
    /// Feed samples, decode what is ready and return the trimmed hypothesis.
    /// `None` means the decoder failed.
    fn step(&mut self, samples: &[f32]) -> Option<String>;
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
}

impl LiveSession {
    /// Start the worker. Returns at once; the worker finds its own recogniser.
    ///
    /// The session keeps no sender: the worker ends when the capture writer
    /// drops its feed, or when the session is cancelled.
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
        std::thread::Builder::new()
            .name("live-dictation".into())
            .spawn(move || Worker::new(rx, worker_shared, source, emit).run())?;
        Ok((
            Self {
                shared: shared.clone(),
            },
            LiveFeed { tx, shared },
        ))
    }

    /// Stop without decoding further. Does not wait for the worker.
    pub fn cancel(self) {}
}

impl Drop for LiveSession {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Ordering::Relaxed);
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

    fn run(mut self) {
        (self.emit)(&self.shown);
        loop {
            if self.cancelled() {
                return;
            }
            self.ensure_decoder();
            match self.rx.recv_timeout(POLL) {
                Ok(chunk) => self.accept(chunk),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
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

/// Whether live words are switched on. The one answer, read by the pipeline
/// and the model loader. They show only through the macOS input method.
///
/// Reads config only, never a model lock: recording start is timing-sensitive.
pub fn live_words_on() -> bool {
    cfg!(target_os = "macos")
        && crate::config::get_config().is_ok_and(|c| {
            // The streaming model hears English only.
            c.transcription.live_words
                && super::language::effective(
                    &c.transcription.language,
                    c.transcription.model_id.as_deref(),
                ) == super::language::ENGLISH
        })
}

/// Where one dictation's live words go: the input method at the text cursor.
/// Holds nothing on platforms without one.
#[derive(Default)]
pub struct LiveOutput {
    #[cfg(target_os = "macos")]
    dictation: Option<crate::platform::input_method::Dictation>,
}

impl LiveOutput {
    /// Insert the final text in place of the live words.
    pub(crate) async fn commit(&self, text: &str) -> Commit {
        #[cfg(target_os = "macos")]
        if let Some(dictation) = &self.dictation {
            return dictation.commit(text).await;
        }
        let _ = text;
        Commit::Refused
    }

    /// Take the input method over; the recording has started. Never waits.
    pub fn begin(&self) {
        #[cfg(target_os = "macos")]
        if let Some(dictation) = &self.dictation {
            dictation.begin();
        }
    }
}

/// Keeps the live words off the field while the paste route writes to it.
pub struct MarksHold {
    #[cfg(target_os = "macos")]
    _hold: Option<crate::platform::input_method::Hold>,
}

pub fn hold_marks() -> MarksHold {
    MarksHold {
        #[cfg(target_os = "macos")]
        _hold: crate::platform::input_method::hold(),
    }
}

/// A running live session and where its words go.
pub struct Started {
    pub session: LiveSession,
    pub feed: LiveFeed,
    pub output: LiveOutput,
}

/// Start a live session sending its words to the text cursor.
/// `None` when live words are off.
pub fn start_if_enabled(app: &tauri::AppHandle) -> Option<Started> {
    if !live_words_on() {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let output = LiveOutput {
            dictation: crate::platform::input_method::reserve(app),
        };
        let emit: Box<dyn Fn(&LiveText) + Send> = match &output.dictation {
            Some(dictation) => Box::new(dictation.marker()),
            None => Box::new(|_| {}),
        };
        LiveSession::spawn(Box::new(super::open_streaming_decoder), emit)
            .map(|(session, feed)| Started {
                session,
                feed,
                output,
            })
            .map_err(|e| tracing::warn!("Live words worker failed to start: {e}"))
            .ok()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        None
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

    /// Hears one more word per chunk fed.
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

    fn wait_for_events(log: &Mutex<Vec<LiveText>>, n: usize) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while log.lock().len() < n && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn drafts(log: &Mutex<Vec<LiveText>>) -> Vec<String> {
        log.lock().iter().map(|t| t.draft.clone()).collect()
    }

    #[test]
    fn chunks_stream_to_live_events() {
        let (log, emit) = collector();
        let dropped = Arc::new(AtomicBool::new(false));
        let mut once = Some(Fake::boxed(&["one", "two", "three"], dropped.clone()));
        let (_session, feed) = LiveSession::spawn(Box::new(move || once.take()), emit).unwrap();
        for _ in 0..3 {
            feed.send(&[0; 160]);
        }
        wait_for_events(&log, 3);
        assert_eq!(drafts(&log), ["", "one", "one two"]);
        drop(feed);
        assert!(wait_for(&dropped), "end of input must end the worker");
    }

    #[test]
    fn audio_sent_before_the_recogniser_is_ready_is_decoded_in_order() {
        let (log, emit) = collector();
        let dropped = Arc::new(AtomicBool::new(false));
        let ready = Arc::new(AtomicBool::new(false));
        let gate = ready.clone();
        let mut decoder = Some(Fake::boxed(&["a", "b", "c"], dropped));
        let (_session, feed) = LiveSession::spawn(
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
        wait_for_events(&log, 3);
        assert_eq!(drafts(&log), ["", "a", "a b"]);
    }

    #[test]
    fn overflow_drops_further_audio() {
        let (_log, emit) = collector();
        let (_session, feed) = LiveSession::spawn(Box::new(|| None), emit).unwrap();
        feed.send(&vec![0; MAX_QUEUED_SAMPLES]);
        assert!(!feed.shared.overflowed.load(Ordering::Relaxed));
        feed.send(&[0; 160]);
        assert!(feed.shared.overflowed.load(Ordering::Relaxed));
        assert_eq!(
            feed.shared.queued.load(Ordering::Relaxed),
            MAX_QUEUED_SAMPLES
        );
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
    fn a_failing_decoder_stops_the_text_and_drains_the_queue() {
        struct Broken;
        impl LiveDecoder for Broken {
            fn step(&mut self, _: &[f32]) -> Option<String> {
                None
            }
        }
        let (log, emit) = collector();
        let mut once: Option<Box<dyn LiveDecoder>> = Some(Box::new(Broken));
        let (_session, feed) = LiveSession::spawn(Box::new(move || once.take()), emit).unwrap();
        feed.send(&[0; 160]);
        feed.send(&[0; 160]);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(drafts(&log), [""]);
        assert_eq!(feed.shared.queued.load(Ordering::Relaxed), 0);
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
