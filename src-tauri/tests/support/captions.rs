use malimana::{
    live::LiveHistory,
    transcript_store::{LibraryItem, TranscriptStore},
};
use rusqlite::{params, Connection};
use std::path::Path;

pub fn saved_caption(dir: &Path, store: &TranscriptStore, name: &str) -> LibraryItem {
    let path = dir.join("live-captions.sqlite3");
    let id = uuid::Uuid::new_v4().to_string();
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS live_sessions (
            id TEXT PRIMARY KEY, created_at INTEGER, finished_at INTEGER,
            incomplete INTEGER, options TEXT
        );
        CREATE TABLE IF NOT EXISTS live_captions (
            session_id TEXT, sequence INTEGER, input TEXT, end_ms INTEGER,
            original TEXT, translation TEXT, translation_error TEXT,
            PRIMARY KEY(session_id, sequence)
        );",
    )
    .unwrap();
    db.execute(
        "INSERT INTO live_sessions VALUES(?1, 10, 20, 0, ?2)",
        params![
            id,
            r#"{"source":"both","direction":"ko-en","engine":"whisper_small"}"#
        ],
    )
    .unwrap();
    db.execute(
        "INSERT INTO live_captions VALUES(?1, 1, ?2, 1500, ?3, ?4, NULL)",
        params![id, r#""system""#, name, "Please review the packet loss."],
    )
    .unwrap();
    db.execute(
        "INSERT INTO live_captions VALUES(?1, 2, ?2, 2500, ?3, NULL, NULL)",
        params![id, r#""microphone""#, "알겠습니다."],
    )
    .unwrap();
    store
        .save_live_to_library(&LiveHistory::new(path), &id)
        .unwrap()
}
