//! A bookmark is a private pair of session ID and confirmed sequence.
//! Live and library views use the same rows, independent of snapshot revisions.
use super::{notes, TranscriptStore};
use crate::{
    history::HistoryError,
    live::{LiveHistory, SavedSession},
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::collections::HashSet;

type Result<T> = std::result::Result<T, HistoryError>;

// Monotonic for a library item even if the same set of stars is restored
// between two agent requests. No extra work while captions are being captured.
pub(super) fn version(db: &Connection, number: i64) -> Result<i64> {
    Ok(db
        .query_row(
            "SELECT version FROM bookmark_versions WHERE number=?1",
            [number],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

pub(super) fn list(db: &Connection, id: &str) -> Result<Vec<u64>> {
    let mut query =
        db.prepare("SELECT sequence FROM caption_bookmarks WHERE session_id=?1 ORDER BY sequence")?;
    let ids = query
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}
pub(super) fn visible(db: &Connection, session: &SavedSession) -> Result<Vec<u64>> {
    let mut ids = list(db, &session.summary.id)?;
    if !ids.is_empty() {
        let present: HashSet<_> = session.captions.iter().map(|c| c.sequence).collect();
        ids.retain(|n| present.contains(n));
    }
    Ok(ids)
}
pub(super) fn change(db: &Connection, id: &str, seq: u64, marked: bool) -> Result<()> {
    let sql = if marked {
        "INSERT OR IGNORE INTO caption_bookmarks(session_id,sequence) VALUES(?1,?2)"
    } else {
        "DELETE FROM caption_bookmarks WHERE session_id=?1 AND sequence=?2"
    };
    db.execute(sql, params![id, seq])?;
    Ok(())
}
impl TranscriptStore {
    pub fn marked_live(&self, id: &str) -> Result<Vec<u64>> {
        if !self.path.try_exists()? {
            return Ok(vec![]);
        }
        list(&self.conn()?, id)
    }
    pub fn mark_live(&self, history: &LiveHistory, id: &str, seq: u64, marked: bool) -> Result<()> {
        if !history.has_caption(id, seq)? {
            return Err(HistoryError::Conflict);
        }
        change(&self.conn()?, id, seq, marked)
    }
    pub fn marked_library(&self, number: i64, revision: i64) -> Result<Vec<u64>> {
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        notes::check_revision(&tx, number, revision)?;
        let mut query = tx.prepare(
            "SELECT b.sequence FROM library_items l
             JOIN caption_bookmarks b ON b.session_id=l.live_id
             WHERE l.number=?1 AND b.sequence IN (
                SELECT json_extract(value,'$.sequence') FROM json_each(
                    (SELECT live_snapshot FROM library_items WHERE number=?1),'$.captions'))
             ORDER BY b.sequence",
        )?;
        let rows = query
            .query_map([number], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }
    pub fn mark_library(&self, number: i64, revision: i64, seq: u64, marked: bool) -> Result<()> {
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        notes::check_revision(&tx, number, revision)?;
        let id: String = tx
            .query_row(
                "SELECT live_id FROM library_items WHERE number=?1 AND EXISTS(
                SELECT 1 FROM json_each(live_snapshot,'$.captions')
                WHERE json_extract(value,'$.sequence')=?2)",
                params![number, seq],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(HistoryError::Conflict)?;
        change(&tx, &id, seq, marked)?;
        tx.commit()?;
        Ok(())
    }
}
