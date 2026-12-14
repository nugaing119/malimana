//! Examine only completed recordings. Return counts, never a second full transcript.
use super::{read_caption, read_summary, LiveDirection, LiveHistory, SavedCaption};
use crate::history::HistoryError;
use rusqlite::OptionalExtension;
use serde::Serialize;

#[derive(Serialize)]
pub struct FinishedSummary {
    duration_ms: i64,
    captions: usize,
    bilingual: bool,
    failed: usize,
    missing: usize,
    failed_times: Vec<u64>,
    missing_times: Vec<u64>,
    repeated: usize,
    cross_input: usize,
    incomplete: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationGap {
    Failed,
    Missing,
}

impl SavedCaption {
    pub(crate) fn translation_gap(&self, direction: LiveDirection) -> Option<TranslationGap> {
        // A later successful translation wins even if an older error is still recorded.
        if direction.translation().is_none()
            || self
                .translation
                .as_ref()
                .is_some_and(|s| !s.trim().is_empty())
        {
            return None;
        }
        Some(if self.translation_error.is_some() {
            TranslationGap::Failed
        } else {
            TranslationGap::Missing
        })
    }
}

impl LiveHistory {
    pub fn finished_summary(&self, id: &str) -> Result<FinishedSummary, HistoryError> {
        if !self.path.try_exists()? {
            return Err(HistoryError::Conflict);
        }
        let mut db = self.connect()?;
        let read = db.transaction()?;
        let session = read.query_row(
            "SELECT id,created_at,finished_at,incomplete,options FROM live_sessions WHERE id=?1",
            [id], read_summary,
        ).optional()?.ok_or(HistoryError::Conflict)?;
        let finished = session.finished_at.ok_or(HistoryError::Conflict)?;
        let direction = session.options.direction;
        let mut result = FinishedSummary {
            duration_ms: finished.saturating_sub(session.created_at).max(0),
            captions: 0,
            bilingual: direction.translation().is_some(),
            failed: 0,
            missing: 0,
            failed_times: Vec::new(),
            missing_times: Vec::new(),
            repeated: 0,
            cross_input: 0,
            incomplete: session.incomplete,
        };
        let mut repeats = RepeatWindow::default();
        let mut lines = read.prepare(
            "SELECT sequence,input,end_ms,original,translation,translation_error FROM live_captions
             WHERE session_id=?1 ORDER BY sequence",
        )?;
        for row in lines.query_map([id], read_caption)? {
            let row = row?;
            result.captions += 1;
            if let Some(hit) = repeats.observe(&row) {
                result.repeated += 1;
                result.cross_input += usize::from(hit.cross_input);
            }
            let (count, times) = match row.translation_gap(direction) {
                Some(TranslationGap::Failed) => (&mut result.failed, &mut result.failed_times),
                Some(TranslationGap::Missing) => (&mut result.missing, &mut result.missing_times),
                None => continue,
            };
            *count += 1;
            if times.len() < 3 {
                times.push(row.end_ms);
            }
        }
        Ok(result)
    }
}

pub(crate) struct Repeat {
    pub sequence: u64,
    pub cross_input: bool,
}

struct Recent {
    sequence: u64,
    end_ms: u64,
    input: super::AudioInput,
    key: String,
    paired: bool,
}

#[derive(Default)]
pub(crate) struct RepeatWindow {
    recent: std::collections::VecDeque<Recent>,
}

impl RepeatWindow {
    pub(crate) fn observe(&mut self, row: &SavedCaption) -> Option<Repeat> {
        let key = super::super::continuity::comparison_key(&row.original);
        let size = key.chars().count();
        let mut hit = None;
        if key
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .take(5)
            .count()
            == 5
        {
            if let Some(previous) = self
                .recent
                .iter()
                .rev()
                .find(|last| last.key == key && last.end_ms.abs_diff(row.end_ms) <= 10_000)
            {
                // A third repeat is not automatically a second echo of the same sound.
                hit = Some(Repeat {
                    sequence: previous.sequence,
                    cross_input: !previous.paired
                        && row.input != previous.input
                        && previous.end_ms.abs_diff(row.end_ms) <= 1500,
                });
            } else if size >= 10
                && size % 2 == 0
                && key.chars().take(size / 2).eq(key.chars().skip(size / 2))
            {
                hit = Some(Repeat {
                    sequence: row.sequence,
                    cross_input: false,
                });
            }
        }
        if self.recent.len() == 4 {
            self.recent.pop_front();
        }
        self.recent.push_back(Recent {
            sequence: row.sequence,
            end_ms: row.end_ms,
            input: row.input,
            key,
            paired: hit.as_ref().is_some_and(|candidate| candidate.cross_input),
        });
        hit
    }
}
