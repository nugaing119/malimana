use malimana::transcript_store::TranscriptStore;
use malimana::transcription::{Segment, TranscriptDraft};
use std::collections::BTreeMap;

#[test]
fn edits_survive_restart_without_persisting_audio_or_mutating_the_asr_draft() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("transcripts.sqlite3");
    let store = TranscriptStore::new(db.clone());
    assert!(store.list(None).unwrap().is_empty());
    assert!(!db.exists());
    let draft = TranscriptDraft {
        id: uuid::Uuid::new_v4().to_string(),
        source_name: "demo.wav".into(),
        audio_sha256: "a".repeat(64),
        model: "qwen3-asr-0.6b-int8".into(),
        engine_version: "sherpa-onnx 2.0.3".into(),
        provenance: None, // Pre-fingerprint records omit this field in SQLite.
        diarization: None,
        language: "auto".into(),
        duration_ms: 4000,
        elapsed_ms: 22,
        segments: vec![Segment {
            id: "s1".into(),
            start_ms: 0,
            end_ms: 2000,
            text: "최종 승리".into(),
        }],
    };
    let edits = BTreeMap::from([("s1".to_owned(), "최종 승인".to_owned())]);
    let saved = store.save(&draft, &edits, None).unwrap();
    let reopened = TranscriptStore::new(db);
    let found = reopened.open(&draft.id).unwrap();
    assert_eq!(found.draft, draft);
    assert_eq!(found.edits, edits);
    let invalid = BTreeMap::from([("absent".to_owned(), "wrong segment".to_owned())]);
    assert!(reopened
        .save(&draft, &invalid, Some(saved.revision))
        .is_err());
    let mut replaced = draft.clone();
    replaced.segments[0].text = "changed generation".into();
    assert!(reopened
        .save(&replaced, &edits, Some(saved.revision))
        .is_err());
    let restored = reopened
        .save(&draft, &BTreeMap::new(), Some(saved.revision))
        .unwrap();
    assert!(restored.edits.is_empty());
    assert_eq!(restored.first_revision, 1);
    let original_save = reopened.revision(&draft.id, 1).unwrap();
    assert_eq!(original_save.edits, edits);
    assert_eq!(original_save.saved_at, saved.updated_at);
    let retried = reopened.save(&draft, &BTreeMap::new(), Some(1)).unwrap();
    assert_eq!(retried.revision, 2);
    assert!(reopened.revision(&draft.id, 3).is_err());
    assert!(reopened.delete(&draft.id, saved.revision).is_err());
    reopened.delete(&draft.id, restored.revision).unwrap();
    assert!(reopened.open(&draft.id).is_err());
    assert!(reopened.revision(&draft.id, 1).is_err());
    assert!(reopened
        .save(&draft, &edits, Some(restored.revision))
        .is_err());
}

#[test]
fn a_legacy_transcript_keeps_its_last_known_revision_and_continues_from_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("transcripts.sqlite3");
    let id = uuid::Uuid::new_v4().to_string();
    let legacy = serde_json::json!({
        "id": id, "source_name": "회의.wav", "audio_sha256": "a".repeat(64),
        "model": "ggml-small-q5_1.bin", "engine_version": "whisper.cpp", "language": "ko",
        "duration_ms": 1000, "elapsed_ms": 10,
        "segments": [{"id":"s1","start_ms":10,"end_ms":500,"text":"원문"}]
    });
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE transcripts(id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL,
        model TEXT NOT NULL,draft TEXT NOT NULL,edits TEXT NOT NULL,created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,revision INTEGER NOT NULL)",
    )
    .unwrap();
    db.execute(
        "INSERT INTO transcripts VALUES(?1,'회의.wav','ggml-small-q5_1.bin',?2,?3,100,200,7)",
        rusqlite::params![id, legacy.to_string(), r#"{"s1":"legacy-revision-marker"}"#],
    )
    .unwrap();
    drop(db);

    let store = TranscriptStore::new(path.clone());
    let old = store.open(&id).unwrap();
    let entries = store.list_library("", None).unwrap();
    assert_eq!(entries.len(), 1);
    let number = entries[0].number;
    assert_eq!(entries[0].transcript_id.as_deref(), Some(id.as_str()));
    assert_eq!(entries[0].title, "회의.wav");
    assert_eq!((old.first_revision, old.revision), (7, 7));
    assert!(store.revision(&id, 6).is_err());
    let next = store.save(&old.draft, &BTreeMap::new(), Some(7)).unwrap();
    assert_eq!((next.first_revision, next.revision), (7, 8));
    assert!(store.save(&old.draft, &old.edits, Some(7)).is_err());
    let reopened = TranscriptStore::new(path.clone());
    let by_number = reopened
        .list_library(&format!("#{number:04}"), None)
        .unwrap();
    assert_eq!(by_number[0].number, number);
    reopened.rename_library_item(number, "2026").unwrap();
    assert_eq!(
        reopened.list_library("2026", None).unwrap()[0].number,
        number
    );
    assert_eq!(reopened.open(&id).unwrap().draft.source_name, "회의.wav");
    let previous = reopened.revision(&id, 7).unwrap();
    assert_eq!(previous.edits["s1"], "legacy-revision-marker");
    assert_eq!(previous.saved_at, 200);
    assert!(reopened.revision(&id, 8).unwrap().edits.is_empty());
    let person = uuid::Uuid::new_v4().to_string();
    let labels = malimana::transcript_store::Speakers {
        names: BTreeMap::from([(person.clone(), "이전 기록의 화자".into())]),
        assignments: BTreeMap::from([("s1".into(), person)]),
    };
    reopened
        .save_with_speakers(&old.draft, &BTreeMap::new(), Some(&labels), Some(8))
        .unwrap();
    assert_eq!(reopened.open(&id).unwrap().speakers, labels);
    assert!(reopened
        .revision(&id, 8)
        .unwrap()
        .speakers
        .assignments
        .is_empty());
    reopened.delete(&id, 9).unwrap();
    assert!(reopened.revision(&id, 7).is_err());
    let db = rusqlite::Connection::open(&path).unwrap();
    let remaining: (i64, i64, i64) = db.query_row(
        "SELECT (SELECT COUNT(*) FROM transcripts), (SELECT COUNT(*) FROM transcript_revisions),
                (SELECT COUNT(*) FROM transcript_speakers)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).unwrap();
    assert_eq!(remaining, (0, 0, 0));
    assert!(!db
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .exists([])
        .unwrap());
    drop(db);
    for entry in dir.path().read_dir().unwrap() {
        let data = std::fs::read(entry.unwrap().path()).unwrap();
        assert!(!data
            .windows(b"legacy-revision-marker".len())
            .any(|w| w == b"legacy-revision-marker"));
    }
}

#[test]
fn speaker_changes_are_saved_with_text_and_history_and_deleted_with_the_meeting() {
    use malimana::transcript_store::Speakers;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("transcripts.sqlite3");
    let store = TranscriptStore::new(path.clone());
    let draft: TranscriptDraft = serde_json::from_value(serde_json::json!({
        "id": uuid::Uuid::new_v4().to_string(), "source_name":"meeting.wav",
        "audio_sha256":"a".repeat(64), "model":"ggml-small-q5_1.bin", "engine_version":"test",
        "language":"ko", "duration_ms":1000, "elapsed_ms":10,
        "segments":[{"id":"s1","start_ms":0,"end_ms":400,"text":"언제?"},
                    {"id":"s2","start_ms":450,"end_ms":900,"text":"오늘"}]
    }))
    .unwrap();
    let empty = BTreeMap::new();
    store.save(&draft, &empty, None).unwrap();
    let speaker = uuid::Uuid::new_v4().to_string();
    let mut labels = Speakers {
        names: BTreeMap::from([(speaker.clone(), "speaker-history-marker".into())]),
        assignments: BTreeMap::from([("s1".into(), speaker.clone())]),
    };
    let save =
        |labels: &Speakers, rev| store.save_with_speakers(&draft, &empty, Some(labels), Some(rev));
    assert_eq!(save(&labels, 1).unwrap().revision, 2);
    assert_eq!(save(&labels, 1).unwrap().revision, 2);
    labels.names.insert(speaker.clone(), "김 팀장".into());
    labels.assignments.insert("s2".into(), speaker.clone());
    assert!(save(&labels, 1).is_err());
    let edited = BTreeMap::from([("s2".into(), "내일".into())]);
    store
        .save_with_speakers(&draft, &edited, Some(&labels), Some(2))
        .unwrap();
    let reopened = TranscriptStore::new(path.clone());
    assert_eq!(reopened.open(&draft.id).unwrap().draft, draft);
    assert_eq!(
        reopened.revision(&draft.id, 1).unwrap().speakers,
        Speakers::default()
    );
    let second = reopened.revision(&draft.id, 2).unwrap();
    assert_eq!(second.speakers.names[&speaker], "speaker-history-marker");
    assert!(!second.speakers.assignments.contains_key("s2"));
    let third = reopened.revision(&draft.id, 3).unwrap();
    assert_eq!(third.speakers, labels);
    assert_eq!(third.edits, edited);
    assert_eq!(
        store.save(&draft, &empty, Some(3)).unwrap().speakers,
        labels
    );
    let mut invalid = labels.clone();
    invalid.assignments.insert("absent".into(), speaker.clone());
    assert!(save(&invalid, 4).is_err());
    invalid = labels.clone();
    invalid.names.insert(speaker.clone(), "  ".into());
    assert!(save(&invalid, 4).is_err());
    invalid = labels.clone();
    invalid
        .names
        .insert(uuid::Uuid::new_v4().to_string(), "고아".into());
    assert!(save(&invalid, 4).is_err());
    invalid.names = BTreeMap::from([("invalid-id".into(), "이름".into())]);
    invalid.assignments = BTreeMap::from([("s1".into(), "invalid-id".into())]);
    assert!(save(&invalid, 4).is_err());
    assert_eq!(save(&Speakers::default(), 4).unwrap().revision, 5);
    assert_eq!(reopened.revision(&draft.id, 4).unwrap().speakers, labels);
    assert_eq!(
        reopened.open(&draft.id).unwrap().speakers,
        Speakers::default()
    );
    assert!(reopened.delete(&draft.id, 3).is_err());
    reopened.delete(&draft.id, 5).unwrap();
    assert!(reopened.revision(&draft.id, 2).is_err());
    let bytes = std::fs::read(path).unwrap();
    assert!(!bytes
        .windows(b"speaker-history-marker".len())
        .any(|s| s == b"speaker-history-marker"));
}
