//! Meeting rows. The audio lives in `Meetings/<id>/` under the data directory.

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

use super::Track;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Meeting {
    pub id: String,
    pub title: String,
    pub started_at: String,
    /// `None` while recording, or after a crash.
    pub ended_at: Option<String>,
    pub folder: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Segment {
    pub track: Track,
    /// Seconds from the start of the meeting.
    pub start: f64,
    pub end: f64,
    pub text: String,
}

const SELECT: &str = "SELECT id, title, started_at, ended_at, folder FROM meetings";

fn meeting(row: &Row) -> rusqlite::Result<Meeting> {
    Ok(Meeting {
        id: row.get(0)?,
        title: row.get(1)?,
        started_at: row.get(2)?,
        ended_at: row.get(3)?,
        folder: row.get(4)?,
    })
}

pub fn insert(conn: &Connection, m: &Meeting) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO meetings (id, title, started_at, ended_at) VALUES (?1, ?2, ?3, ?4)",
        params![m.id, m.title, m.started_at, m.ended_at],
    )?;
    Ok(())
}

pub fn set_ended(conn: &Connection, id: &str, at: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE meetings SET ended_at = ?2 WHERE id = ?1",
        params![id, at],
    )?;
    Ok(())
}

/// Folders, including empty ones.
pub fn folders(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    conn.prepare("SELECT name FROM meeting_folders ORDER BY name COLLATE NOCASE")?
        .query_map([], |row| row.get(0))?
        .collect()
}

pub fn create_folder(conn: &Connection, name: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO meeting_folders (name) VALUES (?1)",
        [name],
    )?;
    Ok(())
}

pub fn set_folder(conn: &Connection, id: &str, folder: Option<&str>) -> rusqlite::Result<()> {
    if let Some(name) = folder {
        create_folder(conn, name)?;
    }
    conn.execute(
        "UPDATE meetings SET folder = ?2 WHERE id = ?1",
        params![id, folder],
    )?;
    Ok(())
}

/// Every meeting in `from` moves to `to`; `None` removes the folder and keeps them.
pub fn rename_folder(conn: &Connection, from: &str, to: Option<&str>) -> rusqlite::Result<()> {
    if to == Some(from) {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    if let Some(name) = to {
        create_folder(&tx, name)?;
    }
    tx.execute(
        "UPDATE meetings SET folder = ?2 WHERE folder = ?1",
        params![from, to],
    )?;
    tx.execute("DELETE FROM meeting_folders WHERE name = ?1", [from])?;
    tx.commit()
}

pub fn set_title(conn: &Connection, id: &str, title: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE meetings SET title = ?2 WHERE id = ?1",
        params![id, title],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, id: &str) -> rusqlite::Result<Option<Meeting>> {
    conn.query_row(&format!("{SELECT} WHERE id = ?1"), [id], meeting)
        .optional()
}

/// Newest first.
pub fn list(conn: &Connection) -> rusqlite::Result<Vec<Meeting>> {
    conn.prepare(&format!("{SELECT} ORDER BY started_at DESC"))?
        .query_map([], meeting)?
        .collect()
}

pub fn add_segment(conn: &Connection, meeting_id: &str, s: &Segment) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO meeting_segments (meeting_id, track, start_seconds, end_seconds, text)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![meeting_id, s.track.as_str(), s.start, s.end, s.text],
    )?;
    Ok(())
}

/// In the order they were spoken.
pub fn segments(conn: &Connection, meeting_id: &str) -> rusqlite::Result<Vec<Segment>> {
    conn.prepare(
        "SELECT track, start_seconds, end_seconds, text FROM meeting_segments
         WHERE meeting_id = ?1 ORDER BY start_seconds, id",
    )?
    .query_map([meeting_id], |row| {
        Ok(Segment {
            track: if row.get::<_, String>(0)? == Track::Me.as_str() {
                Track::Me
            } else {
                Track::Them
            },
            start: row.get(1)?,
            end: row.get(2)?,
            text: row.get(3)?,
        })
    })?
    .collect()
}

/// Segments go with the meeting (`ON DELETE CASCADE`).
pub fn delete(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM meetings WHERE id = ?1", [id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_cascade() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::database::migrations::run_migrations(&mut conn).unwrap();
        let m = Meeting {
            id: "a".into(),
            title: "t".into(),
            started_at: "2026-01-01T00:00:00Z".into(),
            ended_at: None,
            folder: None,
        };
        insert(&conn, &m).unwrap();
        let folder = |conn: &Connection| get(conn, "a").unwrap().unwrap().folder;
        set_folder(&conn, "a", Some("Work")).unwrap();
        rename_folder(&conn, "Work", Some("Clients")).unwrap();
        assert_eq!(folder(&conn).as_deref(), Some("Clients"));
        rename_folder(&conn, "Clients", None).unwrap();
        assert_eq!(folder(&conn), None);
        assert!(folders(&conn).unwrap().is_empty());
        create_folder(&conn, "Empty").unwrap();
        rename_folder(&conn, "Empty", Some("Empty")).unwrap();
        assert_eq!(folders(&conn).unwrap(), ["Empty"]);
        set_title(&conn, "a", "Renamed").unwrap();
        assert_eq!(get(&conn, "a").unwrap().unwrap().title, "Renamed");
        set_ended(&conn, "a", "2026-01-01T01:00:00Z").unwrap();
        assert!(get(&conn, "a").unwrap().unwrap().ended_at.is_some());
        for (track, start) in [(Track::Them, 2.0), (Track::Me, 1.0)] {
            let segment = Segment {
                track,
                start,
                end: start + 1.0,
                text: "hi".into(),
            };
            add_segment(&conn, "a", &segment).unwrap();
        }
        let got = segments(&conn, "a").unwrap();
        assert_eq!((got[0].track, got[1].track), (Track::Me, Track::Them));
        delete(&conn, "a").unwrap();
        assert!(list(&conn).unwrap().is_empty());
        assert!(segments(&conn, "a").unwrap().is_empty());
    }
}
