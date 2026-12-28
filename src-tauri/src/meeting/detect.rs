//! Records while a call app holds the microphone. Linux only, through `pw-dump`.
//!
//! shortcut: a browser using the mic for anything else is recorded too.
//! shortcut: no macOS (Core Audio process list) or Windows (audio sessions)
//! detection; add them where they can be built and tried.

use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::Value;

const POLL: Duration = Duration::from_secs(5);
/// An app off the mic for this long has ended its call.
const GONE: Duration = Duration::from_secs(15);

/// What identifies a call app in a stream's names, and what to call it. An
/// allow-list, so Thoth's own streams and our `pw-record` never match.
const CALL_APPS: &[(&str, &str)] = &[
    ("zoom", "Zoom"),
    ("teams", "Teams"),
    ("slack", "Slack"),
    ("discord", "Discord"),
    ("firefox", "Firefox"),
    ("librewolf", "LibreWolf"),
    ("zen-browser", "Zen"),
    ("chromium", "Chromium"),
    ("chrome", "Chrome"),
    ("brave", "Brave"),
    ("msedge", "Edge"),
    ("microsoft-edge", "Edge"),
    ("vivaldi", "Vivaldi"),
    ("opera", "Opera"),
];

#[derive(Debug, PartialEq)]
enum Action {
    Start(&'static str),
    Stop,
}

#[derive(Default)]
struct Watch {
    /// Apps whose call has already been seen, and when each was last on the
    /// mic. Stopping by hand holds for the call because its app stays here.
    seen: HashMap<&'static str, Instant>,
    /// When a call app was last on the mic during the current recording.
    call: Option<Instant>,
}

impl Watch {
    fn tick(
        &mut self,
        on_mic: &HashSet<&'static str>,
        recording: bool,
        now: Instant,
    ) -> Option<Action> {
        self.seen
            .retain(|app, last| on_mic.contains(app) || now - *last < GONE);
        let mut new: Vec<_> = on_mic
            .iter()
            .copied()
            .filter(|app| !self.seen.contains_key(app))
            .collect();
        new.sort_unstable();
        self.seen.extend(on_mic.iter().map(|app| (*app, now)));

        if !recording {
            self.call = None;
            return new.first().map(|app| Action::Start(app));
        }
        if !on_mic.is_empty() {
            self.call = Some(now);
        } else if self.call.is_some_and(|last| now - last >= GONE) {
            self.call = None;
            return Some(Action::Stop);
        }
        None
    }
}

/// The call apps with a stream reading a microphone, from `pw-dump`'s JSON.
fn call_apps(dump: &[u8]) -> Option<HashSet<&'static str>> {
    let objects: Vec<Value> = serde_json::from_slice(dump).ok()?;
    let props = |object: &Value| object["info"]["props"].clone();
    let clients: HashMap<u64, Value> = objects
        .iter()
        .filter(|o| o["type"] == "PipeWire:Interface:Client")
        .filter_map(|o| Some((o["id"].as_u64()?, props(o))))
        .collect();

    let mut apps = HashSet::new();
    for stream in objects.iter().map(props) {
        // A sink capture is listening to the speakers, not the mic.
        let sink = &stream["stream.capture.sink"];
        if stream["media.class"] != "Stream/Input/Audio" || *sink == true || *sink == "true" {
            continue;
        }
        // Native PipeWire clients name their process on the client only.
        let client = stream["client.id"].as_u64().and_then(|id| clients.get(&id));
        let names = [Some(&stream), client]
            .into_iter()
            .flatten()
            .flat_map(|p| {
                [
                    "application.name",
                    "application.process.binary",
                    "node.name",
                ]
                .into_iter()
                .filter_map(|key| p[key].as_str())
            })
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        // Thoth shows up as `.thoth-wrapped`, also inside ALSA plug-in names,
        // and its web view under a browser-like process name.
        if names.contains("thoth") {
            continue;
        }
        if let Some((_, app)) = CALL_APPS.iter().find(|(key, _)| names.contains(key)) {
            apps.insert(*app);
        }
    }
    Some(apps)
}

/// Dropping the sender ends the polling thread.
static POLLING: Mutex<Option<Sender<()>>> = Mutex::new(None);

/// Poll while Meetings are on, and not at all while they are off.
pub fn sync() {
    let mut polling = POLLING.lock();
    let enabled =
        cfg!(target_os = "linux") && crate::config::get_config().is_ok_and(|c| c.meetings.enabled);
    if !enabled {
        polling.take();
    } else if polling.is_none() {
        let (tx, rx) = mpsc::channel::<()>();
        *polling = Some(tx);
        std::thread::spawn(move || {
            let mut watch = Watch::default();
            while rx.recv_timeout(POLL) == Err(RecvTimeoutError::Timeout) {
                // A failed poll says nothing about who is on the mic.
                let Some(apps) = Command::new("pw-dump")
                    .output()
                    .ok()
                    .filter(|out| out.status.success())
                    .and_then(|out| call_apps(&out.stdout))
                else {
                    continue;
                };
                let recording = super::active_id().is_some();
                if let Some(action) = watch.tick(&apps, recording, Instant::now()) {
                    act(action);
                }
            }
        });
    }
}

/// Start or stop without asking: the user accepted that when they turned
/// Meeting mode on. Always says so.
fn act(action: Action) {
    let result = match action {
        Action::Start(name) => super::start_transcribed().and_then(|m| {
            let told = notify(
                "Thoth is recording",
                &format!("{name} is using the microphone. Stop it in History, under Meetings."),
            );
            if told {
                return Ok(Some(m.id));
            }
            // Never record a call without saying so.
            tracing::warn!("Stopping the meeting: the user could not be told it started");
            super::stop().map(|_| None)
        }),
        Action::Stop => super::stop().map(|_| {
            notify("Thoth stopped recording", "The call ended.");
            None
        }),
    };
    match result {
        Ok(started) => crate::app_handle::emit("meeting-changed", started),
        Err(e) => {
            tracing::error!("Meeting {action:?} failed: {e}");
            notify("Thoth could not record the meeting", &e.to_string());
        }
    }
}

/// A desktop notification: nothing to click, nothing that steals focus.
/// `false` if it could not be shown.
fn notify(title: &str, body: &str) -> bool {
    let sent = Command::new("notify-send")
        .args(["--app-name=Thoth", title, body])
        .status();
    let shown = sent.as_ref().is_ok_and(|status| status.success());
    if !shown {
        tracing::warn!("Could not show the notification {title:?}: {sent:?}");
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_once_per_call_and_stops_after_it() {
        let mut watch = Watch::default();
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let zoom = HashSet::from(["Zoom"]);
        let none = HashSet::new();

        assert_eq!(watch.tick(&none, false, at(0)), None);
        assert_eq!(watch.tick(&zoom, false, at(5)), Some(Action::Start("Zoom")));
        // Stopped by hand: not restarted, even after a short drop off the mic.
        assert_eq!(watch.tick(&zoom, false, at(100)), None);
        assert_eq!(watch.tick(&none, false, at(110)), None);
        assert_eq!(watch.tick(&zoom, false, at(114)), None);
        // The next call is recorded again.
        assert_eq!(watch.tick(&none, false, at(140)), None);
        assert_eq!(
            watch.tick(&zoom, false, at(145)),
            Some(Action::Start("Zoom"))
        );

        assert_eq!(watch.tick(&zoom, true, at(150)), None);
        assert_eq!(watch.tick(&none, true, at(164)), None);
        assert_eq!(watch.tick(&none, true, at(165)), Some(Action::Stop));
        assert_eq!(watch.tick(&none, true, at(300)), None);
    }

    #[test]
    fn a_recording_with_no_call_is_never_stopped() {
        let mut watch = Watch::default();
        let start = Instant::now();
        assert_eq!(watch.tick(&HashSet::new(), true, start), None);
        assert_eq!(watch.tick(&HashSet::new(), true, start + GONE * 3), None);
    }

    #[test]
    fn finds_call_apps_and_ignores_thoth_and_sink_captures() {
        let node = |class: &str, props: Value| {
            let mut props = props;
            props["media.class"] = class.into();
            serde_json::json!({"type": "PipeWire:Interface:Node", "info": {"props": props}})
        };
        let input = |props| node("Stream/Input/Audio", props);
        let dump = serde_json::json!([
            {"id": 7, "type": "PipeWire:Interface:Client",
             "info": {"props": {"application.process.binary": "zoom"}}},
            input(serde_json::json!({"client.id": 7, "node.name": "capture"})),
            input(serde_json::json!({"application.name": "Chromium input"})),
            input(serde_json::json!({"application.name": "PipeWire ALSA [.thoth-wrapped]"})),
            input(serde_json::json!({"application.name": ".thoth-wrapped_",
                "application.process.binary": "chrome"})),
            input(serde_json::json!({"node.name": "pw-record"})),
            input(serde_json::json!({"application.name": "Firefox",
                "stream.capture.sink": true})),
            node("Stream/Output/Audio", serde_json::json!({"application.name": "Discord"})),
        ]);
        assert_eq!(
            call_apps(dump.to_string().as_bytes()),
            Some(HashSet::from(["Zoom", "Chromium"]))
        );
        assert_eq!(call_apps(b"not json"), None);
    }
}
