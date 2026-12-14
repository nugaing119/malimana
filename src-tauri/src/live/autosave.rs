//! Optional library export after the caption history has been finalized.
use super::{LiveHistory, SendEvent, SubtitleEvent};
use crate::transcript_store::{LibrarySharing, TranscriptStore};
use std::time::Duration;

pub struct AutoArchive {
    store: TranscriptStore,
    sharing: LibrarySharing,
}

impl AutoArchive {
    pub fn new(store: TranscriptStore, sharing: LibrarySharing) -> Self {
        Self { store, sharing }
    }

    pub(super) async fn save(self, history: &LiveHistory, id: &str, emit: &SendEvent) {
        // Retry once. If both attempts fail, pending_recovery remains available.
        for attempt in 0..2 {
            let store = self.store.clone();
            let history = history.clone();
            let id = id.to_owned();
            let result = self
                .sharing
                .change(move || {
                    let Some(receipt) = store.autosave_live_captions(&history, &id)? else {
                        return Ok((None, 0, None));
                    };
                    let (number, revision) = (receipt.item.number, receipt.item.revision);
                    Ok((Some(receipt), number, Some(revision)))
                })
                .await;
            match result {
                Ok(Some(receipt)) => {
                    emit(SubtitleEvent::LibrarySaved { receipt });
                    return;
                }
                Ok(None) => return, // Respect explicit deletion during the session.
                Err(_) if attempt == 0 => tokio::time::sleep(Duration::from_secs(1)).await,
                Err(message) => {
                    emit(SubtitleEvent::LibrarySaveFailed { message });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{archive::Recording, AudioInput, CaptureSource, LiveDirection};
    use std::sync::Arc;

    #[tokio::test]
    async fn stop_without_confirmed_captions_has_nothing_to_archive_or_recover() {
        let dir = tempfile::tempdir().unwrap();
        let history = LiveHistory::new(dir.path().join("live.sqlite3"));
        let recording = Recording::begin(
            &history,
            CaptureSource::System,
            LiveDirection::KoreanOnly,
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(recording.finish_session(false, true).await.unwrap(), None);
        drop(recording);
        assert!(history.unfinished().unwrap().is_empty());
        assert!(history.list(None).unwrap().is_empty());
    }

    #[tokio::test]
    async fn final_archive_includes_last_translation_and_clears_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let history = LiveHistory::new(dir.path().join("live.sqlite3"));
        let store = TranscriptStore::new(dir.path().join("library.sqlite3"));
        let recording = Recording::begin(
            &history,
            CaptureSource::System,
            LiveDirection::EnglishToKorean,
            None,
            None,
        )
        .await
        .unwrap();
        let id = recording.id().to_owned();
        recording
            .caption(SubtitleEvent::Original {
                input: AudioInput::System,
                sequence: 1,
                text: "Check the query plan.".into(),
                end_ms: 181_000,
                after_speech_ms: 0,
            })
            .await
            .unwrap();
        recording
            .caption(SubtitleEvent::Translation {
                sequence: 1,
                text: "쿼리 실행 계획을 확인하세요.".into(),
                after_speech_ms: 100,
            })
            .await
            .unwrap();
        let finished = recording.finish_session(false, true).await.unwrap();
        assert_eq!(finished.as_deref(), Some(id.as_str()));
        drop(recording);
        assert_eq!(history.unfinished().unwrap().len(), 1);
        let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
        let emit: SendEvent = Arc::new(move |event| tx.send(event).is_ok());
        AutoArchive::new(store.clone(), LibrarySharing::default())
            .save(&history, &id, &emit)
            .await;
        let SubtitleEvent::LibrarySaved { receipt } = events.try_recv().unwrap() else {
            panic!("missing final archive receipt");
        };
        assert!(events.try_recv().is_err());
        let saved = store.open_library_live(receipt.item.number).unwrap();
        assert_eq!(saved.captions.len(), 1);
        assert_eq!(
            saved.captions[0].translation.as_deref(),
            Some("쿼리 실행 계획을 확인하세요.")
        );
        assert!(saved.summary.finished_at.is_some());
        assert!(history.unfinished().unwrap().is_empty());
    }
}
