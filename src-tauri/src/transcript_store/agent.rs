//! Scope an agent read to what the user explicitly approved in the desktop UI.
//! Page requests can restrict the results, but cannot request additional fields.
use super::{
    bookmarks, edits, library::read_item, notes, participants, CaptionEdit, LibrarySnapshot,
    Roster, TranscriptStore,
};
use crate::{
    history::HistoryError,
    live::{glossary::LiveGlossary, SavedCaption, SavedSession},
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

type Result<T> = std::result::Result<T, HistoryError>;

#[derive(Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AgentOptions {
    pub correction: Option<i64>,
    pub speaker_version: Option<i64>,
    pub bookmarks: bool,
    pub glossary: Option<String>,
}

// Only these flags, never the glossary source or private roster, go into
// connection status and MCP listings.
#[derive(Clone, Serialize)]
pub struct AgentView {
    pub id: String,
    pub correction: Option<i64>,
    pub speaker_version: Option<i64>,
    pub bookmarks: bool,
    pub glossary: bool,
}

pub(super) struct Projection {
    pub info: AgentView,
    marks: Vec<u64>,
    mark_version: i64,
    glossary: Option<LiveGlossary>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CaptionQuery {
    pub revision: Option<i64>,
    pub view_id: Option<String>,
    pub after_sequence: Option<i64>,
    pub limit: Option<usize>,
    pub from_ms: Option<i64>,
    pub until_ms: Option<i64>,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum AgentResponse {
    Whole(LibrarySnapshot),
    Page {
        #[serde(flatten)]
        data: Value,
        page: PageInfo,
    },
}

#[derive(Serialize)]
pub(crate) struct PageInfo {
    limit: usize,
    pub(super) next_after_sequence: Option<u64>,
    from_ms: Option<i64>,
    until_ms: Option<i64>,
}

impl CaptionQuery {
    pub fn valid(&self) -> bool {
        (1..=200).contains(&self.limit.unwrap_or(100))
            && self.after_sequence.unwrap_or(0) >= 0
            && self.from_ms.unwrap_or(0) >= 0
            && self
                .until_ms
                .is_none_or(|end| end > self.from_ms.unwrap_or(0))
    }
    fn ranged(&self) -> bool {
        self.limit.is_some()
            || self.after_sequence.is_some()
            || self.from_ms.is_some()
            || self.until_ms.is_some()
    }
}

impl Projection {
    pub(super) fn approve(
        store: &TranscriptStore,
        number: i64,
        revision: i64,
        options: AgentOptions,
    ) -> std::result::Result<Option<Self>, String> {
        let AgentOptions {
            correction,
            speaker_version,
            bookmarks,
            glossary,
        } = options;
        if correction.is_none() && speaker_version.is_none() && !bookmarks && glossary.is_none() {
            return Ok(None);
        }
        if correction.is_some_and(|v| v < 1) || speaker_version.is_some_and(|v| v < 1) {
            return Err("공유할 교정본 또는 발언자 버전을 확인하세요.".into());
        }
        let glossary = glossary.map(|s| LiveGlossary::parse(&s)).transpose()?;
        let mut view = Self {
            info: AgentView {
                id: uuid::Uuid::new_v4().to_string(),
                correction,
                speaker_version,
                bookmarks,
                glossary: glossary.is_some(),
            },
            glossary,
            marks: vec![],
            mark_version: 0,
        };
        let mut db = store.conn().map_err(|e| e.to_string())?;
        let tx = db.transaction().map_err(|_| "보관함 확인 실패")?;
        let id: String = tx
            .query_row(
                "SELECT live_id FROM library_items WHERE number=?1 AND live_revision=?2
             AND json_extract(live_snapshot,'$.finished_at') IS NOT NULL",
                params![number, revision],
                |row| row.get(0),
            )
            .map_err(|_| "종료된 자막의 최신 저장 버전을 선택하세요.")?;
        if bookmarks {
            view.mark_version = bookmarks::version(&tx, number).map_err(|e| e.to_string())?;
            view.marks = bookmarks::list(&tx, &id).map_err(|e| e.to_string())?;
        }
        view.validate(&tx, number, revision)
            .map_err(|e| e.to_string())?;
        Ok(Some(view))
    }

    // One read transaction covers the pin check, page and all joins.
    fn validate(&self, db: &Connection, number: i64, revision: i64) -> Result<Option<Roster>> {
        notes::check_revision(db, number, revision)?;
        if let Some(base) = self.info.correction {
            if edits::head(db, number)? != base {
                return Err(HistoryError::Conflict);
            }
        }
        if self.info.bookmarks && bookmarks::version(db, number)? != self.mark_version {
            return Err(HistoryError::Conflict);
        }
        if let Some(version) = self.info.speaker_version {
            let roster = participants::read(db, number)?;
            if roster.version != version {
                return Err(HistoryError::Conflict);
            }
            return Ok(Some(roster));
        }
        Ok(None)
    }
    pub(super) fn active(&self, store: &TranscriptStore, number: i64, revision: i64) -> Result<()> {
        let mut db = store.conn()?;
        let tx = db.transaction()?;
        self.validate(&tx, number, revision)?;
        Ok(())
    }
}

impl TranscriptStore {
    pub(super) fn agent_read(
        &self,
        number: i64,
        revision: i64,
        query: &CaptionQuery,
        view: Option<&Projection>,
    ) -> Result<AgentResponse> {
        if !query.ranged() && view.is_none() {
            return self
                .live_library_snapshot(number, Some(revision))
                .map(AgentResponse::Whole);
        }
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        let roster = view
            .map(|v| v.validate(&tx, number, revision))
            .transpose()?
            .flatten();
        let speakers = roster.as_ref().map(Roster::assigned);
        let (mut item, header): (super::LibraryItem, String) = tx.query_row(
            "SELECT number,title,created_at,transcript_id,live_revision,json_set(live_snapshot,'$.captions',json('[]'))
             FROM library_items WHERE number=?1 AND live_revision=?2 AND live_id IS NOT NULL",
            params![number, revision], |row| Ok((read_item(row)?, row.get(5)?)),
        ).optional()?.ok_or(HistoryError::Conflict)?;
        let session: SavedSession =
            serde_json::from_str(&header).map_err(|_| HistoryError::Invalid)?;
        let corrected = prepare_title(&mut item, view);
        let language = session.direction().source_language();
        let mut out = serde_json::to_value(LibrarySnapshot { item, session })
            .map_err(|_| HistoryError::Invalid)?;
        let limit = query.limit.unwrap_or(100);
        let mut stmt = tx.prepare(
            "SELECT c.value FROM library_items l,json_each(l.live_snapshot,'$.captions') c
            WHERE l.number=?1 AND l.live_revision=?2 AND json_extract(c.value,'$.sequence')>?3
              AND json_extract(c.value,'$.end_ms')>=?4
              AND (?5 IS NULL OR json_extract(c.value,'$.end_ms')<?5)
            ORDER BY json_extract(c.value,'$.sequence') LIMIT ?6",
        )?;
        let rows = stmt.query_map(
            params![
                number,
                revision,
                query.after_sequence.unwrap_or(-1),
                query.from_ms.unwrap_or(0),
                query.until_ms,
                limit + 1
            ],
            |row| row.get::<_, String>(0),
        )?;
        let mut edits = tx.prepare(
            "SELECT data FROM caption_edits WHERE number=?1 AND sequence=?2
             ORDER BY version DESC LIMIT 1",
        )?;
        let mut captions = Vec::new();
        let mut terms = BTreeSet::new();
        let mut next = None;
        let mut last = None;
        for raw in rows {
            if captions.len() == limit {
                next = last;
                break;
            }
            let mut row: SavedCaption =
                serde_json::from_str(&raw?).map_err(|_| HistoryError::Invalid)?;
            let seq = row.sequence;
            let mut edited = false;
            if corrected {
                let raw: Option<String> = edits
                    .query_row(params![number, seq], |row| row.get(0))
                    .optional()?;
                if let Some(raw) = raw {
                    let edit: CaptionEdit =
                        serde_json::from_str(&raw).map_err(|_| HistoryError::Invalid)?;
                    if edit.sequence != seq {
                        return Err(HistoryError::Invalid);
                    }
                    edited = edit.text.is_some() || edit.translation.is_some();
                    if let Some(text) = edit.text {
                        row.original = text;
                    }
                    if edited {
                        row.translation = edit.translation;
                        row.translation_error = None;
                    }
                }
            }
            if let Some(glossary) = view.and_then(|v| v.glossary.as_ref()) {
                for term in glossary.apply(&row.original, language, None).1 {
                    terms.insert((term.form("ko"), term.form("en")));
                }
            }
            let mut val = serde_json::to_value(row).map_err(|_| HistoryError::Invalid)?;
            if corrected {
                val["edited"] = json!(edited);
            }
            if let Some(person) = speakers.as_ref().and_then(|s| s.get(&seq)) {
                val["speaker"] = json!(person.name);
            }
            if let Some(v) = view.filter(|v| v.info.bookmarks) {
                val["important"] = json!(v.marks.binary_search(&seq).is_ok());
            }
            captions.push(val);
            last = Some(seq);
        }
        out["session"]["captions"] = Value::Array(captions);
        if let Some(view) = view {
            out["view"] = json!(view.info);
            if view.glossary.is_some() {
                out["terms"] = Value::Array(
                    terms
                        .into_iter()
                        .map(|(ko, en)| json!({"ko":ko,"en":en}))
                        .collect(),
                );
            }
        }
        Ok(AgentResponse::Page {
            data: out,
            page: PageInfo {
                limit,
                next_after_sequence: next,
                from_ms: query.from_ms,
                until_ms: query.until_ms,
            },
        })
    }
}

// A generated title may repeat the first uncorrected utterance. Apply
// the same policy when listing a grant and when returning its pages.
pub(super) fn prepare_title(item: &mut super::LibraryItem, view: Option<&Projection>) -> bool {
    let corrected = view.is_some_and(|v| v.info.correction.is_some());
    if corrected {
        item.title = format!("보관함 #{:04} 교정본", item.number);
    }
    corrected
}
