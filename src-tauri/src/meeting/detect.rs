//! Offers to record when a call app takes the microphone, and to stop once it
//! has left. Linux only, through `pw-dump`.
//!
//! shortcut: a browser using the mic for anything else also prompts.
//! shortcut: no macOS (Core Audio process list) or Windows (audio sessions)
//! detection; add them where they can be built and tried.

use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::Value;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

const POLL: Duration = Duration::from_secs(5);
/// An app off the mic for this long has ended its call.
const GONE: Duration = Duration::from_secs(60);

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
enum Offer {
    Record(&'static str),
    Stop,
}

#[derive(Default)]
struct Watch {
    /// Apps whose call has already been asked about or recorded, and when each
    /// was last on the mic. A "No" is remembered by staying here.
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
    ) -> Option<Offer> {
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
            return new.first().map(|app| Offer::Record(app));
        }
        if !on_mic.is_empty() {
            self.call = Some(now);
        } else if self.call.is_some_and(|last| now - last >= GONE) {
            // Asked once: "No" keeps recording until a call app comes back.
            self.call = None;
            return Some(Offer::Stop);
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
            let asking = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            while rx.recv_timeout(POLL) == Err(RecvTimeoutError::Timeout) {
                // One dialog at a time; the watch waits for the answer.
                if asking.load(std::sync::atomic::Ordering::Relaxed) {
                    continue;
                }
                // A failed poll says nothing about who is on the mic.
                let Some(apps) = Command::new("pw-dump")
                    .output()
                    .ok()
                    .filter(|out| out.status.success())
                    .and_then(|out| call_apps(&out.stdout))
                else {
                    continue;
                };
                let active = super::active_id();
                if let Some(offer) = watch.tick(&apps, active.is_some(), Instant::now()) {
                    ask(offer, active, asking.clone());
                }
            }
        });
    }
}

fn ask(
    offer: Offer,
    active: Option<String>,
    asking: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    use std::sync::atomic::Ordering;

    let Some(app) = crate::app_handle::get() else {
        return;
    };
    let message = match offer {
        Offer::Record(name) => format!(
            "Record this meeting?\n\n{name} is using the microphone. Tell others you are recording."
        ),
        Offer::Stop => "The call seems to have ended. Stop recording?".to_string(),
    };
    asking.store(true, Ordering::Relaxed);
    app.dialog()
        .message(message)
        .title("Thoth")
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Yes".into(),
            "No".into(),
        ))
        .show(move |yes| {
            asking.store(false, Ordering::Relaxed);
            if !yes {
                return;
            }
            // Opening devices blocks, and this may be the UI's thread.
            std::thread::spawn(move || {
                let result = match offer {
                    Offer::Record(_) => super::start_transcribed().map(|m| Some(m.id)),
                    // Only the meeting that was asked about, not a later one.
                    Offer::Stop if super::active_id() == active => super::stop().map(|_| None),
                    Offer::Stop => return,
                };
                match result {
                    Ok(started) => crate::app_handle::emit("meeting-changed", started),
                    Err(e) => {
                        tracing::error!("Meeting offer failed: {e}");
                        app_error(&e.to_string());
                    }
                }
            });
        });
}

fn app_error(message: &str) {
    if let Some(app) = crate::app_handle::get() {
        app.dialog().message(message).title("Thoth").show(|_| {});
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_once_per_call_and_offers_to_stop_after_it() {
        let mut watch = Watch::default();
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let zoom = HashSet::from(["Zoom"]);
        let none = HashSet::new();

        assert_eq!(watch.tick(&none, false, at(0)), None);
        assert_eq!(watch.tick(&zoom, false, at(5)), Some(Offer::Record("Zoom")));
        // "No" holds for the call, including a short drop off the mic.
        assert_eq!(watch.tick(&zoom, false, at(100)), None);
        assert_eq!(watch.tick(&none, false, at(130)), None);
        assert_eq!(watch.tick(&zoom, false, at(140)), None);
        // The next call is asked about again.
        assert_eq!(watch.tick(&none, false, at(200)), None);
        assert_eq!(
            watch.tick(&zoom, false, at(205)),
            Some(Offer::Record("Zoom"))
        );

        assert_eq!(watch.tick(&zoom, true, at(210)), None);
        assert_eq!(watch.tick(&none, true, at(269)), None);
        assert_eq!(watch.tick(&none, true, at(270)), Some(Offer::Stop));
        assert_eq!(watch.tick(&none, true, at(400)), None);
    }

    #[test]
    fn a_recording_with_no_call_is_never_offered_to_stop() {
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
