//! Private links to local glossary IDs. None follows the user's default;
//! an empty ID explicitly opts this meeting out. No terms enter a shared snapshot.
use super::{notes, TranscriptStore};
use crate::{history::HistoryError, live::LiveHistory};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
type Result<T> = std::result::Result<T, HistoryError>;

pub(super) fn read(db: &Connection, id: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT glossary FROM meeting_glossaries WHERE session_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()?)
}
pub(super) fn write(db: &Connection, id: &str, value: Option<&str>) -> Result<()> {
    if let Some(name) = value {
        if name.len() > 128
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        {
            return Err(HistoryError::Invalid);
        }
        db.execute(
            "INSERT INTO meeting_glossaries(session_id,glossary) VALUES(?1,?2)
            ON CONFLICT(session_id) DO UPDATE SET glossary=excluded.glossary",
            params![id, name],
        )?;
    } else {
        db.execute("DELETE FROM meeting_glossaries WHERE session_id=?1", [id])?;
    }
    Ok(())
}
fn lookup(db: &Connection, number: i64, revision: i64) -> Result<String> {
    notes::check_revision(db, number, revision)?;
    Ok(db.query_row(
        "SELECT live_id FROM library_items WHERE number=?1",
        [number],
        |r| r.get(0),
    )?)
}

impl TranscriptStore {
    pub fn remember_live_glossary(
        &self,
        history: &LiveHistory,
        id: &str,
        glossary: &str,
    ) -> Result<()> {
        if !history.has_session(id)? {
            return Err(HistoryError::Conflict);
        }
        write(&self.conn()?, id, Some(glossary))
    }

    pub fn meeting_glossary(&self, number: i64, revision: i64) -> Result<Option<String>> {
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        read(&tx, &lookup(&tx, number, revision)?)
    }

    pub fn set_meeting_glossary(
        &self,
        number: i64,
        revision: i64,
        glossary: Option<&str>,
    ) -> Result<()> {
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        write(&tx, &lookup(&tx, number, revision)?, glossary)?;
        tx.commit()?;
        Ok(())
    }
    pub fn forget_unarchived_preferences(&self, id: &str) -> Result<()> {
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let archived: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM library_items WHERE live_id=?1
             UNION ALL SELECT 1 FROM library_trash WHERE live_id=?1)",
            [id],
            |row| row.get(0),
        )?;
        if !archived {
            tx.execute("DELETE FROM caption_bookmarks WHERE session_id=?1", [id])?;
            write(&tx, id, None)?;
        }
        tx.commit()?;
        Ok(())
    }
}
