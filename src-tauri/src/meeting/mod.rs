//! Meeting mode: record a call as two tracks and keep it. Separate from
//! dictation, and off unless `meetings.enabled`: nothing here runs otherwise.

mod capture;
pub mod store;
mod transcribe;

use std::path::PathBuf;

use parking_lot::Mutex;

use capture::Recording;
pub use capture::{Chunk, SAMPLE_RATE, Tap, Track};
pub use store::{Meeting, Segment};

use crate::database::connection;
use crate::error::Error;

/// The meeting being recorded, if any.
static ACTIVE: Mutex<Option<(String, Recording)>> = Mutex::new(None);

fn audio_dir(id: &str) -> PathBuf {
    crate::config::data_dir().join("Meetings").join(id)
}

fn db_error(e: impl std::fmt::Display) -> Error {
    Error::Other(format!("Meetings database: {e}"))
}

fn find(id: &str) -> Result<Meeting, Error> {
    store::get(&*connection().map_err(db_error)?, id)
        .map_err(db_error)?
        .ok_or_else(|| Error::Other("No such meeting".into()))
}

/// Start recording. `tap` receives both tracks' audio as it is captured, and
/// disconnects once the meeting has stopped and all of it has been sent.
pub fn start(tap: Option<Tap>) -> Result<Meeting, Error> {
    let mut active = ACTIVE.lock();
    // Read under the lock, so a toggle-off cannot slip between check and start.
    let config = crate::config::get_config()?;
    if !config.meetings.enabled {
        return Err(Error::Other("Meetings are turned off".into()));
    }
    if active.is_some() {
        return Err(Error::Other("A meeting is already being recorded".into()));
    }

    let now = chrono::Utc::now();
    let meeting = Meeting {
        id: uuid::Uuid::new_v4().to_string(),
        title: format!(
            "Meeting {}",
            now.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M")
        ),
        started_at: now.to_rfc3339(),
        ended_at: None,
    };
    let dir = audio_dir(&meeting.id);
    std::fs::create_dir_all(&dir)
        .map_err(|e| Error::Other(format!("Failed to create the meeting folder: {e}")))?;

    let started = Recording::start(config.audio.device_id.as_deref(), &dir, tap)
        .map_err(|e| Error::Other(format!("Could not record the meeting: {e:#}")))
        .and_then(|recording| {
            store::insert(&*connection().map_err(db_error)?, &meeting).map_err(db_error)?;
            Ok(recording)
        });
    match started {
        Ok(recording) => {
            *active = Some((meeting.id.clone(), recording));
            Ok(meeting)
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

/// Stop the meeting in progress, finalising its files. `None` if there is none,
/// so it is safe to call on exit and when the toggle goes off.
pub fn stop() -> Result<Option<Meeting>, Error> {
    let mut active = ACTIVE.lock();
    let Some((id, recording)) = active.take() else {
        return Ok(None);
    };
    drop(recording);
    store::set_ended(
        &*connection().map_err(db_error)?,
        &id,
        &chrono::Utc::now().to_rfc3339(),
    )
    .map_err(db_error)?;
    find(&id).map(Some)
}

/// Delete a meeting and its audio.
pub fn delete(id: &str) -> Result<(), Error> {
    let active = ACTIVE.lock();
    if active
        .as_ref()
        .is_some_and(|(active_id, _)| active_id == id)
    {
        return Err(Error::Other("Stop the meeting before deleting it".into()));
    }
    // Looked up first, so only an id we made ever becomes a path.
    let meeting = find(id)?;
    // Audio first: if it cannot be removed the row stays, to try again.
    match std::fs::remove_dir_all(audio_dir(&meeting.id)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(Error::Other(format!("Failed to delete the audio: {e}")));
        }
        _ => {}
    }
    store::delete(&*connection().map_err(db_error)?, id).map_err(db_error)
}

/// A meeting with its transcript.
#[derive(Debug, serde::Serialize)]
pub struct MeetingDetail {
    #[serde(flatten)]
    pub meeting: Meeting,
    pub segments: Vec<Segment>,
}

/// Device opening and thread joins block, so they stay off the async runtime.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| Error::Other(format!("Meeting task failed: {e}")))?
}

#[tauri::command]
pub async fn meeting_start() -> Result<Meeting, Error> {
    tauri_plugin_telemetry::traced(
        "meeting_start",
        blocking(|| {
            let (tap, chunks) = crossbeam_channel::unbounded();
            let meeting = start(Some(tap))?;
            transcribe::spawn(meeting.id.clone(), chunks);
            Ok(meeting)
        }),
    )
    .await
}

#[tauri::command]
pub async fn meeting_stop() -> Result<Option<Meeting>, Error> {
    tauri_plugin_telemetry::traced("meeting_stop", blocking(stop)).await
}

#[tauri::command]
pub async fn meeting_list() -> Result<Vec<Meeting>, Error> {
    blocking(|| store::list(&*connection().map_err(db_error)?).map_err(db_error)).await
}

#[tauri::command]
pub async fn meeting_get(id: String) -> Result<MeetingDetail, Error> {
    blocking(move || {
        let meeting = find(&id)?;
        let segments = store::segments(&*connection().map_err(db_error)?, &id).map_err(db_error)?;
        Ok(MeetingDetail { meeting, segments })
    })
    .await
}

#[tauri::command]
pub async fn meeting_delete(id: String) -> Result<(), Error> {
    blocking(move || delete(&id)).await
}
