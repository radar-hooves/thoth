//! Database schema definitions for Thoth.
//!
//! Contains SQL statements for creating and managing database tables.

/// SQL statement to create the migrations tracking table.
pub const CREATE_MIGRATIONS_TABLE: &str = r#"
CREATE TABLE IF NOT EXISTS migrations (
    version INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    applied_at TEXT NOT NULL DEFAULT (datetime('now'))
);
"#;

/// SQL statement to create the transcriptions table.
pub const CREATE_TRANSCRIPTIONS_TABLE: &str = r#"
CREATE TABLE IF NOT EXISTS transcriptions (
    id TEXT PRIMARY KEY,
    text TEXT NOT NULL,
    raw_text TEXT,
    duration_seconds REAL,
    created_at TEXT NOT NULL,
    audio_path TEXT,
    is_enhanced INTEGER NOT NULL DEFAULT 0,
    enhancement_prompt TEXT
);
"#;

/// SQL statement to create an index on created_at for efficient time-based queries.
pub const CREATE_TRANSCRIPTIONS_CREATED_AT_INDEX: &str = r#"
CREATE INDEX IF NOT EXISTS idx_transcriptions_created_at ON transcriptions(created_at);
"#;

/// SQL statement to create an index on is_enhanced for filtering.
pub const CREATE_TRANSCRIPTIONS_IS_ENHANCED_INDEX: &str = r#"
CREATE INDEX IF NOT EXISTS idx_transcriptions_is_enhanced ON transcriptions(is_enhanced);
"#;

/// SQL statements to add metadata columns (v2 migration).
pub const ALTER_ADD_TRANSCRIPTION_MODEL_NAME: &str =
    "ALTER TABLE transcriptions ADD COLUMN transcription_model_name TEXT;";

pub const ALTER_ADD_TRANSCRIPTION_DURATION: &str =
    "ALTER TABLE transcriptions ADD COLUMN transcription_duration_seconds REAL;";

pub const ALTER_ADD_ENHANCEMENT_MODEL_NAME: &str =
    "ALTER TABLE transcriptions ADD COLUMN enhancement_model_name TEXT;";

pub const ALTER_ADD_ENHANCEMENT_DURATION: &str =
    "ALTER TABLE transcriptions ADD COLUMN enhancement_duration_seconds REAL;";

/// SQL statement to create the trash table (v3 migration).
///
/// Snapshots the full `transcriptions` row plus quarantine metadata so
/// the entry can be fully restored.
pub const CREATE_TRASH_TABLE: &str = r#"
CREATE TABLE IF NOT EXISTS trash (
    id TEXT PRIMARY KEY,
    text TEXT NOT NULL,
    raw_text TEXT,
    duration_seconds REAL,
    created_at TEXT NOT NULL,
    audio_path TEXT,
    is_enhanced INTEGER NOT NULL DEFAULT 0,
    enhancement_prompt TEXT,
    transcription_model_name TEXT,
    transcription_duration_seconds REAL,
    enhancement_model_name TEXT,
    enhancement_duration_seconds REAL,
    original_path TEXT,
    deleted_at TEXT NOT NULL,
    audio_moved INTEGER NOT NULL DEFAULT 0
);
"#;

/// Meetings; their audio is found by id, so no path is stored.
pub const CREATE_MEETINGS_TABLE: &str = r#"
CREATE TABLE IF NOT EXISTS meetings (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    started_at TEXT NOT NULL,
    ended_at TEXT
)
"#;

/// Transcript lines of a meeting, timed in seconds from its start.
pub const CREATE_MEETING_SEGMENTS_TABLE: &str = r#"
CREATE TABLE IF NOT EXISTS meeting_segments (
    id INTEGER PRIMARY KEY,
    meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
    track TEXT NOT NULL CHECK (track IN ('me', 'them')),
    start_seconds REAL NOT NULL,
    end_seconds REAL NOT NULL,
    text TEXT NOT NULL
)
"#;

pub const CREATE_MEETING_SEGMENTS_INDEX: &str = "CREATE INDEX IF NOT EXISTS idx_meeting_segments ON meeting_segments(meeting_id, start_seconds)";
