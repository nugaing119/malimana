use super::{HistoryError, Saved, TranscriptStore};
use crate::{
    transcript_translation::{matches_saved_quantities, TranslatedLines},
    Direction,
};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

impl TranscriptStore {
    pub fn translated_lines(
        &self,
        id: &str,
        revision: i64,
        direction: Direction,
    ) -> Result<TranslatedLines, HistoryError> {
        self.translation_source(id, revision, direction)
            .map(|(_, lines)| lines)
    }

    pub(crate) fn translation_source(
        &self,
        id: &str,
        revision: i64,
        direction: Direction,
    ) -> Result<(Saved, TranslatedLines), HistoryError> {
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        let source = Self::read(&tx, id)?
            .filter(|saved| saved.revision == revision)
            .ok_or(HistoryError::Conflict)?;
        let mut stmt = tx.prepare_cached(
            "SELECT text FROM transcript_translations
             WHERE transcript_id=?1 AND direction=?2 AND segment_id=?3 AND source_hash=?4",
        )?;
        let mut lines = BTreeMap::new();
        for (index, segment) in source.draft.segments.iter().enumerate() {
            let text = source.edits.get(&segment.id).unwrap_or(&segment.text);
            if text.trim().is_empty() {
                continue;
            }
            let stored = stmt
                .query_row::<String, _, _>(
                    params![id, direction.key(), segment.id, source_hash(text)],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(stored) =
                stored.filter(|stored| matches_saved_quantities(&source, index, stored, direction))
            {
                lines.insert(segment.id.clone(), stored);
            }
        }
        Ok((source, lines))
    }

    pub(crate) fn store_translated_lines(
        &self,
        id: &str,
        revision: i64,
        direction: Direction,
        lines: &[(String, String, String)],
    ) -> Result<(), HistoryError> {
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = tx
            .query_row("SELECT revision FROM transcripts WHERE id=?1", [id], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?;
        if current != Some(revision) {
            return Err(HistoryError::Conflict);
        }
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO transcript_translations(transcript_id,direction,segment_id,source_hash,text)
                 VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(transcript_id,direction,segment_id,source_hash) DO UPDATE SET text=excluded.text",
            )?;
            for (segment, source, translated) in lines {
                stmt.execute(params![
                    id,
                    direction.key(),
                    segment,
                    source_hash(source),
                    translated
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

fn source_hash(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcription::{Segment, TranscriptDraft};

    #[test]
    fn translations_follow_saved_text_and_are_removed_with_the_transcript() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("transcripts.sqlite3");
        let store = TranscriptStore::new(path.clone());
        let draft = TranscriptDraft {
            id: uuid::Uuid::new_v4().to_string(),
            source_name: "기술 미팅.wav".into(),
            audio_sha256: "a".repeat(64),
            engine_version: "test".into(),
            provenance: None,
            diarization: None,
            model: "test".into(),
            language: "ko".into(),
            duration_ms: 2000,
            elapsed_ms: 0,
            segments: vec![
                Segment {
                    id: "a".into(),
                    start_ms: 0,
                    end_ms: 1000,
                    text: "API가 404를 반환해요.".into(),
                },
                Segment {
                    id: "b".into(),
                    start_ms: 1000,
                    end_ms: 2000,
                    text: "다시 배포하지 마세요.".into(),
                },
            ],
        };
        let id = &draft.id;
        let direction = Direction::KoreanToEnglish;
        let first = store
            .save_with_speakers(&draft, &BTreeMap::new(), None, None)
            .unwrap();
        let lines = [
            (
                "a".into(),
                draft.segments[0].text.clone(),
                "The API returns a 404.".into(),
            ),
            (
                "b".into(),
                draft.segments[1].text.clone(),
                "Do not redeploy.".into(),
            ),
        ];
        store
            .store_translated_lines(id, first.revision, direction, &lines)
            .unwrap();
        let reopened = TranscriptStore::new(path);
        assert_eq!(
            reopened
                .translated_lines(id, first.revision, direction)
                .unwrap()
                .len(),
            2
        );
        assert!(reopened
            .translated_lines(id, first.revision, Direction::EnglishToKorean)
            .unwrap()
            .is_empty());

        let edits = BTreeMap::from([("a".into(), "API가 403을 반환해요.".into())]);
        let newer = reopened
            .save_with_speakers(&draft, &edits, None, Some(first.revision))
            .unwrap();
        assert_eq!(
            reopened
                .translated_lines(id, newer.revision, direction)
                .unwrap(),
            BTreeMap::from([("b".into(), "Do not redeploy.".into())])
        );
        assert!(matches!(
            reopened.store_translated_lines(id, first.revision, direction, &lines),
            Err(HistoryError::Conflict)
        ));
        let amount = "가격은 950만 원입니다.";
        let priced = reopened
            .save_with_speakers(
                &draft,
                &BTreeMap::from([("a".into(), amount.into())]),
                None,
                Some(newer.revision),
            )
            .unwrap();
        reopened
            .store_translated_lines(
                id,
                priced.revision,
                direction,
                &[("a".into(), amount.into(), "It costs 950,000 won.".into())],
            )
            .unwrap();
        let visible = reopened
            .translated_lines(id, priced.revision, direction)
            .unwrap();
        assert_eq!(
            visible,
            BTreeMap::from([("b".into(), "Do not redeploy.".into())])
        );
        reopened
            .store_translated_lines(
                id,
                priced.revision,
                direction,
                &[("a".into(), amount.into(), "It costs 9,500,000 won.".into())],
            )
            .unwrap();
        assert_eq!(
            reopened
                .translated_lines(id, priced.revision, direction)
                .unwrap()["a"],
            "It costs 9,500,000 won."
        );
        let reverted = reopened
            .save_with_speakers(&draft, &BTreeMap::new(), None, Some(priced.revision))
            .unwrap();
        assert_eq!(
            reopened
                .translated_lines(id, reverted.revision, direction)
                .unwrap()
                .len(),
            2
        );
        reopened.delete(id, reverted.revision).unwrap();
        let rows: i64 = reopened
            .conn()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM transcript_translations", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(rows, 0);
    }
}
