//! Private, sparse changes to completed captions. The shared snapshot is immutable.
use super::caption_jobs::CaptionJob;
use crate::{live::glossary::LiveGlossary, transcript_translation::refine_saved, AppCore};
use std::{collections::HashMap, sync::LazyLock};
use tokio::sync::watch;

use super::{notes, TranscriptStore};
use crate::{history::HistoryError, live::SavedSession};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct EditTarget {
    pub number: i64,
    pub revision: i64,
    pub base: i64,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CaptionChange {
    Edit { text: String },
    Restore { version: i64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaptionEdit {
    pub sequence: u64,
    pub version: i64,
    pub created_at: i64,
    // Null text and null translation together restore the unmodified row.
    pub text: Option<String>,
    pub translation: Option<String>,
    pub warning: Option<String>,
    pub origin: String,
}

#[derive(Serialize)]
pub struct CaptionEdits {
    pub version: i64,
    pub rows: Vec<CaptionEdit>,
}

type Result<T> = std::result::Result<T, HistoryError>;

pub(super) fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS caption_edits(
 number INTEGER NOT NULL REFERENCES library_items(number) ON DELETE CASCADE,
 version INTEGER NOT NULL,sequence INTEGER NOT NULL,data TEXT NOT NULL,
 PRIMARY KEY(number,version,sequence));
 CREATE INDEX IF NOT EXISTS caption_edits_by_line ON caption_edits(number,sequence,version DESC);",
    )?;
    Ok(())
}

pub(super) fn validate(
    rows: &[CaptionEdit],
    session: &SavedSession,
    ids: &HashSet<u64>,
) -> Result<()> {
    if !rows.is_empty() && session.summary.finished_at.is_none() {
        return Err(HistoryError::Invalid);
    }
    let mut previous = 0;
    let mut seen = HashSet::new();
    for row in rows {
        if row.version < 1
            || row.version < previous
            || row.version > previous + 1
            || row.version >= 9_007_199_254_740_991
            || !ids.contains(&row.sequence)
            || !seen.insert((row.version, row.sequence))
            || row
                .text
                .as_ref()
                .is_some_and(|s| s.trim().is_empty() || s.len() > 32000)
            || row
                .translation
                .as_ref()
                .is_some_and(|s| s.trim().is_empty() || s.len() > 64000)
            || row.warning.as_ref().is_some_and(|s| s.len() > 2000)
            || row.origin.len() > 1024
        {
            return Err(HistoryError::Invalid);
        }
        previous = row.version;
    }
    Ok(())
}

fn decode(raw: String) -> Result<CaptionEdit> {
    serde_json::from_str(&raw).map_err(|_| HistoryError::Invalid)
}
pub(super) fn insert(db: &Connection, n: i64, row: &CaptionEdit) -> Result<()> {
    let data = serde_json::to_string(row).map_err(|_| HistoryError::Invalid)?;
    db.execute(
        "INSERT INTO caption_edits(number,version,sequence,data) VALUES(?1,?2,?3,?4)",
        params![n, row.version, row.sequence, data],
    )?;
    Ok(())
}
pub(super) fn backup(db: &Connection, n: i64) -> Result<Vec<CaptionEdit>> {
    let mut query =
        db.prepare("SELECT data FROM caption_edits WHERE number=?1 ORDER BY version,sequence")?;
    let mut rows = Vec::new();
    for raw in query.query_map([n], |r| r.get(0))? {
        rows.push(decode(raw?)?)
    }
    Ok(rows)
}
pub(super) fn latest_edits(db: &Connection, number: i64) -> Result<Vec<CaptionEdit>> {
    edits_through(db, number, i64::MAX)
}

fn edits_through(db: &Connection, number: i64, through: i64) -> Result<Vec<CaptionEdit>> {
    // Filter by the document's cutoff before taking each utterance's last edit.
    // A restore row supersedes an earlier correction even though its text is null.
    let mut stmt = db.prepare(
        "SELECT e.data FROM caption_edits e JOIN
         (SELECT sequence,MAX(version) AS v FROM caption_edits WHERE number=?1 AND version<=?2 GROUP BY sequence) t
         ON e.number=?1 AND e.version=t.v AND e.sequence=t.sequence ORDER BY e.sequence",
    )?;
    let mut rows = Vec::new();
    for raw in stmt.query_map([number, through], |row| row.get(0))? {
        let row = decode(raw?)?;
        if row.text.is_some() || row.translation.is_some() {
            rows.push(row);
        }
    }
    Ok(rows)
}

pub(super) fn head(db: &Connection, n: i64) -> Result<i64> {
    Ok(db.query_row(
        "SELECT COALESCE(MAX(version),0) FROM caption_edits WHERE number=?1",
        [n],
        |r| r.get(0),
    )?)
}

pub(super) fn check_target(db: &Connection, target: EditTarget) -> Result<()> {
    super::notes::check_revision(db, target.number, target.revision)?;
    if head(db, target.number)? != target.base {
        return Err(HistoryError::Conflict);
    }
    Ok(())
}

fn next_version(db: &Connection, target: EditTarget) -> Result<i64> {
    check_target(db, target)?;
    target
        .base
        .checked_add(1)
        .filter(|v| *v < 9_007_199_254_740_991)
        .ok_or(HistoryError::Invalid)
}

impl TranscriptStore {
    pub fn caption_edit_version(&self, n: i64, r: i64) -> Result<i64> {
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        notes::check_revision(&tx, n, r)?;
        head(&tx, n)
    }
    pub fn caption_edits(&self, n: i64, r: i64) -> Result<CaptionEdits> {
        self.read_edits(n, r, None)
    }

    /// Read-only evidence for a saved document. Saving an import still checks the latest version.
    pub fn caption_edits_at(&self, n: i64, r: i64, version: i64) -> Result<CaptionEdits> {
        self.read_edits(n, r, Some(version))
    }

    fn read_edits(&self, n: i64, r: i64, through: Option<i64>) -> Result<CaptionEdits> {
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        notes::check_revision(&tx, n, r)?;
        let current = head(&tx, n)?;
        let version = through.unwrap_or(current);
        if !(0..=current).contains(&version) {
            return Err(HistoryError::Conflict);
        }
        let rows = if version == 0 {
            vec![]
        } else {
            edits_through(&tx, n, version)?
        };
        Ok(CaptionEdits { version, rows })
    }

    pub fn caption_history(
        &self,
        n: i64,
        r: i64,
        sequence: u64,
        before: Option<i64>,
    ) -> Result<Vec<CaptionEdit>> {
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        notes::check_revision(&tx, n, r)?;
        let mut stmt=tx.prepare("SELECT data FROM caption_edits WHERE number=?1 AND sequence=?2 AND version<?3 ORDER BY version DESC LIMIT 20")?;
        let mut rows = vec![];
        for raw in stmt.query_map(params![n, sequence, before.unwrap_or(i64::MAX)], |r| {
            r.get(0)
        })? {
            rows.push(decode(raw?)?);
        }
        Ok(rows)
    }

    pub fn change_caption(
        &self,
        target: EditTarget,
        sequence: u64,
        change: CaptionChange,
    ) -> Result<CaptionEdit> {
        let n = target.number;
        let snapshot = self.live_library_snapshot(n, Some(target.revision))?;
        if snapshot.session.summary.finished_at.is_none() {
            return Err(HistoryError::Invalid);
        }
        let original = &snapshot
            .session
            .captions
            .iter()
            .find(|c| c.sequence == sequence)
            .ok_or(HistoryError::Invalid)?
            .original;
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version = next_version(&tx, target)?;
        let mut row = CaptionEdit {
            sequence,
            version,
            created_at: notes::timestamp(),
            text: None,
            translation: None,
            warning: None,
            origin: "원본 복원".into(),
        };
        match change {
            CaptionChange::Edit { text } => {
                let text = text.trim();
                if text.is_empty() || text.len() > 32000 || text == original {
                    return Err(HistoryError::Invalid);
                }
                row.text = Some(text.into());
                row.origin = "직접 교정".into();
            }
            CaptionChange::Restore { version: 0 } => {}
            CaptionChange::Restore { version: prior } => {
                let raw=tx.query_row("SELECT data FROM caption_edits WHERE number=?1 AND sequence=?2 AND version=?3",params![n,sequence,prior],|r|r.get::<_,String>(0)).optional()?.ok_or(HistoryError::Conflict)?;
                let old = decode(raw)?;
                row.text = old.text;
                row.translation = old.translation;
                row.warning = old.warning;
                row.origin = format!("교정본 {prior} 복원");
            }
        }
        insert(&tx, n, &row)?;
        tx.commit()?;
        Ok(row)
    }
}

#[derive(Serialize)]
pub struct CaptionIssue {
    pub sequence: u64,
    pub reason: String,
}

static COMPANY: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?i)주식회사|유한회사|㈜|\(주\)|\b[A-Za-z0-9][\w.-]*\s+(?:inc|corp|ltd|llc|corporation|limited)\b").unwrap()
});

static PERSON: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
    r"(?i)(?:^|\s)[가-힣]{2,4}\s*(?:의원|위원장|대표님|교수|교육감|팀장|매니저|이사님|시장님|도지사|박사)님?|\b(?:mr|mrs|ms|dr|prof|senator|representative)\.?\s+[a-z]{2,}"
).unwrap()
});

impl TranscriptStore {
    pub(super) fn edited_session(
        &self,
        target: EditTarget,
    ) -> Result<(SavedSession, HashMap<u64, CaptionEdit>)> {
        let snapshot = self
            .live_library_snapshot(target.number, Some(target.revision))?
            .session;
        self.apply_edits(target, snapshot)
    }
    pub(super) fn apply_edits(
        &self,
        target: EditTarget,
        mut snapshot: SavedSession,
    ) -> Result<(SavedSession, HashMap<u64, CaptionEdit>)> {
        if snapshot.summary.finished_at.is_none() {
            return Err(HistoryError::Invalid);
        }
        let edits = self.caption_edits(target.number, target.revision)?;
        if edits.version != target.base {
            return Err(HistoryError::Conflict);
        }
        let changed: HashMap<_, _> = edits.rows.into_iter().map(|v| (v.sequence, v)).collect();
        for c in &mut snapshot.captions {
            if let Some(edit) = changed.get(&c.sequence) {
                if let Some(text) = &edit.text {
                    c.original.clone_from(text);
                }
                // A successful original may still carry an earlier transient error.
                // If the text is edited it now needs a fresh translation, not a failed retry.
                if c.translation
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty())
                {
                    c.translation_error = None;
                }
                c.translation.clone_from(&edit.translation);
            }
        }
        Ok((snapshot, changed))
    }

    pub fn check_captions(
        &self,
        target: EditTarget,
        glossary_text: &str,
        stop: &watch::Receiver<bool>,
    ) -> std::result::Result<Vec<CaptionIssue>, String> {
        let glossary = LiveGlossary::parse(glossary_text)?;
        let (session, _) = self.edited_session(target).map_err(|e| e.to_string())?;
        let from = session.direction().source_language();
        let to = if from == "ko" { "en" } else { "ko" };
        let bilingual = session.direction().translation().is_some();
        let mut issues = vec![];
        for row in session.captions {
            if *stop.borrow() {
                return Err("자막 검사를 중단했습니다.".into());
            }
            let mut reasons = vec![];
            // The saved warning belongs to its original glossary and edition.
            // Re-evaluate against today's selection without changing that history.
            if let Some(t) = row.translation {
                let (expected, warning) = glossary.verify_refinement(&row.original, &t, from, to);
                if let Some(w) = warning {
                    if !reasons.contains(&w) {
                        reasons.push(w)
                    }
                }
                if expected != t {
                    reasons.push("번역 용어 확인".into())
                }
            } else {
                if bilingual {
                    reasons.push("재번역 필요".into());
                }
                if row.original.chars().any(|ch| ch.is_ascii_digit()) {
                    reasons.push("숫자 대조".into());
                }
                if crate::meeting_facts::has_place(&row.original, from) {
                    reasons.push("지명 대조".into());
                }
            }
            if glossary.apply(&row.original, from, None).0 != row.original {
                reasons.push("원문 용어 확인".into())
            }
            if PERSON.is_match(&row.original) {
                reasons.push("인명·직함 대조".into())
            }
            if COMPANY.is_match(&row.original) {
                reasons.push("회사명 대조".into())
            }
            if crate::meeting_facts::inconsistent_tally(&row.original) {
                reasons.push("표결 합계 확인".into())
            }
            if !reasons.is_empty() {
                issues.push(CaptionIssue {
                    sequence: row.sequence,
                    reason: reasons.join(" · "),
                });
            }
        }
        Ok(issues)
    }

    pub async fn retry_caption_gaps(
        &self,
        core: &AppCore,
        target: EditTarget,
        gap: crate::live::TranslationGap,
        glossary_text: &str,
        job: CaptionJob<'_>,
        progress: impl Fn(usize, usize),
    ) -> std::result::Result<Vec<CaptionEdit>, String> {
        if *job.cancel.borrow() {
            return Err("재번역을 중단했습니다.".into());
        }
        // Recheck the exact saved revision and correction version before starting a worker.
        let store = self.clone();
        let stop = job.cancel.clone();
        let sequences: Vec<u64> =
            tokio::task::spawn_blocking(move || store.caption_quality(target, &stop))
                .await
                .map_err(|_| "자막 검사가 중단됐습니다.")??
                .into_iter()
                .filter(|flag| flag.gap == Some(gap))
                .map(|flag| flag.sequence)
                .collect();
        if sequences.is_empty() {
            return Err("선택한 종류의 재번역 대상이 없습니다.".into());
        }
        self.translate_selected(core, target, sequences, glossary_text, job, progress)
            .await
    }

    pub async fn translate_selected(
        &self,
        core: &AppCore,
        target: EditTarget,
        sequences: Vec<u64>,
        glossary_text: &str,
        job: CaptionJob<'_>,
        progress: impl Fn(usize, usize),
    ) -> std::result::Result<Vec<CaptionEdit>, String> {
        let requested: HashSet<_> = sequences.iter().copied().collect();
        if requested.is_empty() || requested.len() != sequences.len() {
            return Err("재번역할 발언을 선택하세요.".into());
        }
        let glossary = LiveGlossary::parse(glossary_text)?;
        let reader = self.clone();
        let (session, previous) =
            tokio::task::spawn_blocking(move || reader.edited_session(target))
                .await
                .map_err(|_| "교정본을 열지 못했습니다.")?
                .map_err(|e| e.to_string())?;
        if session.direction().translation().is_none() {
            return Err(
                "단일 언어 자막은 재번역할 수 없습니다. 번역이 필요하면 정밀 번역을 사용하세요."
                    .into(),
            );
        }
        if session
            .captions
            .iter()
            .filter(|row| requested.contains(&row.sequence))
            .count()
            != requested.len()
        {
            return Err("선택한 발언이 없습니다.".into());
        }
        if *job.cancel.borrow() {
            return Err("재번역을 중단했습니다.".into());
        }
        let (model, lines) = {
            let (_permit, local) = core.caption_worker().await?;
            let result = refine_saved(
                &local,
                &session,
                &glossary,
                Some(&requested),
                job.cancel.clone(),
                progress,
            )
            .await;
            local.shutdown().await;
            result?
        };
        if lines.len() != requested.len() || lines.iter().any(|row| row.translation.is_none()) {
            return Err(
                "일부 발언을 번역하지 못해 기존 교정본을 유지했습니다. 줄을 나눠 다시 시도하세요."
                    .into(),
            );
        }
        let store = self.clone();
        let cancel = job.cancel.clone();
        tokio::task::spawn_blocking(move || {
            let mut db = store.conn().map_err(|e| e.to_string())?;
            let tx = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|_| "보관함이 사용 중입니다.")?;
            let version = next_version(&tx, target).map_err(|e| e.to_string())?;
            let now = notes::timestamp();
            let mut saved = vec![];
            for line in lines {
                if *cancel.borrow() {
                    return Err("재번역을 중단했습니다.".to_string());
                }
                let edited = previous
                    .get(&line.sequence)
                    .and_then(|row| row.text.clone());
                let warning = line.warning.or_else(|| {
                    line.corrected
                        .is_some()
                        .then(|| "용어집 교정을 반영한 번역입니다.".into())
                });
                let row = CaptionEdit {
                    sequence: line.sequence,
                    version,
                    created_at: now,
                    text: edited,
                    translation: line.translation,
                    warning,
                    origin: model.clone(),
                };
                insert(&tx, target.number, &row).map_err(|e| e.to_string())?;
                saved.push(row);
            }
            let stopped = cancel.borrow();
            if *stopped {
                return Err("재번역을 중단했습니다.".to_string());
            }
            tx.commit().map_err(|_| "재번역 저장 실패")?;
            Ok(saved)
        })
        .await
        .map_err(|_| "재번역 저장이 중단됐습니다.")?
    }
}

#[derive(Serialize)]
pub struct CaptionQuality {
    pub sequence: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<crate::live::TranslationGap>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeated_from: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cross_input: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub money: bool,
}

impl TranscriptStore {
    /// A scan reads the same corrected text as the export and never changes it.
    pub fn caption_quality(
        &self,
        target: EditTarget,
        stop: &watch::Receiver<bool>,
    ) -> std::result::Result<Vec<CaptionQuality>, String> {
        let check = || {
            if *stop.borrow() {
                Err("자막 점검을 중단했습니다.")
            } else {
                Ok(())
            }
        };
        check()?;
        let (mut session, _) = self.edited_session(target).map_err(|e| e.to_string())?;
        check()?;
        let direction = session.direction();
        session.captions.sort_unstable_by_key(|r| r.sequence);
        let mut repeats = crate::live::RepeatWindow::default();
        let mut flags = Vec::new();
        for row in session.captions {
            check()?;
            let repeated = repeats.observe(&row);
            let repeated_from = repeated.as_ref().map(|hit| hit.sequence);
            let gap = row.translation_gap(direction);
            let money = crate::live::mentions_money(&row.original)
                || row
                    .translation
                    .as_deref()
                    .is_some_and(crate::live::mentions_money);
            if gap.is_some() || repeated_from.is_some() || money {
                flags.push(CaptionQuality {
                    sequence: row.sequence,
                    gap,
                    repeated_from,
                    cross_input: repeated.is_some_and(|hit| hit.cross_input),
                    money,
                });
            }
        }
        Ok(flags)
    }
}
