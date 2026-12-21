//! The socket Thoth serves to the Thoth Live Words input method.
//!
//! Newline-delimited JSON, one connection at a time (a newer one replaces the
//! older). Thoth to the input method: `{"mark":"text"}`, `{"commit":"text","id":n}`,
//! `{"clear":true}`. Back: `{"active":"<client bundle id>"}`, `{"inactive":true}`,
//! `{"committed":true|false,"id":n}`.
//!
//! The input method shows one marked text, so one dictation owns it at a time.
//! A later dictation takes it over; the earlier one then inserts its final
//! text by the paste route. Ownership is checked and the line written under one
//! lock, so a takeover can never interleave with a commit.

use crate::transcription::live::Commit;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::oneshot;

/// A write the input method does not take in this time drops the connection.
const WRITE_TIMEOUT: Duration = Duration::from_millis(200);

struct Conn {
    id: u64,
    stream: UnixStream,
}

struct Waiter {
    id: u64,
    reply: oneshot::Sender<bool>,
}

#[derive(Default)]
struct State {
    conn: Option<Conn>,
    next_conn: u64,
    /// The client bundle id the input method reports, while it has one.
    active: Option<String>,
    owner: Option<u64>,
    text: String,
    holds: usize,
    next_commit: u64,
    waiter: Option<Waiter>,
}

impl State {
    fn send(&mut self, message: Value) {
        let Some(conn) = &self.conn else { return };
        let mut line = message.to_string();
        line.push('\n');
        if (&conn.stream).write_all(line.as_bytes()).is_err() {
            tracing::warn!("Live words input method did not take a write; dropping it");
            self.drop_conn();
        }
    }

    fn drop_conn(&mut self) {
        if let Some(conn) = self.conn.take() {
            let _ = conn.stream.shutdown(std::net::Shutdown::Both);
        }
        self.active = None;
        // Dropped unanswered: a commit already sent is then `Unknown`.
        self.waiter = None;
    }

    fn show(&mut self) {
        if self.owner.is_some() && self.holds == 0 && !self.text.is_empty() {
            let text = self.text.clone();
            self.send(json!({ "mark": text }));
        }
    }
}

pub(crate) struct Hub {
    state: Arc<Mutex<State>>,
    path: PathBuf,
    stop: Arc<AtomicBool>,
}

/// While held, the input method shows no marked text: the paste route is
/// about to write into the same field.
pub(crate) struct Hold {
    state: Arc<Mutex<State>>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut state = self.state.lock();
        state.holds -= 1;
        state.show();
    }
}

impl Hub {
    /// Serve `path`, replacing a stale socket file, readable by this user only.
    pub(crate) fn bind(path: &Path) -> std::io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (accept_state, accept_stop) = (state.clone(), stop.clone());
        std::thread::Builder::new()
            .name("live-words-socket".into())
            .spawn(move || accept_loop(listener, accept_state, accept_stop))?;
        Ok(Self {
            state,
            path: path.to_path_buf(),
            stop,
        })
    }

    #[cfg(test)]
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the input method reports a client it can insert into.
    #[cfg(test)]
    pub(crate) fn has_active_client(&self) -> bool {
        self.state.lock().active.is_some()
    }

    /// The client bundle id the input method reports, while it has one.
    #[cfg(test)]
    pub(crate) fn active_client(&self) -> Option<String> {
        self.state.lock().active.clone()
    }

    /// Take the marked text over for `token`, wiping whatever the last owner left.
    pub(crate) fn begin(&self, token: u64) {
        let mut state = self.state.lock();
        state.owner = Some(token);
        state.text.clear();
        state.send(json!({ "clear": true }));
    }

    /// Show `text` as the owner's marked text; ignored from anyone else.
    pub(crate) fn mark(&self, token: u64, text: &str) {
        let mut state = self.state.lock();
        if state.owner != Some(token) || state.text == text {
            return;
        }
        state.text = text.to_string();
        if state.holds == 0 {
            state.send(json!({ "mark": text }));
        }
    }

    /// Let go of the marked text, clearing it. Returns whether `token` held it.
    pub(crate) fn end(&self, token: u64) -> bool {
        let mut state = self.state.lock();
        if state.owner != Some(token) {
            return false;
        }
        state.owner = None;
        state.text.clear();
        state.send(json!({ "clear": true }));
        true
    }

    /// Replace the owner's marked text with `text` at the cursor. A timeout or a
    /// lost connection after the line was sent is `Unknown`, never `Refused`:
    /// the input method may have inserted before it stopped answering.
    pub(crate) async fn commit(&self, token: u64, text: &str, wait: Duration) -> Commit {
        let (reply, answer) = oneshot::channel();
        let id = {
            let mut state = self.state.lock();
            if state.owner != Some(token) || state.conn.is_none() || state.active.is_none() {
                return Commit::Refused;
            }
            state.next_commit += 1;
            let id = state.next_commit;
            state.waiter = Some(Waiter { id, reply });
            state.send(json!({ "commit": text, "id": id }));
            if state.conn.is_none() {
                state.waiter = None;
                return Commit::Refused;
            }
            id
        };
        let outcome = match tokio::time::timeout(wait, answer).await {
            Ok(Ok(true)) => Commit::Inserted,
            Ok(Ok(false)) => Commit::Refused,
            _ => Commit::Unknown,
        };
        let mut state = self.state.lock();
        if state.waiter.as_ref().is_some_and(|w| w.id == id) {
            state.waiter = None;
        }
        if state.owner == Some(token) {
            state.text.clear();
            if outcome != Commit::Inserted {
                state.send(json!({ "clear": true }));
            }
        }
        outcome
    }

    pub(crate) fn hold(&self) -> Hold {
        let mut state = self.state.lock();
        state.holds += 1;
        if state.holds == 1 && state.owner.is_some() && !state.text.is_empty() {
            state.send(json!({ "clear": true }));
        }
        Hold {
            state: self.state.clone(),
        }
    }
}

impl Hub {
    /// Close the connection and the socket now, rather than when the last
    /// dictation holding this hub lets go.
    pub(crate) fn shutdown(&self) {
        if self.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        // Wake the accept loop so it sees the flag.
        let _ = UnixStream::connect(&self.path);
        self.state.lock().drop_conn();
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn accept_loop(listener: UnixListener, state: Arc<Mutex<State>>, stop: Arc<AtomicBool>) {
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else { continue };
        let Ok(reader) = stream.try_clone() else {
            continue;
        };
        let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
        let id = {
            let mut guard = state.lock();
            guard.drop_conn();
            guard.next_conn += 1;
            let id = guard.next_conn;
            guard.conn = Some(Conn { id, stream });
            guard.show();
            id
        };
        tracing::info!("Live words input method connected");
        let reader_state = state.clone();
        let spawned = std::thread::Builder::new()
            .name("live-words-reader".into())
            .spawn(move || read_loop(reader, id, reader_state));
        if spawned.is_err() {
            state.lock().drop_conn();
        }
    }
}

fn read_loop(stream: UnixStream, id: u64, state: Arc<Mutex<State>>) {
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let mut state = state.lock();
        if state.conn.as_ref().is_none_or(|c| c.id != id) {
            return;
        }
        if let Some(client) = message.get("active").and_then(Value::as_str) {
            tracing::debug!(client, "Live words input method has a client");
            state.active = Some(client.to_string());
        } else if message.get("inactive").is_some() {
            state.active = None;
        } else if let Some(confirmed) = message.get("committed").and_then(Value::as_bool) {
            let answered = message.get("id").and_then(Value::as_u64);
            if state
                .waiter
                .as_ref()
                .is_some_and(|w| Some(w.id) == answered)
                && let Some(waiter) = state.waiter.take()
            {
                let _ = waiter.reply.send(confirmed);
            }
        }
    }
    let mut state = state.lock();
    if state.conn.as_ref().is_some_and(|c| c.id == id) {
        tracing::info!("Live words input method disconnected");
        state.drop_conn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// The input method's side of the socket.
    struct FakeIm {
        stream: UnixStream,
        lines: BufReader<UnixStream>,
    }

    impl FakeIm {
        fn connect(path: &Path) -> Self {
            let stream = UnixStream::connect(path).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let lines = BufReader::new(stream.try_clone().unwrap());
            Self { stream, lines }
        }

        fn say(&mut self, message: Value) {
            writeln!(self.stream, "{message}").unwrap();
        }

        fn hear(&mut self) -> Value {
            let mut line = String::new();
            self.lines.read_line(&mut line).unwrap();
            serde_json::from_str(&line).unwrap()
        }

        fn hear_eof(&mut self) -> bool {
            let mut rest = String::new();
            self.lines.read_to_string(&mut rest).is_ok()
        }
    }

    fn eventually(what: &str, mut condition: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !condition() {
            assert!(std::time::Instant::now() < deadline, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn hub() -> (Hub, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::bind(&dir.path().join("live-words.sock")).unwrap();
        (hub, dir)
    }

    fn connected(hub: &Hub) -> FakeIm {
        let im = FakeIm::connect(hub.path());
        eventually("connection", || hub.state.lock().conn.is_some());
        im
    }

    fn activated(hub: &Hub, im: &mut FakeIm) {
        im.say(json!({ "active": "org.example.Editor" }));
        eventually("active client", || hub.has_active_client());
    }

    const WAIT: Duration = Duration::from_millis(500);

    #[tokio::test(flavor = "multi_thread")]
    async fn marks_commit_and_clear_arrive_in_order() {
        let (hub, _dir) = hub();
        let mut im = connected(&hub);
        activated(&hub, &mut im);

        hub.begin(1);
        assert_eq!(im.hear(), json!({ "clear": true }));
        hub.mark(1, "hello");
        hub.mark(1, "hello wor");
        assert_eq!(im.hear(), json!({ "mark": "hello" }));
        assert_eq!(im.hear(), json!({ "mark": "hello wor" }));

        let accept = std::thread::spawn(move || {
            let sent = im.hear();
            assert_eq!(sent["commit"], "hello world. ");
            im.say(json!({ "committed": true, "id": sent["id"] }));
            im
        });
        assert_eq!(hub.commit(1, "hello world. ", WAIT).await, Commit::Inserted);
        let mut im = accept.join().unwrap();

        assert!(hub.end(1));
        assert_eq!(im.hear(), json!({ "clear": true }));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_commit_the_input_method_refuses_is_cleared_and_reported() {
        let (hub, _dir) = hub();
        let mut im = connected(&hub);
        activated(&hub, &mut im);
        hub.begin(1);
        im.hear();
        hub.mark(1, "draft");
        im.hear();

        let refuse = std::thread::spawn(move || {
            let sent = im.hear();
            im.say(json!({ "committed": false, "id": sent["id"] }));
            (im.hear(), im)
        });
        assert_eq!(hub.commit(1, "final ", WAIT).await, Commit::Refused);
        let (after, _im) = refuse.join().unwrap();
        assert_eq!(after, json!({ "clear": true }));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_commit_nobody_answers_times_out_and_clears() {
        let (hub, _dir) = hub();
        let mut im = connected(&hub);
        activated(&hub, &mut im);
        hub.begin(1);
        im.hear();

        let started = std::time::Instant::now();
        assert_eq!(
            hub.commit(1, "final ", Duration::from_millis(100)).await,
            Commit::Unknown,
            "no answer is unknown, not a refusal: the text may be in already"
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(im.hear()["commit"], "final ");
        assert_eq!(im.hear(), json!({ "clear": true }));
        assert!(
            hub.state.lock().waiter.is_none(),
            "a late reply has nobody to claim"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_connection_lost_after_the_commit_was_sent_is_unknown() {
        let (hub, _dir) = hub();
        let mut im = connected(&hub);
        activated(&hub, &mut im);
        hub.begin(1);
        im.hear();
        let vanish = std::thread::spawn(move || {
            im.hear();
            drop(im);
        });
        assert_eq!(hub.commit(1, "final ", WAIT).await, Commit::Unknown);
        vanish.join().unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn no_commit_without_a_client_to_insert_into() {
        let (hub, _dir) = hub();
        let mut im = connected(&hub);
        hub.begin(1);
        im.hear();
        assert_eq!(hub.commit(1, "final ", WAIT).await, Commit::Refused);
        im.say(json!({ "active": "org.example.Editor" }));
        eventually("active client", || hub.has_active_client());
        im.say(json!({ "inactive": true }));
        eventually("no client", || !hub.has_active_client());
        assert_eq!(hub.commit(1, "final ", WAIT).await, Commit::Refused);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_dictation_takes_the_marked_text_and_the_first_cannot_touch_it() {
        let (hub, _dir) = hub();
        let mut im = connected(&hub);
        activated(&hub, &mut im);

        hub.begin(1);
        hub.mark(1, "first");
        assert_eq!(im.hear(), json!({ "clear": true }));
        assert_eq!(im.hear(), json!({ "mark": "first" }));

        // The first is still finalising when the second starts.
        hub.begin(2);
        assert_eq!(im.hear(), json!({ "clear": true }));
        hub.mark(1, "first, late words");
        hub.mark(2, "second");
        assert_eq!(
            im.hear(),
            json!({ "mark": "second" }),
            "the first's late marks never reach the input method"
        );

        assert_eq!(
            hub.commit(1, "first final ", WAIT).await,
            Commit::Refused,
            "the first no longer owns the marked text, so it pastes"
        );
        assert!(!hub.end(1), "and ending the first leaves the second alone");
        hub.mark(2, "second one");
        assert_eq!(im.hear(), json!({ "mark": "second one" }));
        assert!(hub.end(2));
        assert_eq!(im.hear(), json!({ "clear": true }));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_paste_hold_clears_the_marks_and_shows_them_again_after() {
        let (hub, _dir) = hub();
        let mut im = connected(&hub);
        hub.begin(2);
        hub.mark(2, "second");
        assert_eq!(im.hear(), json!({ "clear": true }));
        assert_eq!(im.hear(), json!({ "mark": "second" }));

        let hold = hub.hold();
        assert_eq!(im.hear(), json!({ "clear": true }));
        hub.mark(2, "second, more");
        drop(hold);
        assert_eq!(
            im.hear(),
            json!({ "mark": "second, more" }),
            "marks made during the hold show once it ends"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_newer_connection_replaces_the_older() {
        let (hub, _dir) = hub();
        let mut old = connected(&hub);
        activated(&hub, &mut old);
        hub.begin(1);
        hub.mark(1, "kept");
        old.hear();
        old.hear();

        let mut new = FakeIm::connect(hub.path());
        assert!(old.hear_eof(), "the older connection is closed");
        assert_eq!(
            new.hear(),
            json!({ "mark": "kept" }),
            "the new connection is told the current words"
        );
        assert!(
            !hub.has_active_client(),
            "the old connection's client does not carry over"
        );
        activated(&hub, &mut new);
        hub.mark(1, "kept on");
        assert_eq!(new.hear(), json!({ "mark": "kept on" }));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_socket_is_private_and_goes_when_the_hub_does() {
        let (hub, dir) = hub();
        let path = dir.path().join("live-words.sock");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        drop(hub);
        assert!(!path.exists());
    }
}
