use super::TranscriptStore;
use crate::{
    history::HistoryError,
    live::{AudioInput, GlossaryCandidateEvidence, LiveHistory, SavedSession},
};
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use unicode_normalization::{is_nfc_quick, IsNormalized, UnicodeNormalization};

#[derive(Debug, Serialize)]
pub struct LibraryItem {
    pub number: i64,
    pub title: String,
    pub created_at: i64,
    pub revision: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcript_id: Option<String>,
}

#[derive(Serialize)]
pub struct LibrarySnapshot {
    #[serde(flatten)]
    pub(crate) item: LibraryItem,
    pub(crate) session: SavedSession,
}

#[derive(Debug, Serialize)]
pub struct CaptionSaveReceipt {
    #[serde(flatten)]
    pub item: LibraryItem,
    caption_count: usize,
    caption_version: Option<u64>,
    finished: bool,
}

impl CaptionSaveReceipt {
    fn new(item: LibraryItem, session: &SavedSession) -> Self {
        Self {
            item,
            caption_count: session.captions.len(),
            caption_version: session.caption_version,
            finished: session.summary.finished_at.is_some(),
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptionExportFormat {
    Txt,
    Json,
}

impl CaptionExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Txt => "txt",
            Self::Json => "json",
        }
    }
}

impl LibrarySnapshot {
    pub fn export_captions(
        self,
        format: CaptionExportFormat,
        path: &std::path::Path,
        input: Option<AudioInput>,
    ) -> std::io::Result<std::path::PathBuf> {
        self.export_marked_captions(format, path, input, &[])
    }

    pub fn export_marked_captions(
        mut self,
        format: CaptionExportFormat,
        path: &std::path::Path,
        input: Option<AudioInput>,
        bookmarks: &[u64],
    ) -> std::io::Result<std::path::PathBuf> {
        use std::io::Write;
        if let Some(input) = input {
            self.session
                .captions
                .retain(|caption| caption.input == input);
            if self.session.captions.is_empty() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "선택한 입력의 자막이 없습니다.",
                ));
            }
        }
        crate::export_file::publish(path, |dest| {
            let mut out = std::io::BufWriter::new(dest);
            let marked: std::collections::HashSet<_> = bookmarks.iter().copied().collect();
            let included = self
                .session
                .captions
                .iter()
                .map(|row| row.sequence)
                .filter(|n| marked.contains(n))
                .collect();
            self.write_captions(format, input, &included, &mut out)?;
            out.flush()
        })
    }

    fn write_captions(
        &self,
        format: CaptionExportFormat,
        input: Option<AudioInput>,
        bookmarks: &std::collections::BTreeSet<u64>,
        mut dest: impl std::io::Write,
    ) -> std::io::Result<()> {
        if matches!(format, CaptionExportFormat::Json) {
            #[derive(Serialize)]
            struct Export<'a> {
                #[serde(flatten)]
                snapshot: &'a LibrarySnapshot,
                #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
                bookmarks: &'a std::collections::BTreeSet<u64>,
                #[serde(skip_serializing_if = "Option::is_none")]
                export_input: Option<AudioInput>,
            }
            serde_json::to_writer_pretty(
                &mut dest,
                &Export {
                    snapshot: self,
                    bookmarks,
                    export_input: input,
                },
            )?;
            return writeln!(dest);
        }
        writeln!(dest, "{}", self.item.title)?;
        writeln!(
            dest,
            "보관함 #{:04}, 버전 {}",
            self.item.number, self.item.revision
        )?;
        if let Some(input) = input {
            writeln!(dest, "내보낸 입력 · {}", input_label(input))?;
        }
        for caption in &self.session.captions {
            let seconds = caption.end_ms / 1000;
            writeln!(
                dest,
                "\n{}[{:02}:{:02}:{:02}] {} · 발언 순번 {}",
                if bookmarks.contains(&caption.sequence) {
                    "★ 중요 · "
                } else {
                    ""
                },
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60,
                input_label(caption.input),
                caption.sequence
            )?;
            writeln!(dest, "{}", caption.original)?;
            if let Some(translation) = &caption.translation {
                writeln!(dest, "{translation}")?;
            }
        }
        Ok(())
    }
}

fn input_label(input: AudioInput) -> &'static str {
    match input {
        AudioInput::Microphone => "마이크",
        AudioInput::System => "시스템 소리",
    }
}

#[derive(Deserialize)]
pub struct LibraryCitation {
    number: i64,
    revision: i64,
    sequence: u64,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LibraryCitationResolution {
    Opened {
        snapshot: LibrarySnapshot,
    },
    MissingRecord,
    MissingCaption,
    VersionMismatch {
        current_revision: i64,
        has_caption: bool,
    },
}

#[derive(Deserialize)]
pub struct LibraryCursor {
    pub(super) created_at: i64,
    pub(super) number: i64,
}

const CAPTION_PAGE_SIZE: usize = 25;

#[derive(Clone, Copy, Deserialize, Serialize)]
pub struct LibraryCaptionCursor {
    created_at: i64,
    number: i64,
    end_ms: u64,
    sequence: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum CaptionField {
    Original,
    Translation,
}

#[derive(Serialize)]
struct LibraryCaptionMatch {
    #[serde(flatten)]
    position: LibraryCaptionCursor,
    title: String,
    revision: i64,
    excerpt: String,
    field: CaptionField,
}

#[derive(Default, Serialize)]
pub struct LibraryCaptionPage {
    hits: Vec<LibraryCaptionMatch>,
    next: Option<LibraryCaptionCursor>,
}

fn caption_whitespace(ch: char) -> bool {
    ch.is_whitespace() || ch == '\u{feff}'
}

fn normalized_caption_text(value: &str) -> (Cow<'_, str>, bool) {
    let trimmed = value.trim_matches(caption_whitespace);
    // Precomposed Hangul syllables need neither NFC composition nor Unicode case folding.
    let ascii_or_hangul = trimmed.is_ascii()
        || trimmed
            .chars()
            .all(|ch| ch.is_ascii() || matches!(ch, '가'..='힣'));
    let has_extra_spacing = trimmed.contains("  ")
        || if ascii_or_hangul {
            trimmed.bytes().any(|byte| matches!(byte, b'\t'..=b'\r'))
        } else {
            trimmed
                .chars()
                .any(|ch| ch != ' ' && caption_whitespace(ch))
        };
    let spaced = if has_extra_spacing {
        Cow::Owned(
            trimmed
                .split(caption_whitespace)
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        )
    } else {
        Cow::Borrowed(trimmed)
    };
    let display = if ascii_or_hangul || is_nfc_quick(spaced.chars()) == IsNormalized::Yes {
        spaced
    } else {
        Cow::Owned(spaced.nfc().collect())
    };
    (display, ascii_or_hangul)
}

fn caption_excerpt(value: &str, query: &str) -> Option<String> {
    let (display, ascii_fold) = normalized_caption_text(value);
    let match_start = if ascii_fold {
        let offset = display.to_ascii_lowercase().find(query)?;
        display[..offset].chars().count()
    } else {
        let offset = display.to_lowercase().find(query)?;
        // Lowercasing a character can change its byte length.
        let mut folded_bytes = 0;
        display
            .chars()
            .take_while(|ch| {
                folded_bytes += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
                folded_bytes <= offset
            })
            .count()
    };
    let start = match_start.saturating_sub(32);
    let mut chars = display.chars().skip(start);
    let mut excerpt = String::new();
    if start > 0 {
        excerpt.push('…');
    }
    excerpt.extend(chars.by_ref().take(160));
    if chars.next().is_some() {
        excerpt.push('…');
    }
    Some(excerpt)
}

pub(super) fn migrate(db: &mut Connection) -> Result<(), HistoryError> {
    fn has_revision(db: &Connection) -> rusqlite::Result<bool> {
        db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('library_items') WHERE name='live_revision')",
        [],
        |row| row.get::<_, bool>(0),
        )
    }
    let ready = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='trigger' AND name='version_live_library_item')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if ready {
        return Ok(());
    }

    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS library_items(
           number INTEGER PRIMARY KEY AUTOINCREMENT,
           title TEXT NOT NULL, created_at INTEGER NOT NULL,
           title_edited INTEGER NOT NULL DEFAULT 0,
           transcript_id TEXT UNIQUE REFERENCES transcripts(id) ON DELETE CASCADE,
           live_id TEXT UNIQUE, live_snapshot TEXT, live_revision INTEGER NOT NULL DEFAULT 1,
           CHECK ((transcript_id IS NOT NULL AND live_id IS NULL AND live_snapshot IS NULL)
               OR (transcript_id IS NULL AND live_id IS NOT NULL AND live_snapshot IS NOT NULL))
         );
         CREATE INDEX IF NOT EXISTS library_order ON library_items(created_at,number);
         INSERT INTO library_items(title,created_at,transcript_id)
           SELECT t.name,t.created_at,t.id FROM transcripts t
           WHERE NOT EXISTS (SELECT 1 FROM library_items l WHERE l.transcript_id=t.id)
           ORDER BY t.created_at,t.id;
         CREATE TRIGGER IF NOT EXISTS register_library_transcript AFTER INSERT ON transcripts
         BEGIN
           INSERT INTO library_items(title,created_at,transcript_id)
           VALUES(NEW.name,NEW.created_at,NEW.id);
         END;",
    )?;
    if !has_revision(&tx)? {
        tx.execute_batch(
            "ALTER TABLE library_items ADD COLUMN live_revision INTEGER NOT NULL DEFAULT 1;",
        )?;
    }
    tx.execute_batch(
        "CREATE INDEX IF NOT EXISTS library_live_order ON library_items(created_at,number) WHERE live_id IS NOT NULL;
         CREATE TRIGGER IF NOT EXISTS version_live_library_item
         AFTER UPDATE OF title, live_snapshot ON library_items
         WHEN NEW.live_id IS NOT NULL AND NEW.live_revision=OLD.live_revision
           AND (NEW.title IS NOT OLD.title OR NEW.live_snapshot IS NOT OLD.live_snapshot)
         BEGIN
           UPDATE library_items SET live_revision=OLD.live_revision+1 WHERE number=NEW.number;
         END;",
    )?;
    tx.commit()?;
    Ok(())
}

pub(super) fn read_item(row: &Row<'_>) -> rusqlite::Result<LibraryItem> {
    Ok(LibraryItem {
        number: row.get(0)?,
        title: row.get(1)?,
        created_at: row.get(2)?,
        transcript_id: row.get(3)?,
        revision: row.get(4)?,
    })
}

impl TranscriptStore {
    pub fn search_library_captions(
        &self,
        query: &str,
        cursor: Option<LibraryCaptionCursor>,
    ) -> Result<LibraryCaptionPage, HistoryError> {
        self.search_filtered_captions(query, cursor, &Default::default())
    }

    pub fn search_filtered_captions(
        &self,
        query: &str,
        cursor: Option<LibraryCaptionCursor>,
        filter: &super::LibraryFilter,
    ) -> Result<LibraryCaptionPage, HistoryError> {
        let query = normalized_caption_text(query).0.to_lowercase();
        let mut page = LibraryCaptionPage::default();
        if query.is_empty() || !self.path.try_exists()? {
            return Ok(page);
        }
        let db = self.conn()?;
        let filtered = filter.has_conditions();
        let source = if filtered {
            super::catalog::FILTERED_RECORDS
        } else {
            "WITH records AS (SELECT number,title,created_at,live_revision,live_snapshot
              FROM library_items WHERE live_id IS NOT NULL)"
        };
        let mut stmt = db.prepare(&format!(
            "{source}
            SELECT number,title,created_at,live_revision,live_snapshot FROM records
            WHERE (created_at,number)<=(:before,:last_number) ORDER BY created_at DESC,number DESC"
        ))?;
        let limits = rusqlite::named_params! {
            ":before":cursor.map_or(i64::MAX,|v|v.created_at),
            ":last_number":cursor.map_or(i64::MAX,|v|v.number),
        };
        let mut records = if filtered {
            filter.filtered_rows(&mut stmt, limits)?
        } else {
            stmt.query(limits)?
        };
        // Read only one stored session at a time and stop once the next page is known.
        while let Some(row) = records.next()? {
            let number: i64 = row.get(0)?;
            let title: String = row.get(1)?;
            let created_at: i64 = row.get(2)?;
            let revision: i64 = row.get(3)?;
            let snapshot = row
                .get_ref(4)?
                .as_str()
                .map_err(|_| HistoryError::Invalid)?;
            let session: SavedSession =
                serde_json::from_str(snapshot).map_err(|_| HistoryError::Invalid)?;
            for caption in session.captions {
                if cursor.is_some_and(|last| {
                    last.number == number
                        && (caption.end_ms, caption.sequence) <= (last.end_ms, last.sequence)
                }) {
                    continue;
                }
                let matched = caption_excerpt(&caption.original, &query)
                    .map(|snippet| (snippet, CaptionField::Original))
                    .or_else(|| {
                        caption
                            .translation
                            .as_deref()
                            .and_then(|text| caption_excerpt(text, &query))
                            .map(|snippet| (snippet, CaptionField::Translation))
                    });
                let Some((excerpt, field)) = matched else {
                    continue;
                };
                if page.hits.len() == CAPTION_PAGE_SIZE {
                    page.next = page.hits.last().map(|hit| hit.position);
                    return Ok(page);
                }
                page.hits.push(LibraryCaptionMatch {
                    position: LibraryCaptionCursor {
                        created_at,
                        number,
                        end_ms: caption.end_ms,
                        sequence: caption.sequence,
                    },
                    title: title.clone(),
                    revision,
                    excerpt,
                    field,
                });
            }
        }
        Ok(page)
    }

    pub fn list_library(
        &self,
        query: &str,
        cursor: Option<&LibraryCursor>,
    ) -> Result<Vec<LibraryItem>, HistoryError> {
        self.list_library_rows(query, cursor, false)
    }

    pub fn list_live_library(
        &self,
        query: &str,
        cursor: Option<&LibraryCursor>,
    ) -> Result<Vec<LibraryItem>, HistoryError> {
        self.list_library_rows(query, cursor, true)
    }

    fn list_library_rows(
        &self,
        query: &str,
        cursor: Option<&LibraryCursor>,
        live_only: bool,
    ) -> Result<Vec<LibraryItem>, HistoryError> {
        if !self.path.try_exists()? {
            return Ok(Vec::new());
        }
        let query = query.trim();
        let digits = query.strip_prefix('#').unwrap_or(query);
        let number = if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
            Some(digits.parse::<i64>().unwrap_or(0))
        } else {
            None
        };
        let exact_number = query.starts_with('#') && number.is_some();
        let db = self.conn()?;
        let live_filter = if live_only {
            " AND live_id IS NOT NULL"
        } else {
            ""
        };
        let mut stmt = db.prepare(&format!(
            "SELECT number,title,created_at,transcript_id,live_revision FROM library_items
             WHERE (number=?1 OR (NOT ?2 AND (?3='' OR instr(lower(title),lower(?3))>0)))
               AND (?4 IS NULL OR (created_at,number)<(?4,?5)){live_filter}
             ORDER BY created_at DESC,number DESC LIMIT 25",
        ))?;
        let items = stmt
            .query_map(
                params![
                    number,
                    exact_number,
                    query,
                    cursor.map(|value| value.created_at),
                    cursor.map(|value| value.number)
                ],
                read_item,
            )?
            .collect::<Result<_, _>>()?;
        Ok(items)
    }

    pub fn save_live_to_library(
        &self,
        history: &LiveHistory,
        id: &str,
    ) -> Result<LibraryItem, HistoryError> {
        Ok(self.save_live_captions(history, id)?.item)
    }

    pub fn save_live_captions(
        &self,
        history: &LiveHistory,
        id: &str,
    ) -> Result<CaptionSaveReceipt, HistoryError> {
        self.write_live(history, id, false)?
            .ok_or(HistoryError::Conflict)
    }

    pub(crate) fn autosave_live_captions(
        &self,
        history: &LiveHistory,
        id: &str,
    ) -> Result<Option<CaptionSaveReceipt>, HistoryError> {
        self.write_live(history, id, true)
    }

    fn write_live(
        &self,
        history: &LiveHistory,
        id: &str,
        automatic: bool,
    ) -> Result<Option<CaptionSaveReceipt>, HistoryError> {
        let mut db = self.conn()?;
        // Serialize refreshes before taking the snapshot, so an older save cannot replace a newer one.
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM library_trash WHERE live_id=?1)",
            [id],
            |row| row.get::<_, bool>(0),
        )? {
            if automatic {
                history.acknowledge_archive(id)?;
                return Ok(None);
            }
            return Err(HistoryError::Trashed);
        }
        if automatic
            && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM stopped_autosaves WHERE live_id=?1)",
                [id],
                |row| row.get::<_, bool>(0),
            )?
        {
            history.acknowledge_archive(id)?;
            return Ok(None);
        }
        if !automatic {
            tx.execute("DELETE FROM stopped_autosaves WHERE live_id=?1", [id])?;
        }
        let session = history.open(id)?;
        if session.captions.is_empty() {
            return Err(HistoryError::Invalid);
        }
        let snapshot = serde_json::to_string(&session).map_err(|_| HistoryError::Invalid)?;
        // Renaming is safe. Replacing the evidence for edited notes is not.
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM library_items l WHERE l.live_id=?1 AND l.live_snapshot<>?2
                AND (EXISTS(SELECT 1 FROM note_versions v WHERE v.number=l.number)
                  OR EXISTS(SELECT 1 FROM caption_rosters c WHERE c.number=l.number)
                  OR EXISTS(SELECT 1 FROM caption_edits e WHERE e.number=l.number)
                  OR EXISTS(SELECT 1 FROM caption_refinements f WHERE f.number=l.number)))",
            params![id, snapshot],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(HistoryError::Conflict);
        }
        let title = live_title(&session);
        if tx.execute(
            "UPDATE library_items SET live_revision=live_revision+(live_snapshot<>?1), live_snapshot=?1,
                    title=CASE WHEN title_edited=0 THEN ?2 ELSE title END WHERE live_id=?3",
            params![snapshot, title, id],
        )? == 0
        {
            tx.execute(
                "INSERT INTO library_items(title,created_at,live_id,live_snapshot)
                 VALUES(?1,?2,?3,?4)",
                params![title, session.summary.created_at, id, snapshot],
            )?;
        }
        let row = tx.query_row(
            "SELECT number,title,created_at,transcript_id,live_revision FROM library_items WHERE live_id=?1",
            [id],
            read_item,
        )?;
        tx.commit()?;
        if session.summary.finished_at.is_some() {
            history.acknowledge_archive(id)?;
        }
        let mut receipt = CaptionSaveReceipt::new(row, &session);
        receipt.caption_version = Some(session.caption_version.unwrap_or(0));
        Ok(Some(receipt))
    }

    pub fn live_save_receipt(
        &self,
        history: &LiveHistory,
        id: &str,
    ) -> Result<Option<CaptionSaveReceipt>, HistoryError> {
        if !self.path.try_exists()? {
            return Ok(None);
        }
        let row: Option<(LibraryItem, String)> = self.conn()?.query_row(
            "SELECT number,title,created_at,transcript_id,live_revision,live_snapshot FROM library_items WHERE live_id=?1",
            [id], |row| Ok((read_item(row)?, row.get(5)?)),
        ).optional()?;
        let Some((item, json)) = row else {
            return Ok(None);
        };
        let saved: SavedSession = serde_json::from_str(&json).map_err(|_| HistoryError::Invalid)?;
        let mut receipt = CaptionSaveReceipt::new(item, &saved);
        if saved.caption_version.is_none() {
            // Older snapshots predate the content counter. Compare their captions once on open.
            let current = history.open(id)?;
            if saved.captions == current.captions {
                receipt.caption_version = Some(current.caption_version.unwrap_or(0));
            }
        }
        Ok(Some(receipt))
    }

    pub fn open_library_live(&self, number: i64) -> Result<SavedSession, HistoryError> {
        self.live_library_snapshot(number, None)
            .map(|saved| saved.session)
    }

    pub fn validate_live_glossary_evidence(
        &self,
        number: i64,
        revision: i64,
        candidates: &[GlossaryCandidateEvidence],
    ) -> Result<(), String> {
        self.live_library_snapshot(number, Some(revision))
            .map_err(|error| error.to_string())?
            .session
            .validate_glossary_evidence(candidates)
    }

    pub(crate) fn live_library_item(
        &self,
        number: i64,
        revision: i64,
    ) -> Result<LibraryItem, HistoryError> {
        if !self.path.try_exists()? {
            return Err(HistoryError::Conflict);
        }
        self.conn()?
            .query_row(
                "SELECT number,title,created_at,transcript_id,live_revision FROM library_items
             WHERE number=?1 AND live_revision=?2 AND live_id IS NOT NULL",
                params![number, revision],
                read_item,
            )
            .optional()?
            .ok_or(HistoryError::Conflict)
    }

    pub fn live_library_snapshot(
        &self,
        number: i64,
        revision: Option<i64>,
    ) -> Result<LibrarySnapshot, HistoryError> {
        if !self.path.try_exists()? {
            return Err(HistoryError::Conflict);
        }
        let (item, snapshot): (_, String) = self
            .conn()?
            .query_row(
                "SELECT number,title,created_at,transcript_id,live_revision,live_snapshot
                 FROM library_items WHERE number=?1 AND live_id IS NOT NULL
                   AND (?2 IS NULL OR live_revision=?2)",
                params![number, revision],
                |row| Ok((read_item(row)?, row.get(5)?)),
            )
            .optional()?
            .ok_or(HistoryError::Conflict)?;
        let session = serde_json::from_str(&snapshot).map_err(|_| HistoryError::Invalid)?;
        Ok(LibrarySnapshot { item, session })
    }

    pub fn resolve_library_citation(
        &self,
        citation: LibraryCitation,
        accepted_revision: Option<i64>,
    ) -> Result<LibraryCitationResolution, HistoryError> {
        let expected_revision = accepted_revision.unwrap_or(citation.revision);
        if citation.number <= 0 || citation.revision <= 0 || expected_revision <= 0 {
            return Err(HistoryError::Invalid);
        }
        let snapshot = match self.live_library_snapshot(citation.number, None) {
            Ok(snapshot) => snapshot,
            Err(HistoryError::Conflict) => return Ok(LibraryCitationResolution::MissingRecord),
            Err(error) => return Err(error),
        };
        let current_revision = snapshot.item.revision;
        // Imported archives can start at zero. Always resolve by the stored sequence.
        let has_caption = snapshot
            .session
            .captions
            .iter()
            .any(|caption| caption.sequence == citation.sequence);
        Ok(if current_revision != expected_revision {
            LibraryCitationResolution::VersionMismatch {
                current_revision,
                has_caption,
            }
        } else if has_caption {
            LibraryCitationResolution::Opened { snapshot }
        } else {
            LibraryCitationResolution::MissingCaption
        })
    }

    pub fn rename_library_item(
        &self,
        number: i64,
        title: &str,
    ) -> Result<LibraryItem, HistoryError> {
        self.rename_library_row(number, title, false)
    }

    pub fn rename_live_library_item(
        &self,
        number: i64,
        title: &str,
    ) -> Result<LibraryItem, HistoryError> {
        self.rename_library_row(number, title, true)
    }

    fn rename_library_row(
        &self,
        number: i64,
        title: &str,
        live_only: bool,
    ) -> Result<LibraryItem, HistoryError> {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 120 || title.chars().any(char::is_control) {
            return Err(HistoryError::Invalid);
        }
        if !self.path.try_exists()? {
            return Err(HistoryError::Conflict);
        }
        let db = self.conn()?;
        db.query_row(
            "UPDATE library_items SET live_revision=live_revision+(title<>?1),title=?1,title_edited=1
             WHERE number=?2 AND (NOT ?3 OR live_id IS NOT NULL)
             RETURNING number,title,created_at,transcript_id,live_revision",
            params![title, number, live_only],
            read_item,
        )
        .optional()?
        .ok_or(HistoryError::Conflict)
    }

    pub fn remove_library_live(&self, number: i64) -> Result<(), HistoryError> {
        if !self.path.try_exists()?
            || self.conn()?.execute(
                "DELETE FROM library_items WHERE number=?1 AND live_id IS NOT NULL",
                [number],
            )? == 0
        {
            return Err(HistoryError::Conflict);
        }
        Ok(())
    }
}

fn live_title(session: &SavedSession) -> String {
    let title = session
        .captions
        .iter()
        .flat_map(|caption| caption.original.split(['.', '?', '!', '\n']))
        .map(str::trim)
        .find(|phrase| {
            phrase.chars().filter(|c| c.is_alphanumeric()).count() >= 8
                && !["안녕하십니까", "안녕하세요", "감사합니다"]
                    .iter()
                    .any(|greeting| phrase.starts_with(greeting))
        })
        .or_else(|| {
            session
                .captions
                .iter()
                .map(|row| row.original.trim())
                .find(|line| !line.is_empty())
        })
        .unwrap_or("실시간 자막")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    const LIMIT: usize = 42;
    let mut shortened: String = title.chars().take(LIMIT).collect();
    if shortened.len() < title.len() {
        shortened.push('…');
    }
    shortened
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn saved_record(
        store: &TranscriptStore,
        name: &str,
        created_at: i64,
        captions: Vec<Value>,
    ) -> i64 {
        let snapshot = json!({
            "id": name, "created_at": created_at, "finished_at": created_at + 100,
            "incomplete": false, "source": "both", "direction": "ko-en", "captions": captions,
        });
        store
            .conn()
            .unwrap()
            .query_row(
                "INSERT INTO library_items(title, created_at, live_id, live_snapshot)
             VALUES (?1, ?2, ?1, ?3) RETURNING number",
                params![name, created_at, snapshot.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn line(sequence: u64, end_ms: u64, original: &str, translation: Option<&str>) -> Value {
        json!({ "sequence": sequence, "input": "system", "end_ms": end_ms, "original": original,
            "translation": translation, "translation_error": "오류 문구" })
    }

    #[test]
    fn export_names_use_selected_edition_date_subject_and_caption_counter() {
        use crate::transcript_store::{NoteBody, ReportOptions};
        let dir = tempfile::tempdir().unwrap();
        let store = TranscriptStore::new(dir.path().join("archive.sqlite3"));
        let create = |name: &str, ts| {
            saved_record(
                &store,
                name,
                ts,
                vec![line(1, 1200, "안녕하세요. 첫 발언입니다.", None)],
            )
        };
        let one = create("비공개 첫 문장", 1797149396000i64);
        let mut options = ReportOptions {
            minutes: None,
            original: true,
            translation: false,
            correction: None,
            refinement: None,
            input: None,
        };
        let before = store.export_stem(one, 1, &options).unwrap();
        assert!(before.ends_with("_회의_자막원문_s01"));
        let note = NoteBody {
            document_type: Default::default(),
            title: "검색API / 배포검토 회의록".into(),
            date: "2026-12-13".into(),
            attendees: "".into(),
            entries: vec![],
        };
        store.save_note(one, 1, 0, note.clone()).unwrap();
        store
            .save_note(
                one,
                1,
                1,
                NoteBody {
                    title: "서버 점검".into(),
                    date: "2026-12-14".into(),
                    ..note.clone()
                },
            )
            .unwrap();
        options.original = false;
        options.minutes = Some(1);
        assert_eq!(
            store.export_stem(one, 1, &options).unwrap(),
            "2026-12-13_검색API-배포검토_회의록_v01"
        );
        options.minutes = Some(2);
        assert_eq!(
            store.export_stem(one, 1, &options).unwrap(),
            "2026-12-14_서버-점검_회의록_v02"
        );
        options.minutes = Some(3);
        assert!(store.export_stem(one, 1, &options).is_err());
        options.minutes = Some(1);
        assert!(store.export_stem(one, 2, &options).is_err());
        let other = create("같은 주제", 1797156596000);
        store.save_note(other, 1, 0, note.clone()).unwrap();
        let timed = store.export_stem(one, 1, &options).unwrap();
        assert!(
            regex::Regex::new(r"^2026-12-13_[0-9]{4}_검색API-배포검토_회의록_v01$")
                .unwrap()
                .is_match(&timed),
            "{timed}"
        );
        let no_date = create("일자 없는 발언", 0);
        store
            .save_note(
                no_date,
                1,
                0,
                NoteBody {
                    date: String::new(),
                    ..note
                },
            )
            .unwrap();
        assert!(store
            .export_stem(no_date, 1, &options)
            .unwrap()
            .starts_with("날짜미상_"));
    }

    #[test]
    fn export_uses_the_saved_revision_and_preserves_both_inputs_and_languages() {
        let folder = tempfile::tempdir().unwrap();
        let store = TranscriptStore::new(folder.path().join("library.sqlite3"));
        let mut microphone = line(104, 90_000, "배포합니다.", Some("Deploy."));
        microphone["input"] = json!("microphone");
        let captions = vec![line(87, 90_000, "확인 중", None), microphone];
        let number = saved_record(&store, "기술 검토", 1000, captions.clone());
        let snapshot = store.live_library_snapshot(number, Some(1)).unwrap();
        let text = folder.path().join("captions.txt");
        std::fs::write(&text, "previous export").unwrap();
        snapshot
            .export_captions(CaptionExportFormat::Txt, &text, None)
            .unwrap();
        assert_eq!(std::fs::read_to_string(&text).unwrap(), "previous export");
        let first_copy = folder.path().join("captions_사본2.txt");
        assert_eq!(std::fs::read_to_string(&first_copy).unwrap(), format!(
            "기술 검토\n보관함 #{number:04}, 버전 1\n\n[00:01:30] 시스템 소리 · 발언 순번 87\n확인 중\n\n[00:01:30] 마이크 · 발언 순번 104\n배포합니다.\nDeploy.\n"
        ));
        let json = folder.path().join("captions.json");
        store
            .live_library_snapshot(number, Some(1))
            .unwrap()
            .export_captions(CaptionExportFormat::Json, &json, None)
            .unwrap();
        let decoded: Value = serde_json::from_slice(&std::fs::read(&json).unwrap()).unwrap();
        assert_eq!(decoded["session"]["captions"], json!(captions));
        assert_eq!(decoded["number"], number);
        assert_eq!(decoded["revision"], 1);
        store
            .live_library_snapshot(number, Some(1))
            .unwrap()
            .export_captions(
                CaptionExportFormat::Json,
                &json,
                Some(AudioInput::Microphone),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&json).unwrap()).unwrap(),
            decoded
        );
        let mic: Value = serde_json::from_slice(
            &std::fs::read(folder.path().join("captions_사본2.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(mic["export_input"], "microphone");
        assert_eq!(mic["session"]["captions"], json!([captions[1]]));
        assert_eq!(mic["revision"], 1);
        store
            .live_library_snapshot(number, Some(1))
            .unwrap()
            .export_captions(CaptionExportFormat::Txt, &text, Some(AudioInput::System))
            .unwrap();
        let system = std::fs::read_to_string(folder.path().join("captions_사본3.txt")).unwrap();
        assert!(system.contains("내보낸 입력 · 시스템 소리") && system.contains("발언 순번 87"));
        assert!(!system.contains("배포합니다.") && !system.contains("발언 순번 104"));
        store.rename_live_library_item(number, "다른 제목").unwrap();
        assert!(matches!(
            store.live_library_snapshot(number, Some(1)),
            Err(HistoryError::Conflict)
        ));
    }

    #[test]
    fn caption_matching_preserves_case_and_whitespace_in_excerpts() {
        assert_eq!(
            caption_excerpt("\u{feff} A\x0bB \u{feff}", "a b").as_deref(),
            Some("A B")
        );
        assert_eq!(
            caption_excerpt("모델\u{00a0}\u{0085}선택", "모델 선택").as_deref(),
            Some("모델 선택")
        );
        let preceded = format!("{}TeST result", "context ".repeat(20));
        assert!(caption_excerpt(&preceded, "test")
            .is_some_and(|excerpt| excerpt.starts_with('…') && excerpt.ends_with("TeST result")));
    }

    #[test]
    fn library_caption_search_matches_literal_source_and_translation_near_the_excerpt() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("library.sqlite3");
        let store = TranscriptStore::new(path.clone());
        assert!(store
            .search_library_captions("기술", None)
            .unwrap()
            .hits
            .is_empty());
        assert!(!path.exists());
        let source = format!(
            "{}기술 검토 결과입니다.",
            "앞에 있는 기술과 무관한 설명. ".repeat(20)
        );
        let decomposed = "모델 선택".nfd().collect::<String>();
        let number = saved_record(
            &store,
            "검색 키워드와 다른 제목",
            100,
            vec![
                line(4, 1_000, &decomposed, Some("Use deployment_v2.")),
                line(
                    7,
                    2_000,
                    "문서를 열었습니다.",
                    Some("PACKET\n\u{0085}  Loss 10%"),
                ),
                line(9, 3_000, &source, Some("A technical review.")),
                line(
                    11,
                    4_000,
                    "Deployment_v2를 확인했습니다.",
                    Some("Test deployment_v2 again."),
                ),
            ],
        );
        let hit = store
            .search_library_captions("모델 선택", None)
            .unwrap()
            .hits
            .pop()
            .unwrap();
        assert_eq!(hit.position.number, number);
        assert_eq!(hit.position.sequence, 4);
        assert!(matches!(hit.field, CaptionField::Original));
        let translation = store
            .search_library_captions(" packet    loss 10% ", None)
            .unwrap();
        assert_eq!(translation.hits.len(), 1);
        assert_eq!(translation.hits[0].excerpt, "PACKET Loss 10%");
        assert!(matches!(
            translation.hits[0].field,
            CaptionField::Translation
        ));
        for query in ["deployment_v2", "_"] {
            assert_eq!(
                store
                    .search_library_captions(query, None)
                    .unwrap()
                    .hits
                    .len(),
                2
            );
        }
        assert!(store
            .search_library_captions("오류 문구", None)
            .unwrap()
            .hits
            .is_empty());
        assert!(store
            .search_library_captions("검색 키워드", None)
            .unwrap()
            .hits
            .is_empty());
        let late = store
            .search_library_captions("기술 검토 결과", None)
            .unwrap();
        assert!(late.hits[0].excerpt.starts_with('…'));
        assert!(late.hits[0].excerpt.contains("기술 검토 결과"));
    }

    #[test]
    fn library_caption_search_pages_across_tied_timestamps_and_uses_saved_revisions() {
        let folder = tempfile::tempdir().unwrap();
        let store = TranscriptStore::new(folder.path().join("library.sqlite3"));
        let older = saved_record(
            &store,
            "이전 기록",
            100,
            vec![line(3, 1_000, "공통 기술 키워드", None)],
        );
        let newer = saved_record(
            &store,
            "최근 기록",
            100,
            (1..=26)
                .map(|sequence| line(sequence * 2, 1_000, "공통 기술 키워드", None))
                .collect(),
        );
        let first = store.search_library_captions("기술 키워드", None).unwrap();
        assert_eq!(first.hits.len(), 25);
        assert!(first.hits.iter().all(|hit| hit.position.number == newer));
        assert_eq!(first.hits.last().unwrap().position.sequence, 50);
        let second = store
            .search_library_captions("기술 키워드", first.next)
            .unwrap();
        let identities: Vec<_> = second
            .hits
            .iter()
            .map(|hit| (hit.position.number, hit.position.sequence))
            .collect();
        assert_eq!(identities, [(newer, 52), (older, 3)]);
        assert!(second.next.is_none());
        let hit = &second.hits[0];
        assert!(store
            .live_library_snapshot(newer, Some(hit.revision))
            .is_ok());
        store.rename_live_library_item(newer, "고친 제목").unwrap();
        assert!(matches!(
            store.live_library_snapshot(newer, Some(hit.revision)),
            Err(HistoryError::Conflict)
        ));
        assert_eq!(
            store
                .search_library_captions("기술 키워드", None)
                .unwrap()
                .hits[0]
                .title,
            "고친 제목"
        );
        store.remove_library_live(newer).unwrap();
        assert_eq!(
            store
                .search_library_captions("기술 키워드", None)
                .unwrap()
                .hits
                .len(),
            1
        );
    }

    #[test]
    fn review22_imported_sequence_zero_requires_an_exact_match() {
        let folder = tempfile::tempdir().unwrap();
        let store = TranscriptStore::new(folder.path().join("library.sqlite3"));
        let number = saved_record(
            &store,
            "불러온 기술 회의",
            100,
            vec![line(0, 0, "Redis 응답 시간", None)],
        );
        let citation = |number| LibraryCitation {
            number,
            revision: 1,
            sequence: 0,
        };
        assert!(matches!(
            store.resolve_library_citation(citation(number), None),
            Ok(LibraryCitationResolution::Opened { .. })
        ));
        let other = saved_record(
            &store,
            "발언 1부터 시작",
            200,
            vec![line(1, 0, "첫 발언", None)],
        );
        assert!(matches!(
            store.resolve_library_citation(citation(other), None),
            Ok(LibraryCitationResolution::MissingCaption)
        ));
        assert!(store.resolve_library_citation(citation(0), None).is_err());
        store
            .rename_live_library_item(number, "변경".into())
            .unwrap();
        assert!(matches!(
            store.resolve_library_citation(citation(number), None),
            Ok(LibraryCitationResolution::VersionMismatch {
                current_revision: 2,
                has_caption: true
            })
        ));
    }

    #[test]
    fn citation_resolves_the_requested_sequence_only_in_the_approved_revision() {
        let folder = tempfile::tempdir().unwrap();
        let store = TranscriptStore::new(folder.path().join("library.sqlite3"));
        let number = saved_record(
            &store,
            "인용 시험 기록",
            100,
            vec![
                line(85, 1_000, "같은 시각의 앞 발언", None),
                line(87, 1_000, "인용한 발언", None),
            ],
        );
        let citation = |revision, sequence| LibraryCitation {
            number,
            revision,
            sequence,
        };
        let Ok(LibraryCitationResolution::Opened { snapshot }) =
            store.resolve_library_citation(citation(1, 87), None)
        else {
            panic!("the exact citation did not open");
        };
        assert_eq!(snapshot.item.revision, 1);
        assert_eq!(snapshot.session.captions[1].original, "인용한 발언");
        assert!(matches!(
            store.resolve_library_citation(citation(1, 86), None),
            Ok(LibraryCitationResolution::MissingCaption)
        ));
        store.rename_live_library_item(number, "2판").unwrap();
        assert!(matches!(
            store.resolve_library_citation(citation(1, 87), None),
            Ok(LibraryCitationResolution::VersionMismatch {
                current_revision: 2,
                has_caption: true
            })
        ));
        assert!(matches!(
            store.resolve_library_citation(citation(1, 86), None),
            Ok(LibraryCitationResolution::VersionMismatch {
                current_revision: 2,
                has_caption: false
            })
        ));
        store.rename_live_library_item(number, "3판").unwrap();
        assert!(matches!(
            store.resolve_library_citation(citation(1, 87), Some(2)),
            Ok(LibraryCitationResolution::VersionMismatch {
                current_revision: 3,
                has_caption: true
            })
        ));
        let Ok(LibraryCitationResolution::Opened { snapshot }) =
            store.resolve_library_citation(citation(1, 87), Some(3))
        else {
            panic!("the approved current version did not open");
        };
        assert_eq!(snapshot.item.revision, 3);
        store.remove_library_live(number).unwrap();
        assert!(matches!(
            store.resolve_library_citation(citation(3, 87), None),
            Ok(LibraryCitationResolution::MissingRecord)
        ));
    }
}
