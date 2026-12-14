//! Versioned notes for caption snapshots. Edits never change shared caption revisions.
use super::{DocumentType, HashSet, NoteSection, TranscriptStore};
use crate::{
    history::HistoryError,
    live::SavedSession,
    minutes::{Draft, Kind},
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(unix, derive(rmcp::schemars::JsonSchema))]
#[cfg_attr(unix, schemars(crate = "rmcp::schemars"))]
pub struct NoteEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<NoteSection>,
    pub kind: Kind,
    pub sequence: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related_sequences: Vec<u64>,
    pub text: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub due: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct NoteBody {
    #[serde(default, skip_serializing_if = "DocumentType::is_meeting")]
    pub document_type: DocumentType,
    pub title: String,
    pub date: String,
    pub attendees: String,
    pub entries: Vec<NoteEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NoteVersion {
    pub edition: i64,
    pub created_at: i64,
    pub origin: String,
    pub refinement: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correction: Option<i64>,
    pub missed: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unverified: Vec<crate::minutes::Missed>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub speakers: std::collections::BTreeMap<u64, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roster_attendees: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub bookmarks: std::collections::BTreeSet<u64>,
    pub body: NoteBody,
}

pub(super) fn timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub(super) fn migrate(db: &Connection) -> Result<(), HistoryError> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS note_versions(
        number INTEGER NOT NULL REFERENCES library_items(number) ON DELETE CASCADE,
        edition INTEGER NOT NULL, data TEXT NOT NULL, PRIMARY KEY(number,edition)
    );
    CREATE TABLE IF NOT EXISTS library_labels(
        number INTEGER PRIMARY KEY REFERENCES library_items(number) ON DELETE CASCADE,
        folder TEXT NOT NULL,tags TEXT NOT NULL,favorite INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS library_trash(
        number INTEGER PRIMARY KEY,live_id TEXT UNIQUE NOT NULL,title TEXT NOT NULL,deleted_at INTEGER NOT NULL,record TEXT NOT NULL
    );")?;
    Ok(())
}

pub(super) fn check_revision(
    db: &Connection,
    number: i64,
    revision: i64,
) -> Result<(), HistoryError> {
    db.query_row(
        "SELECT 1 FROM library_items WHERE number=?1 AND live_revision=?2 AND live_id IS NOT NULL",
        params![number, revision],
        |_| Ok(()),
    )
    .optional()?
    .ok_or(HistoryError::Conflict)
}

impl NoteBody {
    pub(super) fn validate(&self, session: &SavedSession) -> Result<(), HistoryError> {
        if session.summary.finished_at.is_none()
            || self.title.trim().is_empty()
            || self.title.chars().count() > 240
            || self.attendees.chars().count() > 4000
            || self.entries.len() > 10000
            || (!self.date.is_empty() && !valid_date(&self.date))
        {
            return Err(HistoryError::Invalid);
        }
        let ids: HashSet<_> = session.captions.iter().map(|c| c.sequence).collect();
        for entry in &self.entries {
            if entry.section.is_some_and(|section| {
                entry.kind != Kind::Summary || !section.valid_for(self.document_type)
            }) {
                return Err(HistoryError::Invalid);
            }
            if entry.sequence.is_some_and(|s| !ids.contains(&s))
                || entry.related_sequences.len() > 8
                || entry
                    .related_sequences
                    .iter()
                    .any(|n| !ids.contains(n) || entry.sequence.is_none_or(|primary| primary == *n))
                || entry.related_sequences.iter().collect::<HashSet<_>>().len()
                    != entry.related_sequences.len()
                || entry.text.trim().is_empty()
                || entry.text.len() > 32000
                || entry.owner.len() > 2000
                || entry.due.len() > 2000
            {
                return Err(HistoryError::Invalid);
            }
        }
        Ok(())
    }
}

pub(super) fn valid_date(date: &str) -> bool {
    let Ok([y, m, d]): Result<[u32; 3], _> = date
        .split('-')
        .map(|s| s.parse::<u32>().unwrap_or(0))
        .collect::<Vec<_>>()
        .try_into()
    else {
        return false;
    };
    let days = match m {
        4 | 6 | 9 | 11 => 30,
        2 => {
            if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) {
                29
            } else {
                28
            }
        }
        1..=12 => 31,
        _ => 0,
    };
    y > 0 && d > 0 && d <= days && date.len() == 10 && date == format!("{y:04}-{m:02}-{d:02}")
}

impl NoteEntry {
    pub(super) fn evidence(&self) -> impl Iterator<Item = u64> + '_ {
        self.related_sequences.iter().copied().chain(self.sequence)
    }
}

fn related(item: &crate::minutes::Item) -> Vec<u64> {
    let primary = item.segment_id.parse::<u64>().ok();
    let mut ids = item.related_sequences.clone();
    for fact in [&item.support, &item.owner, &item.due]
        .into_iter()
        .flatten()
    {
        if let Ok(n) = fact.segment_id.parse::<u64>() {
            if Some(n) != primary && !ids.contains(&n) {
                ids.push(n);
            }
        }
    }
    ids
}

pub(super) fn from_draft(
    draft: &Draft,
    title: String,
    date: String,
    refinement: Option<i64>,
) -> NoteVersion {
    let entries = draft
        .items
        .iter()
        .map(|item| NoteEntry {
            section: None,
            kind: item.kind,
            sequence: item.segment_id.parse().ok(),
            related_sequences: related(item),
            text: item.text.clone(),
            owner: item
                .owner
                .as_ref()
                .map(|v| v.text.clone())
                .unwrap_or_default(),
            due: item
                .due
                .as_ref()
                .map(|v| v.text.clone())
                .unwrap_or_default(),
        })
        .collect();
    NoteVersion {
        edition: 1,
        created_at: timestamp(),
        origin: draft.model.clone(),
        refinement,
        correction: None,
        missed: draft.missed.len(),
        unverified: draft.missed.clone(),
        speakers: Default::default(),
        roster_attendees: None,
        bookmarks: Default::default(),
        body: NoteBody {
            document_type: DocumentType::Meeting,
            title,
            date,
            attendees: String::new(),
            entries,
        },
    }
}

pub(super) fn current(db: &Connection, number: i64) -> Result<Option<NoteVersion>, HistoryError> {
    let data: Option<String> = db
        .query_row(
            "SELECT data FROM note_versions WHERE number=?1 ORDER BY edition DESC LIMIT 1",
            [number],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(json) = data {
        return serde_json::from_str(&json)
            .map(Some)
            .map_err(|_| HistoryError::Invalid);
    }
    // Older builds kept only the most recent generated draft.
    let legacy: Option<(String, String, String, i64)> = db
        .query_row(
            "SELECT m.draft,l.title,date(l.created_at/1000,'unixepoch','localtime'),l.created_at
         FROM library_minutes m JOIN library_items l ON l.number=m.number WHERE m.number=?1",
            [number],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    legacy
        .map(|(json, title, date, created)| {
            let draft = serde_json::from_str(&json).map_err(|_| HistoryError::Invalid)?;
            let mut version = from_draft(&draft, title, date, None);
            version.created_at = created;
            Ok(version)
        })
        .transpose()
}

pub(super) fn insert(
    db: &Connection,
    number: i64,
    version: &NoteVersion,
) -> Result<(), HistoryError> {
    db.execute(
        "INSERT INTO note_versions(number,edition,data) VALUES(?1,?2,?3)",
        params![
            number,
            version.edition,
            serde_json::to_string(version).map_err(|_| HistoryError::Invalid)?
        ],
    )?;
    Ok(())
}

pub(super) fn append(
    db: &Connection,
    number: i64,
    revision: i64,
    base: i64,
    mut next: NoteVersion,
) -> Result<NoteVersion, HistoryError> {
    check_revision(db, number, revision)?;
    let prior = current(db, number)?;
    if prior.as_ref().map_or(0, |v| v.edition) != base {
        return Err(HistoryError::Conflict);
    }
    if let Some(prior) = prior.filter(|v| v.edition == 1) {
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM note_versions WHERE number=?1)",
            [number],
            |r| r.get::<_, bool>(0),
        )? {
            insert(db, number, &prior)?;
        }
    }
    next.edition = base.checked_add(1).ok_or(HistoryError::Invalid)?;
    next.created_at = timestamp();
    insert(db, number, &next)?;
    Ok(next)
}

enum Source {
    Manual,
    Imported(Option<i64>),
}
impl TranscriptStore {
    pub fn note_versions(
        &self,
        number: i64,
        revision: i64,
    ) -> Result<Vec<NoteVersion>, HistoryError> {
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        check_revision(&tx, number, revision)?;
        let mut stmt =
            tx.prepare("SELECT data FROM note_versions WHERE number=?1 ORDER BY edition DESC")?;
        let mut versions = Vec::new();
        for row in stmt.query_map([number], |r| r.get::<_, String>(0))? {
            versions.push(serde_json::from_str(&row?).map_err(|_| HistoryError::Invalid)?);
        }
        if versions.is_empty() {
            versions.extend(current(&tx, number)?);
        }
        Ok(versions)
    }
    pub fn save_note(
        &self,
        number: i64,
        revision: i64,
        base: i64,
        body: NoteBody,
    ) -> Result<NoteVersion, HistoryError> {
        self.save_version(number, revision, base, body, Source::Manual)
    }

    pub fn save_imported_note(
        &self,
        number: i64,
        revision: i64,
        base: i64,
        body: NoteBody,
        correction: Option<i64>,
    ) -> Result<NoteVersion, HistoryError> {
        if body.entries.is_empty() || body.entries.iter().any(|e| e.sequence.is_none()) {
            return Err(HistoryError::Invalid);
        }
        self.save_version(number, revision, base, body, Source::Imported(correction))
    }

    fn save_version(
        &self,
        number: i64,
        revision: i64,
        base: i64,
        body: NoteBody,
        source: Source,
    ) -> Result<NoteVersion, HistoryError> {
        body.validate(&self.live_library_snapshot(number, Some(revision))?.session)?;
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_revision(&tx, number, revision)?;
        // The previous edition is only a concurrency guard for a pasted draft.
        // Never inherit its correction, missed ranges or refinement.
        let (origin, prior, correction) = match source {
            Source::Manual => {
                let prior = current(&tx, number)?;
                let correction = prior.as_ref().and_then(|v| v.correction);
                ("직접 편집", prior, correction)
            }
            Source::Imported(correction) => {
                if let Some(c) = correction {
                    if c <= 0 || super::edits::head(&tx, number)? != c {
                        return Err(HistoryError::Conflict);
                    }
                }
                ("Codex 초안 검토", None, correction)
            }
        };
        let mut next = NoteVersion {
            edition: 0,
            created_at: 0,
            origin: origin.into(),
            missed: prior.as_ref().map_or(0, |v| v.missed),
            unverified: prior
                .as_ref()
                .map(|v| v.unverified.clone())
                .unwrap_or_default(),
            correction,
            speakers: Default::default(),
            roster_attendees: prior
                .as_ref()
                .and_then(|v| v.roster_attendees.clone())
                .filter(|names| names == &body.attendees),
            refinement: prior.and_then(|v| v.refinement),
            bookmarks: Default::default(),
            body,
        };
        let roster = super::participants::read(&tx, number)?;
        roster.credit(&mut next);
        let id: String = tx.query_row(
            "SELECT live_id FROM library_items WHERE number=?1",
            [number],
            |r| r.get(0),
        )?;
        let marks: HashSet<_> = super::bookmarks::list(&tx, &id)?.into_iter().collect();
        next.bookmarks = next
            .body
            .entries
            .iter()
            .flat_map(NoteEntry::evidence)
            .filter(|n| marks.contains(n))
            .collect();
        if !roster.people.is_empty() && next.body.attendees == roster.attendees() {
            next.roster_attendees = Some(next.body.attendees.clone());
        }
        let saved = append(&tx, number, revision, base, next)?;
        tx.commit()?;
        Ok(saved)
    }
    pub(super) fn note_version(
        &self,
        number: i64,
        revision: i64,
        edition: i64,
    ) -> Result<NoteVersion, HistoryError> {
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        check_revision(&tx, number, revision)?;
        let raw: Option<String> = tx
            .query_row(
                "SELECT data FROM note_versions WHERE number=?1 AND edition=?2",
                params![number, edition],
                |r| r.get(0),
            )
            .optional()?;
        match raw {
            Some(json) => serde_json::from_str(&json).map_err(|_| HistoryError::Invalid),
            None if edition == 1 => current(&tx, number)?
                .filter(|v| v.edition == 1)
                .ok_or(HistoryError::Conflict),
            None => Err(HistoryError::Conflict),
        }
    }
    pub fn restore_note(
        &self,
        number: i64,
        revision: i64,
        base: i64,
        edition: i64,
    ) -> Result<NoteVersion, HistoryError> {
        let mut prior = self.note_version(number, revision, edition)?;
        prior.origin = format!("버전 {edition} 복원");
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let saved = append(&tx, number, revision, base, prior)?;
        tx.commit()?;
        Ok(saved)
    }
}

#[cfg(test)]
mod speaker_tests {
    use super::*;
    #[test]
    fn assignment_and_deadline_citations_keep_distinct_sources() {
        let draft:Draft=serde_json::from_value(serde_json::json!({
    "model":"local","model_sha256":"","prompt_sha256":"","runtime_version":"",
    "items":[{"kind":"action","line":2,"segment_id":"5","text":"올려 주세요.",
       "owner":{"segment_id":"1","text":"김하나"},"support":{"segment_id":"1","text":"김하나 매니저가"},
       "due":{"segment_id":"7","text":"수요일까지"}}]})).unwrap();
        let version = from_draft(&draft, "회의".into(), "".into(), None);
        assert_eq!(version.body.entries[0].related_sequences, [1, 7]);
    }
}
