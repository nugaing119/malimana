//! Organization is private to this Mac. A trash/backup record contains only
//! saved captions and their derivatives, never credentials or sharing grants.
use super::{
    library::read_item, notes, DocumentType, LibraryCursor, LibraryItem, NoteVersion, RefinedLine,
    TranscriptStore,
};
use crate::{history::HistoryError, live::SavedSession, minutes::Draft};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

#[derive(Default, Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct Labels {
    pub folder: String,
    pub tags: Vec<String>,
    pub favorite: bool,
}
#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DocumentStatus {
    #[default]
    #[serde(rename = "")]
    All,
    Captions,
    Waiting,
    Arrived,
    Completed,
}

impl DocumentStatus {
    fn key(self) -> &'static str {
        match self {
            Self::All => "",
            Self::Captions => "captions",
            Self::Waiting => "waiting",
            Self::Arrived => "arrived",
            Self::Completed => "completed",
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct LibraryFilter {
    pub scope: String,
    pub folder: String,
    pub tag: String,
    pub favorite: bool,
    pub from: String,
    pub to: String,
    pub document_status: DocumentStatus,
    pub document_type: Option<DocumentType>,
    // Never take draft state from a webview, disk or a backup.
    #[serde(skip)]
    pub draft: Option<LibraryDraft>,
}

pub struct LibraryDraft {
    number: i64,
    revision: i64,
    kind: Option<DocumentType>,
    ready: bool,
}

impl LibraryFilter {
    pub(super) fn has_conditions(&self) -> bool {
        self.favorite
            || !self.folder.is_empty()
            || !self.tag.is_empty()
            || !self.from.is_empty()
            || !self.to.is_empty()
            || self.document_status != DocumentStatus::All
            || self.document_type.is_some()
    }
    pub fn with_active_draft(
        mut self,
        sharing: &super::LibrarySharing,
    ) -> Result<Self, HistoryError> {
        if self.document_status != DocumentStatus::Completed
            && (self.document_status != DocumentStatus::All || self.document_type.is_some())
        {
            self.draft = sharing
                .checked_selection(super::sharing::Client::Mcp)?
                .and_then(|share| {
                    share.draft_request.map(|request| LibraryDraft {
                        number: share.number,
                        revision: share.revision,
                        kind: request.document_type,
                        ready: request.ready,
                    })
                });
        }
        Ok(self)
    }

    pub(super) fn filtered_rows<'s>(
        &self,
        stmt: &'s mut rusqlite::Statement<'_>,
        extra: &[(&str, &dyn rusqlite::ToSql)],
    ) -> rusqlite::Result<rusqlite::Rows<'s>> {
        let draft = self.draft.as_ref();
        let kind = |kind: DocumentType| match kind {
            DocumentType::Meeting => "meeting",
            DocumentType::Education => "education",
            DocumentType::Lecture => "lecture",
        };
        let params = rusqlite::named_params! {
            ":folder": &self.folder, ":tag":&self.tag, ":favorite":self.favorite,
            ":from_date":&self.from, ":to_date":&self.to,
            ":status":self.document_status.key(), ":kind":self.document_type.map(kind),
            ":draft_number":draft.map(|d|d.number), ":draft_revision":draft.map(|d|d.revision),
            ":draft_kind":draft.and_then(|d|d.kind).map(kind),
            ":draft_status":draft.map(|d|if d.ready{"arrived"}else{"waiting"}),
        };
        stmt.query([params, extra].concat().as_slice())
    }
}

// Both record and caption searches narrow the candidate set before paging.
// A delivered draft and the latest saved edition can have different types.
pub(super) const FILTERED_RECORDS: &str = "WITH catalog AS (
    SELECT l.number,l.title,l.created_at,l.transcript_id,l.live_revision,l.live_snapshot,
      COALESCE(NULLIF(json_extract(v.data,'$.body.date'),''),date(l.created_at/1000,'unixepoch','localtime'),'') meeting_date,
      v.data,m.draft,COALESCE(v.edition,CASE WHEN m.draft IS NOT NULL THEN 1 END) edition,
      CASE WHEN v.edition IS NOT NULL OR m.draft IS NOT NULL
        THEN COALESCE(json_extract(v.data,'$.body.document_type'),'meeting') END saved_type,
      CASE WHEN l.number=:draft_number AND l.live_revision=:draft_revision THEN :draft_status END draft_state
    FROM library_items l LEFT JOIN library_labels a ON l.number=a.number
      LEFT JOIN note_versions v ON v.number=l.number AND v.edition=(SELECT MAX(edition) FROM note_versions WHERE number=l.number)
      LEFT JOIN library_minutes m ON m.number=l.number
    WHERE l.live_id IS NOT NULL
      AND (:folder='' OR a.folder=:folder)
      AND (:tag='' OR EXISTS(SELECT 1 FROM json_each(a.tags) WHERE value=:tag))
      AND (NOT :favorite OR a.favorite=1)
  ),records AS (
    SELECT * FROM catalog WHERE (:from_date='' OR meeting_date>=:from_date) AND (:to_date='' OR meeting_date<=:to_date)
    AND CASE :status
      WHEN 'captions' THEN edition IS NULL AND draft_state IS NULL AND :kind IS NULL
      WHEN 'completed' THEN edition IS NOT NULL AND (:kind IS NULL OR saved_type=:kind)
      WHEN 'waiting' THEN draft_state='waiting' AND (:kind IS NULL OR :draft_kind=:kind)
      WHEN 'arrived' THEN draft_state='arrived' AND (:kind IS NULL OR :draft_kind=:kind)
      WHEN '' THEN :kind IS NULL OR saved_type=:kind OR (draft_state IS NOT NULL AND :draft_kind=:kind)
      ELSE 0 END
  ) ";
#[derive(Serialize)]
pub struct ListedDocument {
    pub document_type: DocumentType,
    pub edition: i64,
}

#[derive(Serialize)]
pub struct Listed {
    #[serde(flatten)]
    pub item: LibraryItem,
    pub labels: Labels,
    pub meeting_date: String,
    pub document: Option<ListedDocument>,
}
#[derive(Serialize)]
pub struct TrashItem {
    pub number: i64,
    pub title: String,
    pub deleted_at: i64,
}
#[derive(Serialize)]
pub struct Imported {
    pub added: usize,
    pub skipped: usize,
}
#[derive(Serialize, Deserialize)]
struct TranslationCopy {
    edition: i64,
    model: String,
    created_at: i64,
    source_revision: i64,
    // Earlier builds allowed refreshing a snapshot after refinement.
    // Keep those older editions detached so their evidence cannot be misattributed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    detached_hash: Option<[u8; 32]>,
    lines: Vec<RefinedLine>,
}
#[derive(Serialize, Deserialize)]
struct Record {
    number: i64,
    revision: i64,
    title: String,
    edited: bool,
    session: SavedSession,
    labels: Labels,
    notes: Vec<NoteVersion>,
    draft: Option<Draft>,
    translations: Vec<TranslationCopy>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    edits: Vec<super::CaptionEdit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    roster: Option<super::Roster>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    bookmarks: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reviewed: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    glossary_id: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Backup {
    format: String,
    records: Vec<Record>,
    trash: Vec<(i64, Record)>,
}

fn labels(db: &Connection, n: i64) -> Result<Labels, HistoryError> {
    let row: Option<(String, String, bool)> = db
        .query_row(
            "SELECT folder,tags,favorite FROM library_labels WHERE number=?1",
            [n],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((folder, json, favorite)) = row else {
        return Ok(Labels::default());
    };
    Ok(Labels {
        folder,
        tags: serde_json::from_str(&json).map_err(|_| HistoryError::Invalid)?,
        favorite,
    })
}

fn validate_labels(value: &Labels) -> Result<(), HistoryError> {
    if value.tags.len() > 50
        || value.tags.iter().any(|t| t.trim().is_empty())
        || std::iter::once(&value.folder)
            .chain(value.tags.iter())
            .any(|v| v.chars().count() > 80 || v.chars().any(char::is_control))
    {
        return Err(HistoryError::Invalid);
    }
    Ok(())
}
fn put_labels(db: &Connection, n: i64, value: &Labels) -> Result<(), HistoryError> {
    validate_labels(value)?;
    db.execute("INSERT INTO library_labels(number,folder,tags,favorite) VALUES(?1,?2,?3,?4)
        ON CONFLICT(number) DO UPDATE SET folder=excluded.folder,tags=excluded.tags,favorite=excluded.favorite",
        params![n,value.folder.trim(),serde_json::to_string(&value.tags).map_err(|_|HistoryError::Invalid)?,value.favorite])?;
    Ok(())
}

impl Record {
    fn read(db: &Connection, n: i64) -> Result<Self, HistoryError> {
        let (revision, title, edited, snapshot, draft): (
            i64,
            String,
            bool,
            String,
            Option<String>,
        ) = db
            .query_row(
                "SELECT live_revision,title,title_edited,live_snapshot,draft FROM library_items
            LEFT JOIN library_minutes USING(number) WHERE number=?1 AND live_id IS NOT NULL",
                [n],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?
            .ok_or(HistoryError::Conflict)?;
        let mut notes = Vec::new();
        let mut stmt =
            db.prepare("SELECT data FROM note_versions WHERE number=?1 ORDER BY edition")?;
        for row in stmt.query_map([n], |r| r.get::<_, String>(0))? {
            notes.push(serde_json::from_str(&row?).map_err(|_| HistoryError::Invalid)?);
        }
        let mut translations = Vec::new();
        let mut stmt = db.prepare(
            "SELECT edition,model,created_at,source_revision,results,original_hash FROM caption_refinements
            WHERE number=?1 ORDER BY edition",
        )?;
        let key: [u8; 32] = Sha256::digest(snapshot.as_bytes()).into();
        let mut rows = stmt.query([n])?;
        while let Some(row) = rows.next()? {
            let hash: [u8; 32] = row.get(5)?;
            translations.push(TranslationCopy {
                detached_hash: (key != hash).then_some(hash),
                edition: row.get(0)?,
                model: row.get(1)?,
                created_at: row.get(2)?,
                source_revision: row.get(3)?,
                lines: serde_json::from_str(&row.get::<_, String>(4)?)
                    .map_err(|_| HistoryError::Invalid)?,
            });
        }
        let session = serde_json::from_str(&snapshot).map_err(|_| HistoryError::Invalid)?;
        Ok(Self {
            bookmarks: super::bookmarks::visible(db, &session)?,
            reviewed: super::technical_review::checks(db, n)?,
            glossary_id: super::meeting_glossary::read(db, &session.summary.id)?,
            number: n,
            revision,
            title,
            edited,
            labels: labels(db, n)?,
            notes,
            translations,
            edits: super::edits::backup(db, n)?,
            roster: Some(super::participants::read(db, n)?).filter(|roster| roster.version > 0),
            session,
            draft: draft
                .map(|s| serde_json::from_str(&s))
                .transpose()
                .map_err(|_| HistoryError::Invalid)?,
        })
    }

    fn validate(&self) -> Result<(), HistoryError> {
        validate_labels(&self.labels)?;
        let ids: HashSet<_> = self.session.captions.iter().map(|c| c.sequence).collect();
        if !(1..9_007_199_254_740_991).contains(&self.number)
            || !(1..9_007_199_254_740_991).contains(&self.revision)
            || self.title.trim().is_empty()
            || self.session.summary.id.is_empty()
            || !(0..253402214400000).contains(&self.session.summary.created_at)
            || ids.is_empty()
            || ids.len() != self.session.captions.len()
            || self
                .session
                .captions
                .iter()
                .any(|c| c.original.trim().is_empty())
        {
            return Err(HistoryError::Invalid);
        }
        if self.reviewed.iter().any(|n| !ids.contains(n))
            || self.reviewed.windows(2).any(|w| w[0] >= w[1])
            || !self.reviewed.is_empty() && self.session.summary.finished_at.is_none()
            || self.bookmarks.iter().any(|n| !ids.contains(n))
            || self.bookmarks.windows(2).any(|w| w[0] >= w[1])
        {
            return Err(HistoryError::Invalid);
        }
        super::edits::validate(&self.edits, &self.session, &ids)?;
        if let Some(roster) = &self.roster {
            if roster.version == 0 {
                return Err(HistoryError::Invalid);
            }
            roster.validate(&self.session)?;
        }
        for (i, v) in self.notes.iter().enumerate() {
            if v.edition != i as i64 + 1 {
                return Err(HistoryError::Invalid);
            }
            v.body.validate(&self.session)?;
            let cited: HashSet<_> = v.body.entries.iter().flat_map(|e| e.evidence()).collect();
            if v.bookmarks.iter().any(|n| !cited.contains(n)) {
                return Err(HistoryError::Invalid);
            }
            if v.speakers.iter().any(|(seq, name)| {
                !cited.contains(seq)
                    || name.trim().is_empty()
                    || name.chars().count() > 256
                    || name.chars().any(char::is_control)
            }) || v
                .roster_attendees
                .as_ref()
                .is_some_and(|names| names != &v.body.attendees)
            {
                return Err(HistoryError::Invalid);
            }
        }
        for copy in &self.translations {
            if copy.edition < 1 || copy.edition >= 9_007_199_254_740_991 {
                return Err(HistoryError::Invalid);
            }
            if copy.detached_hash.is_some() {
                continue;
            }
            if copy.lines.len() != ids.len()
                || !copy.lines.iter().map(|r| r.sequence).eq(self
                    .session
                    .captions
                    .iter()
                    .map(|r| r.sequence))
            {
                return Err(HistoryError::Invalid);
            }
        }
        Ok(())
    }

    fn put(&self, db: &Connection, rev: i64) -> Result<(), HistoryError> {
        self.validate()?;
        let n = self.number;
        let snapshot = serde_json::to_string(&self.session).map_err(|_| HistoryError::Invalid)?;
        db.execute("INSERT INTO library_items(number,title,created_at,title_edited,live_id,live_snapshot,live_revision)
            VALUES(?1,?2,?3,?4,?5,?6,?7)",params![n,self.title,self.session.summary.created_at,self.edited,self.session.summary.id,snapshot,rev])?;
        put_labels(db, n, &self.labels)?;
        if let Some(roster) = &self.roster {
            super::participants::put(db, n, roster)?;
        }
        for row in &self.edits {
            super::edits::insert(db, n, row)?;
        }
        for &seq in &self.reviewed {
            super::technical_review::mark(db, n, seq, true)?;
        }
        if let Some(draft) = &self.draft {
            db.execute(
                "INSERT INTO library_minutes(number,draft) VALUES(?1,?2)",
                params![
                    n,
                    serde_json::to_string(draft).map_err(|_| HistoryError::Invalid)?
                ],
            )?;
        }
        for v in &self.notes {
            notes::insert(db, n, v)?;
        }
        let key: [u8; 32] = Sha256::digest(snapshot.as_bytes()).into();
        for copy in &self.translations {
            if copy.detached_hash == Some(key) {
                return Err(HistoryError::Invalid);
            }
            let hash = copy.detached_hash.unwrap_or(key);
            db.execute("INSERT INTO caption_refinements(number,edition,original_hash,source_revision,model,created_at,review_count,corrected_count,results)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![n,copy.edition,hash,copy.source_revision,copy.model,copy.created_at,
                    copy.lines.iter().filter(|l|l.warning.is_some()).count(),copy.lines.iter().filter(|l|l.corrected.is_some()).count(),
                    serde_json::to_string(&copy.lines).map_err(|_|HistoryError::Invalid)?])?;
        }
        Ok(())
    }

    fn bin(&self, db: &Connection, at: i64) -> Result<(), HistoryError> {
        db.execute("INSERT INTO library_trash(number,live_id,title,deleted_at,record) VALUES(?1,?2,?3,?4,?5)",
            params![self.number,self.session.summary.id,self.title,at,serde_json::to_string(self).map_err(|_|HistoryError::Invalid)?])?;
        Ok(())
    }
}

impl TranscriptStore {
    pub fn labels(&self, n: i64, revision: i64) -> Result<Labels, HistoryError> {
        let db = self.conn()?;
        notes::check_revision(&db, n, revision)?;
        labels(&db, n)
    }
    pub fn label_record(&self, n: i64, revision: i64, labels: Labels) -> Result<(), HistoryError> {
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        notes::check_revision(&tx, n, revision)?;
        put_labels(&tx, n, &labels)?;
        tx.commit()?;
        Ok(())
    }
    pub fn find_records(
        &self,
        query: &str,
        cursor: Option<&LibraryCursor>,
        filter: &LibraryFilter,
    ) -> Result<Vec<Listed>, HistoryError> {
        let db = self.conn()?;
        {
            use rusqlite::functions::FunctionFlags;
            db.create_scalar_function(
                "snapshot_digest",
                1,
                FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_UTF8,
                |ctx| Ok(Sha256::digest(ctx.get_raw(0).as_bytes()?).to_vec()),
            )?;
        }
        let text = query.trim();
        let digits = text.strip_prefix('#').unwrap_or(text);
        let number = (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| digits.parse::<i64>().unwrap_or(0));
        let mut stmt=db.prepare(&format!("{FILTERED_RECORDS}
            SELECT number,title,created_at,transcript_id,live_revision,meeting_date,edition,saved_type
            FROM records r
            WHERE (:before IS NULL OR (created_at,number)<(:before,:last_number))
              AND CASE :scope
                WHEN 'minutes' THEN (data IS NULL AND draft IS NOT NULL AND instr(lower(title),lower(:query))>0) OR (instr(lower(coalesce(json_extract(data,'$.body.title'),'')||' '||coalesce(json_extract(data,'$.body.attendees'),'')),lower(:query))>0 AND data IS NOT NULL)
                  OR EXISTS (SELECT 1 FROM json_each(coalesce(json_extract(data,'$.body.entries'),json_extract(draft,'$.items'))) j
                  WHERE instr(lower(json_extract(j.value,'$.text')||' '||coalesce(json_extract(j.value,'$.owner.text'),json_extract(j.value,'$.owner'),'')||' '||coalesce(json_extract(j.value,'$.due.text'),json_extract(j.value,'$.due'),'')),lower(:query))>0)
                WHEN 'refined' THEN EXISTS (SELECT 1 FROM caption_refinements f, json_each(f.results) j
                  WHERE f.number=r.number AND f.original_hash=snapshot_digest(r.live_snapshot) AND instr(lower(coalesce(json_extract(j.value,'$.translation'),'')||' '||coalesce(json_extract(j.value,'$.corrected'),'')),lower(:query))>0)
                ELSE r.number=:number OR (NOT :exact AND instr(lower(r.title),lower(:query))>0)
              END
            ORDER BY created_at DESC,number DESC LIMIT 25"))?;
        let mut entries = Vec::new();
        let mut rows=filter.filtered_rows(&mut stmt,rusqlite::named_params!{
            ":before":cursor.map(|v|v.created_at), ":last_number":cursor.map(|v|v.number),
            ":scope":&filter.scope, ":query": text, ":number":number, ":exact":text.starts_with('#') && number.is_some(),
        })?;
        while let Some(row) = rows.next()? {
            let item = read_item(row)?;
            // As in notes::current, the legacy single draft is meeting edition 1.
            let document = if let Some(edition) = row.get::<_, Option<i64>>(6)? {
                let document_type = match row.get::<_, Option<String>>(7)? {
                    Some(kind) => {
                        serde_json::from_value(kind.into()).map_err(|_| HistoryError::Invalid)?
                    }
                    None => DocumentType::Meeting,
                };
                Some(ListedDocument {
                    document_type,
                    edition,
                })
            } else {
                None
            };
            entries.push(Listed {
                document,
                labels: labels(&db, item.number)?,
                item,
                meeting_date: row.get(5)?,
            });
        }
        Ok(entries)
    }
    pub fn trash_record(&self, number: i64, revision: i64) -> Result<(), HistoryError> {
        self.move_to_trash(number, revision, true)
    }
    pub fn trash_unedited_record(&self, number: i64, revision: i64) -> Result<(), HistoryError> {
        self.move_to_trash(number, revision, false)
    }
    fn move_to_trash(
        &self,
        number: i64,
        revision: i64,
        include_edits: bool,
    ) -> Result<(), HistoryError> {
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        notes::check_revision(&tx, number, revision)?;
        if !include_edits && super::edits::head(&tx, number)? > 0 {
            return Err(HistoryError::Conflict);
        }
        Record::read(&tx, number)?.bin(&tx, notes::timestamp())?;
        tx.execute("DELETE FROM library_items WHERE number=?1", [number])?;
        tx.commit()?;
        Ok(())
    }
    pub fn trash(&self) -> Result<Vec<TrashItem>, HistoryError> {
        let db = self.conn()?;
        let mut stmt = db.prepare(
            "SELECT number,title,deleted_at FROM library_trash ORDER BY deleted_at DESC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(TrashItem {
                    number: r.get(0)?,
                    title: r.get(1)?,
                    deleted_at: r.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }
    pub fn restore_trash(&self, number: i64) -> Result<LibraryItem, HistoryError> {
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let raw: String = tx.query_row(
            "SELECT record FROM library_trash WHERE number=?1",
            [number],
            |r| r.get(0),
        )?;
        let record: Record = serde_json::from_str(&raw).map_err(|_| HistoryError::Invalid)?;
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM library_items WHERE number=?1 OR live_id=?2)",
            params![number, record.session.summary.id],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(HistoryError::Conflict);
        }
        record.put(&tx, record.revision + 1)?;
        tx.execute("DELETE FROM library_trash WHERE number=?1", [number])?;
        tx.execute(
            "DELETE FROM stopped_autosaves WHERE live_id=?1",
            [record.session.summary.id],
        )?;
        tx.commit()?;
        self.live_library_item(number, record.revision + 1)
    }
    pub fn purge_with_history(
        &self,
        history: &crate::live::LiveHistory,
        number: i64,
    ) -> Result<(), HistoryError> {
        let id: String = self.conn()?.query_row(
            "SELECT live_id FROM library_trash WHERE number=?1",
            [number],
            |r| r.get(0),
        )?;
        self.purge_trash(number)?;
        if !history.has_session(&id)? {
            self.forget_unarchived_preferences(&id)?
        }
        Ok(())
    }
    pub fn purge_trash(&self, number: i64) -> Result<(), HistoryError> {
        if self
            .conn()?
            .execute("DELETE FROM library_trash WHERE number=?1", [number])?
            != 1
        {
            return Err(HistoryError::Conflict);
        }
        Ok(())
    }

    pub fn library_backup(&self) -> Result<Vec<u8>, HistoryError> {
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        let mut backup = Backup {
            format: "malimana-library-v1".into(),
            records: vec![],
            trash: vec![],
        };
        let mut stmt = tx.prepare(
            "SELECT number FROM library_items WHERE live_id IS NOT NULL ORDER BY number",
        )?;
        for n in stmt.query_map([], |r| r.get::<_, i64>(0))? {
            backup.records.push(Record::read(&tx, n?)?);
        }
        let mut trash =
            tx.prepare("SELECT deleted_at,record FROM library_trash ORDER BY number")?;
        for pair in trash.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
            let (time, raw) = pair?;
            let mut record: Record =
                serde_json::from_str(&raw).map_err(|_| HistoryError::Invalid)?;
            record.bookmarks = super::bookmarks::visible(&tx, &record.session)?;
            backup.trash.push((time, record));
        }
        serde_json::to_vec(&backup).map_err(|_| HistoryError::Invalid)
    }

    pub fn import_library(&self, bytes: &[u8]) -> Result<Imported, HistoryError> {
        let backup: Backup = serde_json::from_slice(bytes).map_err(|_| HistoryError::Invalid)?;
        if backup.format != "malimana-library-v1" {
            return Err(HistoryError::Invalid);
        }
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut summary = Imported {
            added: 0,
            skipped: 0,
        };
        let issued: i64 = tx.query_row(
            "SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name='library_items'),0)",
            [],
            |row| row.get(0),
        )?;
        let mut records: Vec<_> = backup
            .records
            .into_iter()
            .map(|r| (None, r))
            .chain(backup.trash.into_iter().map(|(t, r)| (Some(t), r)))
            .collect();
        // Reserve numbers that can be kept before assigning any replacements.
        records.sort_by_key(|(_, r)| (r.number <= issued, r.number));
        let mut last = issued;
        for (deleted, mut r) in records {
            r.validate()?;
            let known = tx.query_row("SELECT EXISTS(SELECT 1 FROM library_items WHERE live_id=?1 UNION ALL SELECT 1 FROM library_trash WHERE live_id=?1)",[&r.session.summary.id],|row|row.get::<_,bool>(0))?;
            if known {
                summary.skipped += 1;
                continue;
            }
            // Do not reuse a previously issued number for an unrelated meeting.
            if r.number <= last {
                r.number = last
                    .checked_add(1)
                    .filter(|v| *v < 9_007_199_254_740_991)
                    .ok_or(HistoryError::Invalid)?;
            }
            last = r.number;
            if let Some(id) = r.glossary_id.as_deref() {
                super::meeting_glossary::write(&tx, &r.session.summary.id, Some(id))?;
            }
            for seq in &r.bookmarks {
                super::bookmarks::change(&tx, &r.session.summary.id, *seq, true)?;
            }
            if let Some(at) = deleted {
                r.bin(&tx, at)?;
                // Keep future AUTOINCREMENT inserts away from a reserved trash number.
                tx.execute("INSERT INTO sqlite_sequence(name,seq) SELECT 'library_items',0 WHERE NOT EXISTS(SELECT 1 FROM sqlite_sequence WHERE name='library_items')",[])?;
                tx.execute(
                    "UPDATE sqlite_sequence SET seq=max(seq,?1) WHERE name='library_items'",
                    [r.number],
                )?;
            } else {
                r.put(&tx, r.revision)?;
            }
            summary.added += 1;
        }
        tx.commit()?;
        Ok(summary)
    }
}
