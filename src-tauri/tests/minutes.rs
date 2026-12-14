use malimana::{
    transcript_store::{Saved, Speakers, TranscriptStore},
    transcription::{Segment, TranscriptDraft},
};
use std::collections::BTreeMap;

fn transcript() -> Saved {
    let texts = [
        "출시 계획 회의를 시작합니다.",
        "웹 출시는 보류하기로 결정했습니다.",
        "민지가 금요일까지 점검표를 작성합니다.",
        "로그 보관 정책은 아직 결정하지 못했습니다.",
        "고객 안내문도 작성해야 합니다. 담당자와 기한은 아직 정하지 않았습니다.",
    ];
    let draft = TranscriptDraft {
        id: uuid::Uuid::new_v4().to_string(),
        source_name: "개발 회의.wav".into(),
        audio_sha256: "a".repeat(64),
        engine_version: "test".into(),
        provenance: None,
        diarization: None,
        model: "test-asr".into(),
        language: "ko".into(),
        duration_ms: 5000,
        elapsed_ms: 12,
        segments: texts
            .iter()
            .enumerate()
            .map(|(i, text)| Segment {
                id: format!("s{}", i + 1),
                start_ms: i as u64 * 1000,
                end_ms: (i as u64 + 1) * 1000,
                text: text.to_string(),
            })
            .collect(),
    };
    Saved {
        draft,
        revision: 1,
        first_revision: 1,
        created_at: 1,
        updated_at: 1,
        edits: BTreeMap::new(),
        speakers: Speakers::default(),
    }
}

#[test]
fn minutes_reopen_with_the_exact_edited_revision_and_delete_with_the_meeting() {
    use malimana::minutes::{Draft, Fact, Item, Kind};
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("meetings.db");
    let store = TranscriptStore::new(path.clone());
    let demo = transcript();
    let id = &demo.draft.id;
    let edits = BTreeMap::from([("s3".into(), "지윤이 수요일까지 검사합니다.".into())]);
    let who = uuid::Uuid::new_v4().to_string();
    let speakers = Speakers {
        names: BTreeMap::from([(who.clone(), "수현".into())]),
        assignments: BTreeMap::from([("s3".into(), who)]),
    };
    let first = store
        .save_with_speakers(&demo.draft, &edits, Some(&speakers), None)
        .unwrap();
    let item = Item {
        line: 3,
        related_sequences: vec![],
        kind: Kind::Action,
        segment_id: "s3".into(),
        text: edits["s3"].clone(),
        owner: Some(Fact {
            segment_id: "s3".into(),
            text: "지윤".into(),
        }),
        due: None,
        replaces: None,
        support: None,
    };
    let result = |items| Draft {
        model: "test".into(),
        model_sha256: "a".repeat(64),
        prompt_sha256: "b".repeat(64),
        runtime_version: "test".into(),
        missed: vec![],
        items,
    };
    let second = store
        .save_with_speakers(
            &demo.draft,
            &BTreeMap::new(),
            Some(&Speakers::default()),
            Some(1),
        )
        .unwrap();
    // The source changed while inference was in flight. Commit only against its immutable original revision.
    store
        .save_minutes(&first, result(vec![item.clone()]))
        .unwrap();
    let mut bad = item;
    bad.segment_id = "missing".into();
    assert!(store.save_minutes(&second, result(vec![bad])).is_err());
    store.save_minutes(&second, result(vec![])).unwrap();
    let reopened = TranscriptStore::new(path.clone());
    let note = reopened.open_minutes(id, 1).unwrap();
    assert_eq!(note.edition.revision, 1);
    assert_eq!(note.evidence[0].speaker.as_deref(), Some("수현"));
    assert_eq!(note.evidence[0].text, edits["s3"]);
    assert_eq!(
        (note.evidence[0].start_ms, note.evidence[0].end_ms),
        (2000, 3000)
    );
    assert_eq!(reopened.minutes_editions(id).unwrap().len(), 2);
    reopened.delete(id, 2).unwrap();
    assert!(reopened.minutes_editions(id).unwrap().is_empty());
    assert!(reopened.open_minutes(id, 1).is_err());
    assert!(reopened.save_minutes(&second, result(vec![])).is_err());
    let bytes = std::fs::read(path).unwrap();
    assert!(!bytes
        .windows(edits["s3"].len())
        .any(|p| p == edits["s3"].as_bytes()));
}

#[test]
fn human_edits_finalization_and_exports_preserve_the_anchored_source() {
    use malimana::minutes::{
        export::{ExportFormat, ExportTarget},
        review::ReviewState,
    };
    use malimana::minutes::{Draft, Fact, Item, Kind};
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("review.db");
    let store = TranscriptStore::new(path.clone());
    let demo = transcript();
    let source = store.save(&demo.draft, &demo.edits, None).unwrap();
    let id = &source.draft.id;
    let gen = store
        .save_minutes(
            &source,
            Draft {
                model: "test".into(),
                model_sha256: "a".repeat(64),
                prompt_sha256: "b".repeat(64),
                runtime_version: "test".into(),
                missed: vec![],
                items: vec![Item {
                    kind: Kind::Action,
                    line: 3,
                    related_sequences: vec![],
                    segment_id: "s3".into(),
                    text: source.draft.segments[2].text.clone(),
                    owner: Some(Fact {
                        segment_id: "s3".into(),
                        text: "민지".into(),
                    }),
                    due: None,
                    replaces: None,
                    support: Some(Fact {
                        segment_id: "s4".into(),
                        text: "로그 보관 정책".into(),
                    }),
                }],
            },
        )
        .unwrap();
    let mut items = gen.items.clone();
    items[0].text = "검수자가 고친 점검표 [항목]".into();
    items[0].due = Some(malimana::minutes::review::ReviewFact {
        segment_id: None,
        text: "다음 주 수요일".into(),
    });
    let saved = store
        .review_minutes(id, 1, 1, ReviewState::Edited, items.clone())
        .unwrap();
    assert_eq!(saved.edition.edition, 2);
    assert_eq!(saved.evidence[0].text, source.draft.segments[2].text);
    let done = store
        .review_minutes(id, 2, 2, ReviewState::Final, items.clone())
        .unwrap();
    assert_eq!(done.edition.edition, 3);
    assert_eq!(
        store
            .review_minutes(id, 2, 2, ReviewState::Final, items.clone())
            .unwrap()
            .edition
            .edition,
        3
    );
    assert!(store
        .review_minutes(id, 1, 1, ReviewState::Final, items.clone())
        .is_err());
    let reopened = TranscriptStore::new(path);
    let final_note = reopened.open_minutes(id, 3).unwrap();
    assert_eq!(final_note.state, ReviewState::Final);
    assert_ne!(
        reopened.open_minutes(id, 1).unwrap().items[0].text,
        items[0].text
    );
    for format in [
        ExportFormat::Markdown,
        ExportFormat::Text,
        ExportFormat::Json,
    ] {
        let bytes = final_note.export(format).unwrap();
        let target = tmp.path().join(final_note.export_name(format));
        ExportTarget::selected(&target, format)
            .unwrap()
            .write(&final_note)
            .unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), bytes);
        assert!(
            bytes.contains("검수자가 고친 점검표")
                && bytes.contains("다음 주 수요일")
                && bytes.contains("민지")
        );
        if matches!(format, ExportFormat::Json) {
            let doc: serde_json::Value = serde_json::from_str(&bytes).unwrap();
            assert_eq!(doc["state"], "final");
            assert_eq!(doc["items"][0]["text"], items[0].text);
            assert_eq!(doc["evidence"][0]["segment_id"], "s3");
            assert!(doc["items"][0]["due"]["segment_id"].is_null());
            assert_eq!(doc["items"][0]["owner"]["segment_id"], "s3");
            assert_eq!(doc["items"][0]["support"]["segment_id"], "s4");
            assert_eq!(doc["evidence"][1]["segment_id"], "s4");
        } else {
            assert!(bytes.contains("로그 보관 정책"));
            let due = bytes
                .lines()
                .find(|l| l.contains("기한") && l.contains("수요일"))
                .unwrap();
            assert!(due.contains("직접 입력") && !due.contains("근거"));
        }
    }
    let dest = tmp.path().join("existing.md");
    let target = ExportTarget::selected(&dest, ExportFormat::Markdown).unwrap();
    std::fs::write(&dest, "another writer").unwrap();
    assert!(target.write(&final_note).is_err());
    let target = ExportTarget::selected(&dest, ExportFormat::Markdown).unwrap();
    std::fs::write(&dest, "changed since selection").unwrap();
    assert!(target.write(&final_note).is_err());
    assert_eq!(
        std::fs::read_to_string(&dest).unwrap(),
        "changed since selection"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::{symlink, PermissionsExt};
        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o640)).unwrap();
        let link = tmp.path().join("link.md");
        symlink(&dest, &link).unwrap();
        assert!(ExportTarget::selected(&link, ExportFormat::Markdown).is_err());
        #[cfg(target_os = "macos")]
        for (key, value) in [
            ("org.malimana.test", "keep"),
            ("com.apple.TextEncoding", "UTF-16;256"),
        ] {
            assert!(std::process::Command::new("/usr/bin/xattr")
                .args(["-w", key, value])
                .arg(&dest)
                .status()
                .unwrap()
                .success());
        }
        ExportTarget::selected(&dest, ExportFormat::Markdown)
            .unwrap()
            .write(&final_note)
            .unwrap();
        assert_eq!(
            std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
            0o640
        );
        #[cfg(target_os = "macos")]
        {
            let keep = std::process::Command::new("/usr/bin/xattr")
                .args(["-p", "org.malimana.test"])
                .arg(&dest)
                .output()
                .unwrap();
            assert_eq!(String::from_utf8(keep.stdout).unwrap().trim(), "keep");
            let tags = std::process::Command::new("/usr/bin/xattr")
                .arg(&dest)
                .output()
                .unwrap();
            assert!(!String::from_utf8(tags.stdout)
                .unwrap()
                .contains("com.apple.TextEncoding"));
        }
    }
    assert!(ExportTarget::selected(&dest, ExportFormat::Json).is_err());

    let mut invalid = items.clone();
    invalid[0].due.as_mut().unwrap().segment_id = Some("s3".into());
    assert!(store
        .review_minutes(id, 3, 3, ReviewState::Edited, invalid)
        .is_err());
    let mut swapped = items.clone();
    swapped[0].support.as_mut().unwrap().text = "아직 결정하지".into();
    assert!(store
        .review_minutes(id, 3, 3, ReviewState::Edited, swapped)
        .is_err());
    items[0].support = None;
    items[0].segment_id = "s4".into();
    let anchored = store
        .review_minutes(id, 3, 3, ReviewState::Edited, items.clone())
        .unwrap();
    assert_eq!(
        anchored.items[0]
            .owner
            .as_ref()
            .unwrap()
            .segment_id
            .as_deref(),
        Some("s3")
    );
    assert_eq!(anchored.evidence.len(), 2);
    assert_eq!(anchored.text_sources[&items[0].id], "reviewer");
    assert_eq!(
        store
            .review_minutes(id, 3, 4, ReviewState::Edited, items.clone())
            .unwrap()
            .edition
            .edition,
        4
    );
    let mut added = items.remove(0);
    added.id = uuid::Uuid::new_v4().to_string();
    added.kind = Kind::Open;
    added.owner = None;
    added.due = None;
    added.text = "직접 추가한 확인 사항".into();
    let reduced = store
        .review_minutes(id, 4, 4, ReviewState::Final, vec![added])
        .unwrap();
    assert_eq!(reduced.excluded_ids, ["action-3"]);
    for format in [
        ExportFormat::Markdown,
        ExportFormat::Text,
        ExportFormat::Json,
    ] {
        let text = reduced.export(format).unwrap();
        assert!(!text.contains("민지가 금요일까지") && !text.contains("다음 주 수요일"));
        assert!(text.contains("직접 추가한 확인 사항"));
    }
    assert_eq!(
        reopened.open_minutes(id, 3).unwrap().state,
        ReviewState::Final
    );
    reopened.delete(id, 1).unwrap();
    assert!(reopened.open_minutes(id, 3).is_err());
}
