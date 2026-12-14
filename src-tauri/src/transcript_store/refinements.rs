//! Optional post-session translations. A snapshot digest binds every edition
//! to the saved captions, independently of title-only edits.
use super::{caption_jobs::CaptionJob, TranscriptStore};
use crate::{
    history::HistoryError, live::glossary::LiveGlossary, transcript_translation::refine_saved,
    AppCore,
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Serialize, Deserialize, Debug)]
pub struct RefinedLine {
    pub sequence: u64,
    pub corrected: Option<String>,
    pub translation: Option<String>,
    pub warning: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct RefinementEdition {
    pub edition: i64,
    pub source_revision: i64,
    pub created_at: i64,
    pub model: String,
    pub review_count: usize,
    pub corrected_count: usize,
}

fn snapshot_text(db: &Connection, number: i64, revision: i64) -> Result<String, HistoryError> {
    let source: String = db
        .query_row(
            "SELECT live_snapshot FROM library_items
        WHERE number=?1 AND live_revision=?2 AND live_id IS NOT NULL",
            params![number, revision],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(HistoryError::Conflict)?;
    Ok(source)
}
fn snapshot_key(db: &Connection, number: i64, revision: i64) -> Result<Vec<u8>, HistoryError> {
    Ok(Sha256::digest(snapshot_text(db, number, revision)?.as_bytes()).to_vec())
}

impl TranscriptStore {
    pub fn refinement_editions(
        &self,
        number: i64,
        revision: i64,
    ) -> Result<Vec<RefinementEdition>, HistoryError> {
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        let key = snapshot_key(&tx, number, revision)?;
        let mut stmt = tx.prepare(
            "SELECT edition,source_revision,created_at,model,review_count,corrected_count
            FROM caption_refinements WHERE number=?1 AND original_hash=?2 ORDER BY edition DESC",
        )?;
        let entries = stmt
            .query_map(params![number, key], |r| {
                Ok(RefinementEdition {
                    edition: r.get(0)?,
                    source_revision: r.get(1)?,
                    created_at: r.get(2)?,
                    model: r.get(3)?,
                    review_count: r.get(4)?,
                    corrected_count: r.get(5)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(entries)
    }

    pub fn refined_lines(
        &self,
        number: i64,
        revision: i64,
        edition: i64,
    ) -> Result<Vec<RefinedLine>, HistoryError> {
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        let raw = snapshot_text(&tx, number, revision)?;
        let key = Sha256::digest(raw.as_bytes()).to_vec();
        let data: String = tx
            .query_row(
                "SELECT results FROM caption_refinements
            WHERE number=?1 AND edition=?2 AND original_hash=?3",
                params![number, edition, key],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(HistoryError::Conflict)?;
        drop(tx);
        // Recheck pre-0.1.8 editions without updating the saved translation or its provenance.
        let snapshot: crate::live::SavedSession =
            serde_json::from_str(&raw).map_err(|_| HistoryError::Invalid)?;
        let mut rows: Vec<RefinedLine> =
            serde_json::from_str(&data).map_err(|_| HistoryError::Invalid)?;
        if rows.len() != snapshot.captions.len() {
            return Err(HistoryError::Invalid);
        }
        let from = snapshot.direction().source_language();
        for (row, original) in rows.iter_mut().zip(snapshot.captions) {
            if row.sequence != original.sequence {
                return Err(HistoryError::Invalid);
            }
            if row.warning.is_none() {
                if let Some(text) = row.translation.as_deref() {
                    row.warning = crate::meeting_facts::refinement_warning(
                        row.corrected.as_deref().unwrap_or(&original.original),
                        text,
                        from,
                    )
                    .map(str::to_owned);
                }
            }
        }
        Ok(rows)
    }

    pub async fn refine_captions(
        &self,
        core: &AppCore,
        number: i64,
        revision: i64,
        glossary_text: &str,
        job: CaptionJob<'_>,
        progress: impl Fn(usize, usize),
    ) -> Result<RefinementEdition, String> {
        let reader = self.clone();
        let snapshot = tokio::task::spawn_blocking(move || {
            reader.live_library_snapshot(number, Some(revision))
        })
        .await
        .map_err(|_| "저장 자막을 읽지 못했습니다.")?
        .map_err(|e| e.to_string())?;
        if snapshot.session.summary.finished_at.is_none() || snapshot.session.captions.is_empty() {
            return Err("자막을 중지하고 마지막 발언까지 보관함에 저장해 주세요.".into());
        }
        let glossary = LiveGlossary::parse(glossary_text)?;
        let result = {
            let (_permit, local) = core.caption_worker().await?;
            let result = refine_saved(
                &local,
                &snapshot.session,
                &glossary,
                None,
                job.cancel.clone(),
                progress,
            )
            .await;
            local.shutdown().await;
            result
        };
        let (model, lines) = result?;
        let store = self.clone();
        let stop = job.cancel.clone();
        tokio::task::spawn_blocking(move || {
            let data = serde_json::to_string(&lines).map_err(|_| "정밀 번역 결과를 변환하지 못했습니다.")?;
            let mut db = store.conn().map_err(|e| e.to_string())?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|_| "보관함이 사용 중입니다.")?;
            let key = snapshot_key(&tx, number, revision).map_err(|e| e.to_string())?;
            let edition = tx.query_row(
                "SELECT COALESCE(MAX(edition),0)+1 FROM caption_refinements WHERE number=?1",
                [number], |r| r.get(0),
            ).map_err(|_| "버전 확인 실패")?;
            let meta = RefinementEdition {
                edition,
                model,
                created_at: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default().as_millis() as i64,
                source_revision: revision,
                review_count: lines.iter().filter(|r| r.warning.is_some()).count(),
                corrected_count: lines.iter().filter(|r| r.corrected.is_some()).count()
            };
            let cancelled = stop.borrow();
            if *cancelled {return Err("정밀 번역을 중단했습니다.".to_owned());}
            tx.execute(
                "INSERT INTO caption_refinements(number,edition,original_hash,source_revision,model,created_at,review_count,corrected_count,results)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![number, edition, key, revision, meta.model, meta.created_at,
                    meta.review_count, meta.corrected_count, data],
            ).map_err(|_| "정밀 번역을 저장하지 못했습니다.")?;
            tx.commit().map_err(|_| "정밀 번역을 저장하지 못했습니다.")?;
            Ok(meta)
        })
        .await
        .map_err(|_| "정밀 번역 저장이 중단됐습니다.")?
    }
}
