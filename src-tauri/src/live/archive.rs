pub(super) mod quality;
use super::{
    AudioInput, CaptureSource, LiveDirection, LiveEngine, SubtitleEvent, WhisperTranslator,
};
use crate::history::{Cursor, HistoryError};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone)]
pub struct LiveHistory {
    path: PathBuf,
}

#[derive(Debug, Deserialize, Serialize)]
struct SessionOptions {
    source: CaptureSource,
    direction: LiveDirection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    engine: Option<LiveEngine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    whisper_translator: Option<WhisperTranslator>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SessionSummary {
    pub(crate) id: String,
    pub(crate) created_at: i64,
    pub(crate) finished_at: Option<i64>,
    incomplete: bool,
    #[serde(flatten)]
    options: SessionOptions,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SavedSession {
    #[serde(flatten)]
    pub(crate) summary: SessionSummary,
    pub(crate) captions: Vec<SavedCaption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) caption_version: Option<u64>,
}

#[derive(Deserialize)]
pub struct GlossaryCandidateEvidence {
    sequence: u64,
    korean: String,
    english: String,
    aliases: Vec<String>,
}

impl SavedSession {
    pub(crate) fn direction(&self) -> LiveDirection {
        self.summary.options.direction
    }

    pub(crate) fn validate_glossary_evidence(
        &self,
        candidates: &[GlossaryCandidateEvidence],
    ) -> Result<(), String> {
        if candidates.is_empty() || candidates.len() > 20 {
            return Err("용어 후보는 한 번에 1개에서 20개까지 확인할 수 있습니다.".into());
        }
        let language = self.summary.options.direction.source_language();
        for (index, candidate) in candidates.iter().enumerate() {
            let number = index + 1;
            let caption = self
                .captions
                .iter()
                .find(|caption| caption.sequence == candidate.sequence)
                .ok_or_else(|| format!("{number}번 후보의 발언 순번이 이 기록에 없습니다."))?;
            if candidate.aliases.len() > 100
                || std::iter::once(&candidate.korean)
                    .chain(std::iter::once(&candidate.english))
                    .chain(candidate.aliases.iter())
                    .any(|word| {
                        word.trim() != word
                            || word.len() > 192
                            || word
                                .chars()
                                .any(|c| c.is_control() || matches!(c, '|' | ','))
                    })
            {
                return Err(format!(
                    "{number}번 후보의 표기나 별칭 형식이 올바르지 않습니다."
                ));
            }
            let short_code =
                |s: &str| (2..=5).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphabetic());
            if (short_code(&candidate.korean)
                && short_code(&candidate.english)
                && candidate.korean != candidate.english)
                || candidate
                    .aliases
                    .iter()
                    .any(|a| short_code(a) && a != &candidate.korean && a != &candidate.english)
            {
                return Err(format!(
                    "{number}번 후보의 짧은 영문 약어를 다른 용어로 자동 교정할 수 없습니다."
                ));
            }
            let term = format!(
                "{} | {} | {}",
                candidate.korean,
                candidate.english,
                candidate.aliases.join(", ")
            );
            let glossary = super::glossary::LiveGlossary::parse(&term)
                .map_err(|error| format!("{number}번 후보: {error}"))?;
            if !glossary.attests(&caption.original, language, &candidate.aliases) {
                return Err(format!(
                    "{number}번 후보의 표기나 별칭이 해당 원문에 독립된 용어로 나오지 않습니다."
                ));
            }
        }
        Ok(())
    }
}
#[derive(Debug, Deserialize, Serialize, PartialEq)]
pub struct SavedCaption {
    pub(crate) sequence: u64,
    pub(crate) input: AudioInput,
    pub(crate) end_ms: u64,
    pub(crate) original: String,
    pub(crate) translation: Option<String>,
    pub(crate) translation_error: Option<String>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn read_json<T: serde::de::DeserializeOwned>(row: &Row<'_>, column: usize) -> rusqlite::Result<T> {
    serde_json::from_str(&row.get::<_, String>(column)?).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn read_caption(row: &Row<'_>) -> rusqlite::Result<SavedCaption> {
    Ok(SavedCaption {
        sequence: row.get(0)?,
        input: read_json(row, 1)?,
        end_ms: row.get(2)?,
        original: row.get(3)?,
        translation: row.get(4)?,
        translation_error: row.get(5)?,
    })
}

fn read_summary(row: &Row<'_>) -> rusqlite::Result<SessionSummary> {
    Ok(SessionSummary {
        id: row.get(0)?,
        created_at: row.get(1)?,
        finished_at: row.get(2)?,
        incomplete: row.get(3)?,
        options: read_json(row, 4)?,
    })
}

impl LiveHistory {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn connect(&self) -> Result<Connection, HistoryError> {
        let db = crate::local_db::connect(&self.path)?;
        db.execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE IF NOT EXISTS live_sessions (
                 id TEXT PRIMARY KEY NOT NULL,
                 created_at INTEGER NOT NULL,
                 finished_at INTEGER,
                 incomplete INTEGER NOT NULL DEFAULT 0,
                 options TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS pending_recovery(
                 session_id TEXT PRIMARY KEY REFERENCES live_sessions(id) ON DELETE CASCADE
             );
             CREATE INDEX IF NOT EXISTS live_sessions_order ON live_sessions(created_at, id);
             CREATE TABLE IF NOT EXISTS live_captions (
                 session_id TEXT NOT NULL REFERENCES live_sessions(id) ON DELETE CASCADE,
                 sequence INTEGER NOT NULL,
                 input TEXT NOT NULL,
                 end_ms INTEGER NOT NULL,
                 original TEXT NOT NULL,
                 translation TEXT,
                 translation_error TEXT,
                 PRIMARY KEY(session_id, sequence)
             );
             CREATE TABLE IF NOT EXISTS live_caption_spellings (
                 session_id TEXT NOT NULL,
                 sequence INTEGER NOT NULL,
                 recognized TEXT NOT NULL,
                 PRIMARY KEY(session_id,sequence),
                 FOREIGN KEY(session_id,sequence) REFERENCES live_captions(session_id,sequence) ON DELETE CASCADE
             );
             CREATE TABLE IF NOT EXISTS live_boundary_checks (
                 session_id TEXT NOT NULL, sequence INTEGER NOT NULL, prior INTEGER NOT NULL,
                 PRIMARY KEY(session_id,sequence),
                 FOREIGN KEY(session_id,sequence) REFERENCES live_captions(session_id,sequence) ON DELETE CASCADE,
                 FOREIGN KEY(session_id,prior) REFERENCES live_captions(session_id,sequence) ON DELETE CASCADE
             );
             CREATE INDEX IF NOT EXISTS live_boundary_prior ON live_boundary_checks(session_id,prior);
             CREATE TABLE IF NOT EXISTS live_caption_versions (
                 session_id TEXT PRIMARY KEY REFERENCES live_sessions(id) ON DELETE CASCADE,
                 version INTEGER NOT NULL
             );
             CREATE TRIGGER IF NOT EXISTS live_original_version AFTER INSERT ON live_captions BEGIN
                 INSERT INTO live_caption_versions VALUES(NEW.session_id, 1)
                 ON CONFLICT(session_id) DO UPDATE SET version=version+1;
             END;
             CREATE TRIGGER IF NOT EXISTS live_translation_version AFTER UPDATE OF translation, translation_error ON live_captions BEGIN
                 INSERT INTO live_caption_versions VALUES(NEW.session_id, 1)
                 ON CONFLICT(session_id) DO UPDATE SET version=version+1;
             END;",
        )?;
        Ok(db)
    }

    // Shared by every active recording. The OS drops locks even on a forced exit.
    fn recovery_guard(&self, recording: bool) -> Result<std::fs::File, HistoryError> {
        let path = self.path.with_extension("recovery-lock");
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        if recording {
            file.try_lock_shared()
        } else {
            file.try_lock()
        }
        .map_err(|_| HistoryError::Conflict)?;
        Ok(file)
    }

    pub fn unfinished(&self) -> Result<Vec<SessionSummary>, HistoryError> {
        if !self.path.try_exists()? {
            return Ok(Vec::new());
        }
        let _guard = match self.recovery_guard(false) {
            Err(HistoryError::Conflict) => return Ok(Vec::new()),
            result => result?,
        };
        let db = self.connect()?;
        let mut query = db.prepare(
            "SELECT id,created_at,finished_at,incomplete,options FROM live_sessions
            WHERE (finished_at IS NULL OR id IN (SELECT session_id FROM pending_recovery))
            AND EXISTS(SELECT 1 FROM live_captions WHERE session_id=live_sessions.id)
            ORDER BY created_at DESC LIMIT 25",
        )?;
        let rows = query
            .query_map([], read_summary)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn recover_to_library(
        &self,
        store: &crate::transcript_store::TranscriptStore,
        id: &str,
    ) -> Result<crate::transcript_store::CaptionSaveReceipt, HistoryError> {
        let _guard = self.recovery_guard(false)?;
        let mut db = self.connect()?;
        // The two databases commit independently. A crash or full disk between
        // these commits leaves an actionable recovery request for the next launch.
        let tx = db.transaction()?;
        tx.execute("INSERT OR IGNORE INTO pending_recovery SELECT id FROM live_sessions
            WHERE id=?1 AND finished_at IS NULL AND EXISTS(SELECT 1 FROM live_captions WHERE session_id=?1)", [id])?;
        if tx.execute(
            "UPDATE live_sessions SET incomplete=CASE WHEN finished_at IS NULL THEN 1 ELSE incomplete END,
                finished_at=coalesce(finished_at,created_at+(SELECT MAX(end_ms) FROM live_captions WHERE session_id=?1))
                WHERE id=?1 AND id IN (SELECT session_id FROM pending_recovery)",
            [id],
        )? != 1
        {
            return Err(HistoryError::Conflict);
        }
        tx.commit()?;
        store.save_live_captions(self, id)
    }

    pub(crate) fn acknowledge_archive(&self, id: &str) -> Result<(), HistoryError> {
        self.connect()?
            .execute("DELETE FROM pending_recovery WHERE session_id=?1", [id])?;
        Ok(())
    }

    pub fn list(&self, cursor: Option<&Cursor>) -> Result<Vec<SessionSummary>, HistoryError> {
        if !self.path.try_exists()? {
            return Ok(Vec::new());
        }
        let db = self.connect()?;
        let mut query = db.prepare(
            "SELECT id, created_at, finished_at, incomplete, options FROM live_sessions
             WHERE (?1 IS NULL OR (created_at, id) < (?1, ?2))
               AND EXISTS (SELECT 1 FROM live_captions WHERE session_id=live_sessions.id)
             ORDER BY created_at DESC, id DESC LIMIT 25",
        )?;
        let items = query
            .query_map(
                params![cursor.map(|c| c.created_at), cursor.map(|c| &c.id)],
                read_summary,
            )?
            .collect::<Result<_, _>>()?;
        Ok(items)
    }

    // A delayed first preview can predate the entire UI cache. Restrict the rank
    // to originals already delivered when the UI asked, even if more committed since.
    pub fn caption_rank(
        &self,
        id: &str,
        sequence: u64,
        observed: u32,
    ) -> Result<u32, HistoryError> {
        let db = self.connect()?;
        Ok(db.query_row(
            "SELECT COUNT(*) FROM (SELECT sequence FROM live_captions WHERE session_id=?1
             ORDER BY rowid LIMIT ?2) WHERE sequence < ?3",
            params![id, observed, sequence],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn has_caption(&self, id: &str, seq: u64) -> Result<bool, HistoryError> {
        if !self.path.try_exists()? {
            return Ok(false);
        }
        Ok(self.connect()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM live_captions WHERE session_id=?1 AND sequence=?2)",
            params![id, seq],
            |row| row.get(0),
        )?)
    }
    pub fn has_session(&self, id: &str) -> Result<bool, HistoryError> {
        if !self.path.try_exists()? {
            return Ok(false);
        }
        Ok(self.connect()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM live_sessions WHERE id=?1)",
            [id],
            |row| row.get(0),
        )?)
    }

    /// Fetch only the requested page. Keep translated text out of the bookmark index.
    pub fn marked_page(
        &self,
        id: &str,
        sequences: &[u64],
        query: &str,
        page: u32,
    ) -> Result<(Vec<SavedCaption>, usize), HistoryError> {
        if sequences.is_empty() {
            return Ok((vec![], 0));
        }
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        let ids = serde_json::to_string(sequences).map_err(|_| HistoryError::Invalid)?;
        let filter = "FROM live_captions WHERE session_id=?1
            AND sequence IN (SELECT value FROM json_each(?2))
            AND (?3='' OR instr(lower(original), lower(?3))
               OR instr(lower(translation), lower(?3)) OR instr(CAST(sequence AS TEXT), ?3))";
        let total = tx.query_row(
            &format!("SELECT count(*) {filter}"),
            params![id, ids, query],
            |r| r.get(0),
        )?;
        let mut stmt = tx.prepare(&format!(
            "SELECT sequence,input,end_ms,original,translation,translation_error
             {filter} ORDER BY sequence LIMIT 25 OFFSET ?4"
        ))?;
        let rows = stmt
            .query_map(params![id, ids, query, u64::from(page) * 25], read_caption)?
            .collect::<rusqlite::Result<_>>()?;
        Ok((rows, total))
    }

    pub fn caption_page(&self, id: &str, offset: u32) -> Result<Vec<SavedCaption>, HistoryError> {
        if !self.path.try_exists()? {
            return Err(HistoryError::Conflict);
        }
        let db = self.connect()?;
        let mut query = db.prepare(
            "SELECT sequence, input, end_ms, original, translation, translation_error
             FROM live_captions WHERE session_id=?1 ORDER BY sequence LIMIT 100 OFFSET ?2",
        )?;
        let page = query
            .query_map(params![id, offset], read_caption)?
            .collect::<Result<_, _>>()?;
        Ok(page)
    }

    pub fn open(&self, id: &str) -> Result<SavedSession, HistoryError> {
        if !self.path.try_exists()? {
            return Err(HistoryError::Conflict);
        }
        let mut db = self.connect()?;
        let read = db.transaction()?;
        let summary = read
            .query_row(
                "SELECT id, created_at, finished_at, incomplete, options FROM live_sessions WHERE id=?1",
                [id],
                read_summary,
            )
            .optional()?
            .ok_or(HistoryError::Conflict)?;
        let captions = read
            .prepare(
                "SELECT sequence, input, end_ms, original, translation, translation_error
                 FROM live_captions WHERE session_id=?1 ORDER BY end_ms, sequence",
            )?
            .query_map([id], read_caption)?
            .collect::<Result<_, _>>()?;
        let caption_version = read
            .query_row(
                "SELECT version FROM live_caption_versions WHERE session_id=?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(SavedSession {
            summary,
            captions,
            caption_version,
        })
    }

    // Local history only. Library snapshots, exports and sharing use open().
    pub fn spellings(
        &self,
        id: &str,
    ) -> Result<std::collections::BTreeMap<u64, String>, HistoryError> {
        let db = self.connect()?;
        let mut query = db.prepare(
            "SELECT sequence,recognized FROM live_caption_spellings WHERE session_id=?1",
        )?;
        let rows = query.query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn boundary_checks(
        &self,
        id: &str,
    ) -> Result<std::collections::BTreeMap<u64, u64>, HistoryError> {
        let db = self.connect()?;
        let mut query =
            db.prepare("SELECT sequence,prior FROM live_boundary_checks WHERE session_id=?1")?;
        let rows = query.query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn delete(&self, id: &str) -> Result<(), HistoryError> {
        if !self.path.try_exists()? {
            return Err(HistoryError::Conflict);
        }
        let changed = self
            .connect()?
            .execute("DELETE FROM live_sessions WHERE id=?1", [id])?;
        if changed == 0 {
            return Err(HistoryError::Conflict);
        }
        Ok(())
    }
}

pub(super) struct Recording {
    _guard: std::fs::File,
    store: LiveHistory,
    id: String,
    started: Instant,
}

impl Recording {
    pub(super) async fn begin(
        store: &LiveHistory,
        source: CaptureSource,
        direction: LiveDirection,
        engine: Option<LiveEngine>,
        whisper_translator: Option<WhisperTranslator>,
    ) -> Result<Self, String> {
        let started = Instant::now();
        let created_at = now_ms();
        let owned_store = store.clone();
        let (id, guard) = on_disk(move || {
            let id = uuid::Uuid::new_v4().to_string();
            let options = serde_json::to_string(&SessionOptions {
                source,
                direction,
                engine,
                whisper_translator,
            })
            .map_err(|_| HistoryError::Invalid)?;
            let db = owned_store.connect()?;
            let guard = owned_store.recovery_guard(true)?;
            db.execute(
                "INSERT INTO live_sessions(id, created_at, options) VALUES(?1, ?2, ?3)",
                params![id, created_at, options],
            )?;
            Ok((id, guard))
        })
        .await?;
        Ok(Self {
            _guard: guard,
            store: store.clone(),
            id,
            started,
        })
    }

    pub(super) fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn end_ms(&self, last_voice: Instant) -> u64 {
        last_voice
            .saturating_duration_since(self.started)
            .as_millis() as u64
    }

    pub(super) async fn caption(
        &self,
        event: SubtitleEvent,
    ) -> Result<Option<SubtitleEvent>, String> {
        self.caption_with_review(event, None, None).await
    }

    pub(super) async fn caption_with_review(
        &self,
        event: SubtitleEvent,
        recognized: Option<String>,
        check_previous: Option<u64>,
    ) -> Result<Option<SubtitleEvent>, String> {
        let store = self.store.clone();
        let id = self.id.clone();
        on_disk(move || {
            let mut db = store.connect()?;
            let changed = match &event {
                SubtitleEvent::Original { input, sequence, text, end_ms, .. } => {
                    let input = serde_json::to_string(input).map_err(|_| HistoryError::Invalid)?;
                    let tx = db.transaction()?;
                    let count = tx.execute(
                        "INSERT INTO live_captions(session_id, sequence, input, end_ms, original)
                         VALUES(?1, ?2, ?3, ?4, ?5)",
                        params![id, sequence, input, end_ms, text],
                    )?;
                    if let Some(raw) = recognized.filter(|raw| raw != text) {
                        tx.execute("INSERT INTO live_caption_spellings(session_id,sequence,recognized) VALUES(?1,?2,?3)",
                            params![id,sequence,raw])?;
                    }
                    if let Some(prior) = check_previous {
                        // A discarded draft may have consumed a sequence. Never link by ordinal.
                        tx.execute("INSERT INTO live_boundary_checks(session_id,sequence,prior)
                            SELECT session_id,?2,sequence FROM live_captions
                            WHERE session_id=?1 AND sequence=?3 AND sequence<?2 AND input=?4",
                            params![id,sequence,prior,input])?;
                    }
                    tx.commit()?;
                    count
                }
                SubtitleEvent::Translation { sequence, text, .. } => db.execute(
                    "UPDATE live_captions SET translation=?3 WHERE session_id=?1 AND sequence=?2 AND translation IS NOT ?3",
                    params![id, sequence, text],
                )?,
                SubtitleEvent::TranslationUnavailable { sequence, message } => db.execute(
                    "UPDATE live_captions SET translation_error=?3 WHERE session_id=?1 AND sequence=?2 AND translation_error IS NOT ?3",
                    params![id, sequence, message],
                )?,
                _ => return Err(HistoryError::Invalid),
            };
            if changed == 1 { return Ok(Some(event)); }
            // A verifier can confirm the exact translation that was already published.
            if let SubtitleEvent::Translation { sequence, .. } | SubtitleEvent::TranslationUnavailable { sequence, .. } = &event {
                let exists: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM live_captions WHERE session_id=?1 AND sequence=?2)",
                    params![id, sequence], |row| row.get(0),
                )?;
                if exists { return Ok(None); }
            }
            Err(HistoryError::Conflict)
        })
        .await
    }

    #[cfg(test)]
    pub(super) async fn finish(&self, incomplete: bool) -> Result<(), String> {
        self.finish_session(incomplete, false).await.map(|_| ())
    }

    // Only a session retaining confirmed captions has an ID to archive.
    pub(super) async fn finish_session(
        &self,
        incomplete: bool,
        archive_pending: bool,
    ) -> Result<Option<String>, String> {
        let store = self.store.clone();
        let id = self.id.clone();
        on_disk(move || {
            let mut db = store.connect()?;
            let write = db.transaction()?;
            write.execute(
                "DELETE FROM live_sessions WHERE id=?1
                 AND NOT EXISTS (SELECT 1 FROM live_captions WHERE session_id=?1)",
                [id.as_str()],
            )?;
            let saved = write.execute(
                "UPDATE live_sessions SET finished_at=?2, incomplete=?3 WHERE id=?1",
                params![id, now_ms(), incomplete],
            )?;
            if archive_pending && saved > 0 {
                write.execute("INSERT OR IGNORE INTO pending_recovery SELECT id FROM live_sessions WHERE id=?1",[&id])?;
            }
            write.commit()?;
            Ok((saved > 0).then_some(id))
        })
        .await
    }
}

async fn on_disk<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, HistoryError> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| "자막 기록 작업이 중단됐습니다.".to_owned())?
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cohere_korean_boundary_review_survives_a_late_save_but_stays_local() {
        let dir = tempfile::tempdir().unwrap();
        let history = LiveHistory::new(dir.path().join("history.sqlite3"));
        let library =
            crate::transcript_store::TranscriptStore::new(dir.path().join("library.sqlite3"));
        let recording = Recording::begin(
            &history,
            CaptureSource::Both,
            LiveDirection::KoreanOnly,
            Some(LiveEngine::CohereTranscribe2),
            None,
        )
        .await
        .unwrap();
        let id = recording.id().to_owned();
        for (sequence, input, text, prior) in [
            (1, AudioInput::Microphone, "시스템에 접속하는 절차를", None),
            (2, AudioInput::System, "문서를 확인합니다.", None),
            (
                3,
                AudioInput::Microphone,
                "시스템에 접수하는 절차를 확인합니다.",
                Some(1),
            ),
        ] {
            recording
                .caption_with_review(
                    SubtitleEvent::Original {
                        input,
                        sequence,
                        text: text.into(),
                        end_ms: sequence * 5600,
                        after_speech_ms: 0,
                    },
                    None,
                    prior,
                )
                .await
                .unwrap();
        }
        recording.finish(false).await.unwrap();
        drop(recording);
        assert_eq!(history.boundary_checks(&id).unwrap().get(&3), Some(&1));
        let item = library.save_live_to_library(&history, &id).unwrap();
        let saved =
            serde_json::to_string(&library.open_library_live(item.number).unwrap()).unwrap();
        assert!(
            saved.contains("접속하는")
                && saved.contains("접수하는")
                && !saved.contains("boundary_checks")
        );
        history.delete(&id).unwrap();
        assert!(history.boundary_checks(&id).unwrap().is_empty());
    }

    #[tokio::test]
    async fn cohere_korean_spelling_is_local_to_the_history_and_removed_with_it() {
        let directory = tempfile::tempdir().unwrap();
        let history = LiveHistory::new(directory.path().join("history.sqlite3"));
        let library =
            crate::transcript_store::TranscriptStore::new(directory.path().join("archive.sqlite3"));
        let recording = Recording::begin(
            &history,
            CaptureSource::Microphone,
            LiveDirection::KoreanOnly,
            Some(LiveEngine::CohereTranscribe2),
            None,
        )
        .await
        .unwrap();
        let id = recording.id().to_owned();
        let event = SubtitleEvent::Original {
            input: AudioInput::Microphone,
            sequence: 1,
            text: "액세스 토큰을 확인합니다.".into(),
            end_ms: 3000,
            after_speech_ms: 0,
        };
        recording
            .caption_with_review(event, Some("억세 토큰을 확인합니다.".into()), None)
            .await
            .unwrap();
        recording.finish(false).await.unwrap();
        drop(recording);
        assert_eq!(
            history.spellings(&id).unwrap().get(&1).unwrap(),
            "억세 토큰을 확인합니다."
        );
        let item = library.save_live_to_library(&history, &id).unwrap();
        let saved =
            serde_json::to_string(&library.open_library_live(item.number).unwrap()).unwrap();
        assert!(saved.contains("액세스 토큰"));
        assert!(!saved.contains("억세 토큰"));
        history.delete(&id).unwrap();
        assert!(history.spellings(&id).unwrap().is_empty());
    }

    #[tokio::test]
    async fn final_write_interruption_preserves_completed_session_and_late_translation() {
        let dir = tempfile::tempdir().unwrap();
        let history = LiveHistory::new(dir.path().join("live.sqlite3"));
        let store = crate::transcript_store::TranscriptStore::new(dir.path().join("store.sqlite3"));
        let recording = Recording::begin(
            &history,
            CaptureSource::System,
            LiveDirection::KoreanToEnglish,
            None,
            None,
        )
        .await
        .unwrap();
        recording
            .caption(SubtitleEvent::Original {
                input: AudioInput::System,
                sequence: 1,
                text: "안녕하세요".into(),
                end_ms: 1000,
                after_speech_ms: 70,
            })
            .await
            .unwrap();
        let id = recording.id().to_owned();
        let previous = store.save_live_captions(&history, &id).unwrap();
        recording
            .caption(SubtitleEvent::Translation {
                sequence: 1,
                text: "Hello".into(),
                after_speech_ms: 180,
            })
            .await
            .unwrap();
        recording.finish_session(false, true).await.unwrap();
        drop(recording);
        assert_eq!(history.unfinished().unwrap().len(), 1);
        let saved = history.recover_to_library(&store, &id).unwrap();
        assert_eq!(saved.item.number, previous.item.number);
        assert!(history.unfinished().unwrap().is_empty());
        let result = store.open_library_live(saved.item.number).unwrap();
        assert!(!result.summary.incomplete);
        assert_eq!(result.captions[0].translation.as_deref(), Some("Hello"));
    }

    #[tokio::test]
    async fn automatic_updates_cannot_resurrect_an_explicit_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let history = LiveHistory::new(dir.path().join("live.sqlite3"));
        let store = crate::transcript_store::TranscriptStore::new(dir.path().join("store.sqlite3"));
        let recording = Recording::begin(
            &history,
            CaptureSource::System,
            LiveDirection::KoreanOnly,
            None,
            None,
        )
        .await
        .unwrap();
        recording
            .caption(SubtitleEvent::Original {
                input: AudioInput::System,
                sequence: 1,
                text: "삭제 시험".into(),
                end_ms: 1000,
                after_speech_ms: 70,
            })
            .await
            .unwrap();
        let saved = store
            .autosave_live_captions(&history, recording.id())
            .unwrap()
            .unwrap();
        store.remove_library_live(saved.item.number).unwrap();
        recording.finish(false).await.unwrap();
        assert!(store
            .autosave_live_captions(&history, recording.id())
            .unwrap()
            .is_none());
        let explicit = store.save_live_captions(&history, recording.id()).unwrap();
        assert_ne!(saved.item.number, explicit.item.number);
    }

    #[tokio::test]
    async fn pages_keep_the_first_caption_and_late_translations_in_a_long_session() {
        let dir = tempfile::tempdir().unwrap();
        let history = LiveHistory::new(dir.path().join("live.sqlite3"));
        let recording = Recording::begin(
            &history,
            CaptureSource::Both,
            LiveDirection::KoreanToEnglish,
            None,
            None,
        )
        .await
        .unwrap();
        for sequence in (1..=305).rev() {
            recording
                .caption(SubtitleEvent::Original {
                    input: AudioInput::Microphone,
                    sequence: sequence * 2,
                    end_ms: sequence * 100,
                    text: format!("line {sequence}"),
                    after_speech_ms: 0,
                })
                .await
                .unwrap();
        }
        recording
            .caption(SubtitleEvent::Translation {
                sequence: 2,
                text: "first translation".into(),
                after_speech_ms: 1,
            })
            .await
            .unwrap();
        let marked: Vec<_> = (1..=305).map(|i| i * 2).collect();
        let (page, total) = history.marked_page(recording.id(), &marked, "", 1).unwrap();
        assert_eq!((page.len(), total, page[0].sequence), (25, 305, 52));
        let (found, total) = history
            .marked_page(recording.id(), &marked, "FIRST Trans", 0)
            .unwrap();
        assert_eq!((total, found[0].sequence), (1, 2));
        let first = history.caption_page(recording.id(), 0).unwrap();
        assert_eq!(history.caption_rank(recording.id(), 11, 300).unwrap(), 0);
        assert_eq!(history.caption_rank(recording.id(), 11, 305).unwrap(), 5);
        assert_eq!(first.len(), 100);
        assert_eq!(first[0].translation.as_deref(), Some("first translation"));
        assert_eq!(first[99].sequence, 200);
        assert_eq!(
            history.caption_page(recording.id(), 100).unwrap()[0].sequence,
            202
        );
        assert_eq!(history.caption_page(recording.id(), 300).unwrap().len(), 5);
        assert!(history
            .caption_page(recording.id(), 305)
            .unwrap()
            .is_empty());
        assert_eq!(history.open(recording.id()).unwrap().captions.len(), 305);
    }

    #[tokio::test]
    async fn saved_glossary_evidence_uses_runtime_term_boundaries_and_the_requested_revision() {
        use crate::transcript_store::TranscriptStore;
        use serde_json::{json, Value};

        let dir = tempfile::tempdir().unwrap();
        let history = LiveHistory::new(dir.path().join("captions.sqlite3"));
        let library = TranscriptStore::new(dir.path().join("library.sqlite3"));
        let recording = Recording::begin(
            &history,
            CaptureSource::System,
            LiveDirection::KoreanToEnglish,
            None,
            None,
        )
        .await
        .unwrap();
        recording
            .caption(SubtitleEvent::Original {
                input: AudioInput::System,
                sequence: 7,
                text: "ITP 일정과 이 program에서 프리필과 DGX 스팟을 확인합니다.".into(),
                end_ms: 3200,
                after_speech_ms: 0,
            })
            .await
            .unwrap();
        recording.finish(false).await.unwrap();
        let item = library
            .save_live_to_library(&history, recording.id())
            .unwrap();
        let candidates =
            |value: Value| serde_json::from_value::<Vec<GlossaryCandidateEvidence>>(value).unwrap();
        let valid = candidates(json!([
            {"sequence":7,"korean":"프리필","english":"prefill","aliases":[]},
            {"sequence":7,"korean":"디지엑스 스파크","english":"DGX Spark","aliases":["DGX 스팟"]}
        ]));
        assert!(library
            .validate_live_glossary_evidence(item.number, item.revision, &valid)
            .is_ok());
        assert!(library
            .validate_live_glossary_evidence(item.number, item.revision + 1, &valid)
            .is_err());
        let acronym = candidates(json!([
            {"sequence":7,"korean":"IdP","english":"ITP","aliases":[]}
        ]));
        assert!(library
            .validate_live_glossary_evidence(item.number, item.revision, &acronym)
            .is_err());
        let substring = candidates(json!([
            {"sequence":7,"korean":"메모리","english":"memory","aliases":["RAM"]}
        ]));
        assert!(library
            .validate_live_glossary_evidence(item.number, item.revision, &substring)
            .is_err());
        let invalid = candidates(json!([
            {"sequence":7,"korean":"!!!","english":"prefill","aliases":[]}
        ]));
        assert!(library
            .validate_live_glossary_evidence(item.number, item.revision, &invalid)
            .is_err());
    }

    #[tokio::test]
    async fn saved_progress_tracks_late_translation_and_reopens_legacy_captions() {
        use crate::transcript_store::TranscriptStore;
        let dir = tempfile::tempdir().unwrap();
        let history = LiveHistory::new(dir.path().join("captions.sqlite3"));
        let path = dir.path().join("library.sqlite3");
        let library = TranscriptStore::new(path.clone());
        let recording = Recording::begin(
            &history,
            CaptureSource::Both,
            LiveDirection::KoreanToEnglish,
            None,
            None,
        )
        .await
        .unwrap();
        let id = recording.id();
        assert!(library.live_save_receipt(&history, id).unwrap().is_none());
        recording
            .caption(SubtitleEvent::Original {
                sequence: 7,
                input: AudioInput::Microphone,
                end_ms: 1900,
                text: "배포합니다.".into(),
                after_speech_ms: 0,
            })
            .await
            .unwrap();
        let first =
            serde_json::to_value(library.save_live_captions(&history, id).unwrap()).unwrap();
        assert_eq!(first["caption_count"], 1);
        assert_eq!(first["caption_version"], 1);
        assert_eq!(first["finished"], false);
        let read = || {
            serde_json::to_value(library.live_save_receipt(&history, id).unwrap().unwrap()).unwrap()
        };
        assert_eq!(read(), first);
        Connection::open(&path).unwrap().execute(
            "UPDATE library_items SET live_snapshot=json_remove(live_snapshot,'$.caption_version') WHERE live_id=?1", [id],
        ).unwrap();
        assert_eq!(read()["caption_version"], 1);
        recording
            .caption(SubtitleEvent::Translation {
                sequence: 7,
                text: "Deploy.".into(),
                after_speech_ms: 30,
            })
            .await
            .unwrap();
        assert!(read()["caption_version"].is_null());
        assert!(recording
            .caption(SubtitleEvent::Translation {
                sequence: 7,
                text: "Deploy.".into(),
                after_speech_ms: 60,
            })
            .await
            .unwrap()
            .is_none());
        assert_eq!(history.open(id).unwrap().caption_version, Some(2));
        recording.finish(false).await.unwrap();
        let latest =
            serde_json::to_value(library.save_live_captions(&history, id).unwrap()).unwrap();
        assert_eq!(latest["number"], first["number"]);
        assert_eq!(latest["caption_count"], 1);
        assert_eq!(latest["caption_version"], 2);
        assert_eq!(latest["finished"], true);
        assert_eq!(read(), latest);
    }

    #[tokio::test]
    async fn library_refresh_keeps_the_live_number_and_edited_title() {
        use crate::transcript_store::TranscriptStore;
        use crate::transcription::{Segment, TranscriptDraft};

        let dir = tempfile::tempdir().unwrap();
        let history = LiveHistory::new(dir.path().join("captions.sqlite3"));
        let library_path = dir.path().join("transcripts.sqlite3");
        let store = TranscriptStore::new(library_path.clone());
        let file = TranscriptDraft {
            id: uuid::Uuid::new_v4().to_string(),
            source_name: "회의.wav".into(),
            audio_sha256: "a".repeat(64),
            model: "whisper".into(),
            engine_version: "test".into(),
            provenance: None,
            diarization: None,
            language: "ko".into(),
            duration_ms: 1000,
            elapsed_ms: 1,
            segments: vec![Segment {
                id: "file-segment".into(),
                start_ms: 0,
                end_ms: 1000,
                text: "회의 전사를 저장합니다.".into(),
            }],
        };
        store.save(&file, &Default::default(), None).unwrap();
        let file_number = store.list_library("회의", None).unwrap()[0].number;
        let recording = Recording::begin(
            &history,
            CaptureSource::Both,
            LiveDirection::KoreanToEnglish,
            None,
            None,
        )
        .await
        .unwrap();
        assert!(store
            .save_live_to_library(&history, recording.id())
            .is_err());
        let add_caption = |sequence, text: &str| SubtitleEvent::Original {
            input: AudioInput::System,
            sequence,
            text: text.into(),
            end_ms: sequence * 1000,
            after_speech_ms: 0,
        };
        recording
            .caption(add_caption(1, "안녕하세요."))
            .await
            .unwrap();
        let greeting = store
            .save_live_to_library(&history, recording.id())
            .unwrap();
        assert!(greeting.number > file_number);
        recording
            .caption(add_caption(
                3,
                "패킷 손실이 발생하면 TCP가 데이터를 다시 전송합니다.",
            ))
            .await
            .unwrap();
        let first = store
            .save_live_to_library(&history, recording.id())
            .unwrap();
        assert_eq!(first.number, greeting.number);
        assert!(first.title.contains("패킷 손실"));
        store
            .rename_library_item(first.number, "TCP 재전송 원리")
            .unwrap();
        // Simulate opening a library from before live snapshot revisions.
        Connection::open(&library_path)
            .unwrap()
            .execute_batch("DROP TRIGGER version_live_library_item; ALTER TABLE library_items DROP COLUMN live_revision;")
            .unwrap();
        recording
            .caption(SubtitleEvent::Translation {
                sequence: 3,
                text: "TCP retransmits lost data.".into(),
                after_speech_ms: 0,
            })
            .await
            .unwrap();
        recording
            .caption(add_caption(4, "재전송은 타임아웃으로 시작될 수 있습니다."))
            .await
            .unwrap();

        let reopened = TranscriptStore::new(library_path);
        let refreshed = reopened
            .save_live_to_library(&history, recording.id())
            .unwrap();
        assert_eq!(
            (refreshed.number, refreshed.title.as_str()),
            (first.number, "TCP 재전송 원리")
        );
        recording.finish(false).await.unwrap();
        history.delete(recording.id()).unwrap();
        let saved = reopened.open_library_live(first.number).unwrap();
        assert_eq!(saved.captions.len(), 3);
        assert_eq!(
            saved.captions[1].translation.as_deref(),
            Some("TCP retransmits lost data.")
        );
        assert_eq!(
            reopened.list_library("재전송", None).unwrap()[0].number,
            first.number
        );
        assert_eq!(
            reopened.list_library("회의", None).unwrap()[0].number,
            file_number
        );
        assert!(reopened.list_live_library("회의", None).unwrap().is_empty());
        assert!(reopened.open_library_live(file_number).is_err());
        assert!(reopened
            .rename_live_library_item(file_number, "다른 이름")
            .is_err());
        assert_eq!(
            reopened.list_live_library("", None).unwrap()[0].number,
            first.number
        );
        assert_eq!(
            reopened.open(&file.id).unwrap().draft.source_name,
            "회의.wav"
        );

        reopened.remove_library_live(first.number).unwrap();
        let second = Recording::begin(
            &history,
            CaptureSource::System,
            LiveDirection::KoreanOnly,
            None,
            None,
        )
        .await
        .unwrap();
        second
            .caption(add_caption(1, "새로운 기록을 저장합니다."))
            .await
            .unwrap();
        let next = reopened
            .save_live_to_library(&history, second.id())
            .unwrap();
        assert!(next.number > first.number);
        assert!(reopened.open_library_live(first.number).is_err());
    }

    #[tokio::test]
    async fn every_finalized_caption_survives_reopen_in_all_four_directions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("live.sqlite3");
        let store = LiveHistory::new(path.clone());
        for direction in [
            LiveDirection::KoreanToEnglish,
            LiveDirection::EnglishToKorean,
            LiveDirection::KoreanOnly,
            LiveDirection::EnglishOnly,
        ] {
            let session = Recording::begin(&store, CaptureSource::Both, direction, None, None)
                .await
                .unwrap();
            for sequence in 1..=12 {
                session
                    .caption(SubtitleEvent::Original {
                        input: AudioInput::System,
                        sequence,
                        text: format!("line {sequence}"),
                        end_ms: sequence * 1000,
                        after_speech_ms: 0,
                    })
                    .await
                    .unwrap();
            }
            if direction.translation().is_some() {
                session
                    .caption(SubtitleEvent::Translation {
                        sequence: 1,
                        text: "번역".into(),
                        after_speech_ms: 0,
                    })
                    .await
                    .unwrap();
            }

            // The record is readable even if the app exits before finishing.
            let reopened = LiveHistory::new(path.clone());
            let before_finish = reopened.open(&session.id).unwrap();
            assert_eq!(before_finish.captions.len(), 12);
            assert!(before_finish.summary.finished_at.is_none());
            session.finish(false).await.unwrap();
            let saved = reopened.open(&session.id).unwrap();
            assert_eq!(saved.captions.first().unwrap().original, "line 1");
            assert_eq!(saved.captions.last().unwrap().original, "line 12");
            assert_eq!(
                saved.captions[0].translation.as_deref(),
                direction.translation().map(|_| "번역")
            );
            assert_eq!(saved.captions[0].input, AudioInput::System);
            assert_eq!(saved.captions[0].end_ms, 1000);
            assert!(saved.summary.finished_at.is_some());
        }
        assert_eq!(store.list(None).unwrap().len(), 4);
    }
}
