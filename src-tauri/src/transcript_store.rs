use crate::{
    history::{Cursor, HistoryError},
    transcription::TranscriptDraft,
};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
pub(crate) mod agent;
pub use agent::{AgentOptions, AgentView};
mod bookmarks;
mod meeting_glossary;
mod suggestions;
pub use suggestions::TermSuggestion;
mod caption_jobs;
mod catalog;
mod participants;
pub use participants::{Participant, Roster};
mod technical_review;
pub use technical_review::{TechnicalLine, TechnicalReview, TECHNICAL_GLOSSARY};
mod edits;
pub use edits::{
    CaptionChange, CaptionEdit, CaptionEdits, CaptionIssue, CaptionQuality, EditTarget,
};
mod document;
pub use document::{DocumentType, NoteSection};
mod export_names;
mod report;
pub use catalog::{
    DocumentStatus, Imported, Labels, LibraryDraft, LibraryFilter, Listed, ListedDocument,
    TrashItem,
};
pub use report::{MeetingReport, ReportOptions};
mod notes;
mod outline;
pub use notes::{NoteBody, NoteEntry, NoteVersion};
pub use outline::NoteView;
mod refinements;
pub use refinements::{RefinedLine, RefinementEdition};
mod library;
pub use caption_jobs::CaptionJobs;
mod minutes;
pub(crate) mod sharing;
mod translations;
pub use library::{
    CaptionExportFormat, CaptionSaveReceipt, LibraryCaptionCursor, LibraryCaptionPage,
    LibraryCitation, LibraryCitationResolution, LibraryCursor, LibraryItem, LibrarySnapshot,
};
pub use minutes::{MinutesEdition, StoredMinutes};
pub use sharing::{DraftApproval, DraftRequest, DraftTarget, IncomingDraft, LibrarySharing};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

pub type Edits = BTreeMap<String, String>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Speakers {
    pub names: BTreeMap<String, String>,
    pub assignments: BTreeMap<String, String>,
}

impl Speakers {
    fn decode(data: Option<String>) -> Result<Self, HistoryError> {
        match data {
            Some(json) => serde_json::from_str(&json).map_err(|_| HistoryError::Invalid),
            None => Ok(Self::default()),
        }
    }

    fn validate(&self, segments: &HashSet<&str>) -> Result<(), HistoryError> {
        let assigned: HashSet<_> = self.assignments.values().collect();
        if self.names.len() != assigned.len()
            || self
                .assignments
                .keys()
                .any(|id| !segments.contains(id.as_str()))
            || self.names.iter().any(|(id, name)| {
                !assigned.contains(id)
                    || uuid::Uuid::parse_str(id).is_err()
                    || name.is_empty()
                    || name.trim() != name
                    || name.chars().any(char::is_control)
            })
        {
            return Err(HistoryError::Invalid);
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct TranscriptStore {
    path: PathBuf,
}

#[derive(Serialize, Debug)]
pub struct Saved {
    pub draft: TranscriptDraft,
    pub edits: Edits,
    pub speakers: Speakers,
    pub created_at: i64,
    pub updated_at: i64,
    pub revision: i64,
    pub first_revision: i64,
}
#[derive(Serialize, Debug)]
pub struct TranscriptRevision {
    pub edits: Edits,
    pub speakers: Speakers,
    pub saved_at: i64,
}
#[derive(Serialize)]
pub struct Summary {
    pub id: String,
    pub name: String,
    pub model: String,
    pub created_at: i64,
    pub revision: i64,
}

impl TranscriptStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
    fn conn(&self) -> Result<rusqlite::Connection, HistoryError> {
        let mut db = crate::local_db::connect(&self.path)?;
        db.execute_batch("PRAGMA foreign_keys=ON;
        CREATE TABLE IF NOT EXISTS transcripts(
            id TEXT PRIMARY KEY NOT NULL,name TEXT NOT NULL, model TEXT NOT NULL, draft TEXT NOT NULL, edits TEXT NOT NULL,
            created_at INTEGER NOT NULL,updated_at INTEGER NOT NULL,revision INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS transcript_revisions(
            transcript_id TEXT NOT NULL REFERENCES transcripts(id) ON DELETE CASCADE,
            revision INTEGER NOT NULL, saved_at INTEGER NOT NULL, edits TEXT NOT NULL,
            PRIMARY KEY(transcript_id, revision)
        );
        CREATE TABLE IF NOT EXISTS transcript_speakers(
            transcript_id TEXT NOT NULL REFERENCES transcripts(id) ON DELETE CASCADE,
            revision INTEGER NOT NULL, data TEXT NOT NULL,
            PRIMARY KEY(transcript_id, revision)
        );
        CREATE TABLE IF NOT EXISTS meeting_minutes(
            transcript_id TEXT NOT NULL REFERENCES transcripts(id) ON DELETE CASCADE,
            edition INTEGER NOT NULL, revision INTEGER NOT NULL, created_at INTEGER NOT NULL,
            draft TEXT NOT NULL, PRIMARY KEY(transcript_id, edition)
        );
        CREATE TABLE IF NOT EXISTS transcript_translations(
            transcript_id TEXT NOT NULL REFERENCES transcripts(id) ON DELETE CASCADE,
            direction TEXT NOT NULL, segment_id TEXT NOT NULL, source_hash TEXT NOT NULL,
            text TEXT NOT NULL,
            PRIMARY KEY(transcript_id, direction, segment_id, source_hash)
        );")?;
        library::migrate(&mut db)?;
        notes::migrate(&db)?;
        edits::migrate(&db)?;
        technical_review::migrate(&db)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS caption_bookmarks(
              session_id TEXT NOT NULL,sequence INTEGER NOT NULL,PRIMARY KEY(session_id,sequence)
            ) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS bookmark_versions(
              number INTEGER PRIMARY KEY REFERENCES library_items(number) ON DELETE CASCADE,
              version INTEGER NOT NULL
            );
            CREATE TRIGGER IF NOT EXISTS version_added_bookmark AFTER INSERT ON caption_bookmarks
            BEGIN
              INSERT INTO bookmark_versions(number,version)
              SELECT number,1 FROM library_items WHERE live_id=NEW.session_id
              ON CONFLICT(number) DO UPDATE SET version=version+1;
            END;
            CREATE TRIGGER IF NOT EXISTS version_removed_bookmark AFTER DELETE ON caption_bookmarks
            BEGIN
              INSERT INTO bookmark_versions(number,version)
              SELECT number,1 FROM library_items WHERE live_id=OLD.session_id
              ON CONFLICT(number) DO UPDATE SET version=version+1;
            END;
            CREATE TABLE IF NOT EXISTS meeting_glossaries(
              session_id TEXT PRIMARY KEY,glossary TEXT NOT NULL
            ) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS caption_rosters(
              number INTEGER PRIMARY KEY REFERENCES library_items(number) ON DELETE CASCADE,
              data TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS caption_refinements(
           number INTEGER NOT NULL REFERENCES library_items(number) ON DELETE CASCADE,
           edition INTEGER NOT NULL, original_hash BLOB NOT NULL, source_revision INTEGER NOT NULL,
           model TEXT NOT NULL, created_at INTEGER NOT NULL, review_count INTEGER NOT NULL,
           corrected_count INTEGER NOT NULL, results TEXT NOT NULL,
           PRIMARY KEY(number, edition)
        );",
        )?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS library_minutes(
            number INTEGER PRIMARY KEY REFERENCES library_items(number) ON DELETE CASCADE,
            draft TEXT NOT NULL);
            CREATE TRIGGER IF NOT EXISTS invalidate_caption_notes AFTER UPDATE OF live_snapshot ON library_items
            WHEN OLD.live_snapshot IS NOT NEW.live_snapshot
            BEGIN DELETE FROM library_minutes WHERE number=NEW.number; END;")?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS stopped_autosaves(live_id TEXT PRIMARY KEY);
        CREATE TRIGGER IF NOT EXISTS stop_deleted_autosave BEFORE DELETE ON library_items
        WHEN OLD.live_id IS NOT NULL
        BEGIN INSERT OR IGNORE INTO stopped_autosaves VALUES(OLD.live_id); END;",
        )?;
        Ok(db)
    }
    pub fn list(&self, cursor: Option<&Cursor>) -> Result<Vec<Summary>, HistoryError> {
        if !self.path.try_exists()? {
            return Ok(vec![]);
        }
        let db = self.conn()?;
        let mut stmt=db.prepare("SELECT id,name,model,created_at,revision FROM transcripts WHERE (? IS NULL OR (created_at,id)<(?1,?2)) ORDER BY created_at DESC,id DESC LIMIT 25")?;
        let rows = stmt
            .query_map(
                params![cursor.map(|c| c.created_at), cursor.map(|c| &c.id)],
                |r| {
                    Ok(Summary {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        model: r.get(2)?,
                        created_at: r.get(3)?,
                        revision: r.get(4)?,
                    })
                },
            )?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }
    pub fn open(&self, id: &str) -> Result<Saved, HistoryError> {
        if !self.path.try_exists()? {
            return Err(HistoryError::Conflict);
        }
        Self::read(&self.conn()?, id)?.ok_or(HistoryError::Conflict)
    }
    fn read(db: &rusqlite::Connection, id: &str) -> Result<Option<Saved>, HistoryError> {
        let row = db
            .query_row(
                "SELECT draft,edits,created_at,updated_at,revision,
                   COALESCE((SELECT MIN(revision) FROM transcript_revisions WHERE transcript_id=?1), revision),
                   (SELECT data FROM transcript_speakers WHERE transcript_id=?1 AND revision=transcripts.revision)
                 FROM transcripts WHERE id=?1",
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .optional()?;
        row.map(
            |(draft, edits, created_at, updated_at, revision, first_revision, speakers)| {
                Ok(Saved {
                    draft: serde_json::from_str(&draft).map_err(|_| HistoryError::Invalid)?,
                    edits: serde_json::from_str(&edits).map_err(|_| HistoryError::Invalid)?,
                    speakers: Speakers::decode(speakers)?,
                    created_at,
                    updated_at,
                    revision,
                    first_revision,
                })
            },
        )
        .transpose()
    }
    pub fn revision(&self, id: &str, revision: i64) -> Result<TranscriptRevision, HistoryError> {
        if !self.path.try_exists()? {
            return Err(HistoryError::Conflict);
        }
        Self::read_revision(&self.conn()?, id, revision)
    }
    fn read_revision(
        db: &rusqlite::Connection,
        id: &str,
        revision: i64,
    ) -> Result<TranscriptRevision, HistoryError> {
        let (edits, saved_at, speakers): (String, i64, Option<String>) = db.query_row(
            "SELECT edits,saved_at,(SELECT data FROM transcript_speakers WHERE transcript_id=?1 AND revision=?2)
             FROM (SELECT edits,updated_at AS saved_at FROM transcripts WHERE id=?1 AND revision=?2
                   UNION ALL SELECT edits,saved_at FROM transcript_revisions WHERE transcript_id=?1 AND revision=?2)",
            params![id, revision],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).optional()?.ok_or(HistoryError::Conflict)?;
        Ok(TranscriptRevision {
            edits: serde_json::from_str(&edits).map_err(|_| HistoryError::Invalid)?,
            speakers: Speakers::decode(speakers)?,
            saved_at,
        })
    }
    pub fn save(
        &self,
        draft: &TranscriptDraft,
        edits: &Edits,
        expected: Option<i64>,
    ) -> Result<Saved, HistoryError> {
        self.save_with_speakers(draft, edits, None, expected)
    }
    /// Omitted assignments preserve the last saved speakers. An explicit empty
    /// snapshot removes all assignments in the new revision.
    pub fn save_with_speakers(
        &self,
        draft: &TranscriptDraft,
        edits: &Edits,
        speakers: Option<&Speakers>,
        expected: Option<i64>,
    ) -> Result<Saved, HistoryError> {
        let mut ids = HashSet::new();
        if uuid::Uuid::parse_str(&draft.id).is_err()
            || draft.source_name.is_empty()
            || draft.model.is_empty()
            || draft.audio_sha256.len() != 64
            || !draft.audio_sha256.bytes().all(|c| c.is_ascii_hexdigit())
            || draft.segments.iter().any(|s| {
                s.id.is_empty()
                    || !ids.insert(s.id.as_str())
                    || s.start_ms >= s.end_ms
                    || s.end_ms > draft.duration_ms
            })
            || edits.keys().any(|id| !ids.contains(id.as_str()))
        {
            return Err(HistoryError::Invalid);
        }
        if let Some(initial) = draft.diarization.as_ref().and_then(|d| d.speakers()) {
            initial.validate(&ids)?;
        }
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        let changes = serde_json::to_string(edits).map_err(|_| HistoryError::Invalid)?;
        let previous = Self::read(&tx, &draft.id)?;
        let empty = Speakers::default();
        let speakers = speakers
            .or_else(|| previous.as_ref().map(|p| &p.speakers))
            .or_else(|| draft.diarization.as_ref().and_then(|d| d.speakers()))
            .unwrap_or(&empty);
        speakers.validate(&ids)?;
        match &previous {
            Some(saved) => {
                if &saved.draft != draft {
                    return Err(HistoryError::Invalid);
                }
                if &saved.edits == edits && &saved.speakers == speakers {
                    return previous.ok_or(HistoryError::Conflict);
                }
                if Some(saved.revision) != expected {
                    return Err(HistoryError::Conflict);
                }
                tx.execute(
                    "INSERT INTO transcript_revisions(transcript_id,revision,saved_at,edits)
                     SELECT id,revision,updated_at,edits FROM transcripts WHERE id=?1",
                    [&draft.id],
                )?;
                tx.execute(
                    "UPDATE transcripts SET edits=?1,updated_at=?2,revision=revision+1 WHERE id=?3",
                    params![changes, now, draft.id],
                )?;
            }
            None if expected.is_none() => {
                let original = serde_json::to_string(draft).map_err(|_| HistoryError::Invalid)?;
                tx.execute("INSERT INTO transcripts(id,name,model,draft,edits,created_at,updated_at,revision) VALUES(?1,?2,?3,?4,?5,?6,?6,1)",params![draft.id,draft.source_name,draft.model,original,changes,now])?;
            }
            None => return Err(HistoryError::Conflict),
        }
        if !speakers.assignments.is_empty() {
            let data = serde_json::to_string(speakers).map_err(|_| HistoryError::Invalid)?;
            tx.execute(
                "INSERT INTO transcript_speakers(transcript_id,revision,data)
                 SELECT id,revision,?2 FROM transcripts WHERE id=?1",
                params![draft.id, data],
            )?;
        }
        let record = Self::read(&tx, &draft.id)?.ok_or(HistoryError::Conflict)?;
        tx.commit()?;
        Ok(record)
    }
    pub fn delete(&self, id: &str, revision: i64) -> Result<(), HistoryError> {
        if !self.path.try_exists()?
            || self.conn()?.execute(
                "DELETE FROM transcripts WHERE id=?1 AND revision=?2",
                params![id, revision],
            )? == 0
        {
            return Err(HistoryError::Conflict);
        }
        Ok(())
    }
}
