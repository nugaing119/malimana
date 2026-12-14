//! Verify the correction and backup paths for previously saved Korean minutes.
use malimana::transcript_store::{CaptionChange, EditTarget, TranscriptStore};
use serde_json::json;
use std::{fs, path::PathBuf};

#[test]
#[ignore = "requires the 0.1.17 public 44BITS Korean minutes fixture"]
fn verify_korean_technical_context_review() {
    use malimana::transcript_store::NoteView;
    let src = PathBuf::from(
        std::env::var_os("MALIMANA_TECHNICAL_FIXTURE").expect("0.1.17 test database"),
    );
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("test.sqlite3");
    fs::copy(src, &path).unwrap();
    let store = TranscriptStore::new(path);
    let target = EditTarget {
        number: 1,
        revision: 2,
        base: 0,
    };
    let note = store.note_versions(1, 2).unwrap().remove(0);
    let view = json!(NoteView::from(note.clone()));
    assert_eq!(view["outline"]["context"], json!([37, 56, 71]));
    let original = json!(store.open_library_live(1).unwrap());
    assert_eq!(original["direction"], "ko-ko");
    assert_eq!(original["captions"].as_array().unwrap().len(), 76);
    let (_, stop) = tokio::sync::watch::channel(false);
    let review = store.technical_review(target, &stop).unwrap();
    let row = |n| review.lines.iter().find(|l| l.sequence == n).unwrap();
    assert!(row(37).suggestion.is_none());
    assert!(row(56).suggestion.is_none());
    assert_eq!(row(56).tokens, ["3.7"]);
    let corrected = row(71).suggestion.as_ref().unwrap();
    assert!(corrected.contains("DGX Spark나"));
    assert_eq!(
        corrected,
        &original["captions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["sequence"] == 71)
            .unwrap()["original"]
            .as_str()
            .unwrap()
            .replace("DJX파크", "DGX Spark")
    );
    let edit = store
        .change_caption(
            target,
            71,
            CaptionChange::Edit {
                text: corrected.to_string(),
            },
        )
        .unwrap();
    let next = EditTarget {
        base: edit.version,
        ..target
    };
    store.check_technical_line(next, 71, true).unwrap();
    let restored = TranscriptStore::new(tmp.path().join("restored.sqlite3"));
    restored
        .import_library(&store.library_backup().unwrap())
        .unwrap();
    let latest = restored.technical_review(next, &stop).unwrap();
    assert_eq!(latest.checked, [71]);
    assert_eq!(
        latest
            .lines
            .iter()
            .find(|l| l.sequence == 71)
            .unwrap()
            .edited
            .as_ref(),
        Some(corrected)
    );
    assert_eq!(json!(restored.open_library_live(1).unwrap()), original);
    assert_eq!(restored.note_versions(1, 2).unwrap()[0].body, note.body);
    eprintln!("3 context checks, one explicit correction, {} suggested terms, original and prior notes preserved",review.lines.iter().filter(|l|l.suggestion.is_some()).count());
}

#[test]
#[ignore = "requires the isolated 0.1.20 Korean Redis test archive"]
fn stored_korean_minutes_remain_editable_and_exportable_without_a_model() {
    use malimana::transcript_store::ReportOptions;
    let working = tempfile::tempdir().unwrap();
    let db = working.path().join("copy.sqlite3");
    fs::copy(
        std::env::var_os("MALIMANA_PREVIOUS_TEST_ARCHIVE").unwrap(),
        &db,
    )
    .unwrap();
    let store = TranscriptStore::new(db);
    let (n, r) = (2, 1);
    let versions = store.note_versions(n, r).unwrap();
    assert_eq!(versions.len(), 2);
    let previous = json!(versions);
    let original = json!(store.open_library_live(n).unwrap());
    assert_eq!(original["direction"], "ko-ko");
    assert!(original["captions"][2]["original"]
        .as_str()
        .unwrap()
        .contains("320mL"));
    let mut body = versions[0].body.clone();
    body.title = "Redis 지연 시간 검토".into();
    let saved = store
        .save_note(n, r, versions[0].edition, body.clone())
        .unwrap();
    assert_eq!(saved.edition, 3);
    let restored = TranscriptStore::new(working.path().join("restore.sqlite3"));
    restored
        .import_library(&store.library_backup().unwrap())
        .unwrap();
    let all = restored.note_versions(n, r).unwrap();
    assert_eq!(json!(&all[1..]), previous);
    assert_eq!(all[0].body, body);
    let report = restored
        .meeting_report(
            n,
            r,
            &ReportOptions {
                original: true,
                translation: false,
                minutes: Some(2),
                refinement: None,
                correction: Some(1),
                input: None,
            },
        )
        .unwrap();
    let exported: serde_json::Value =
        serde_json::from_slice(&report.render("json").unwrap()).unwrap();
    assert_eq!(exported["minutes"]["body"], previous[0]["body"]);
    assert!(exported["captions"][2]["original"]
        .as_str()
        .unwrap()
        .contains("320ms"));
    assert_eq!(json!(restored.open_library_live(n).unwrap()), original);
    let reverted = restored.restore_note(n, r, 3, 1).unwrap();
    assert_eq!(reverted.body, versions[1].body);
    assert_eq!(restored.note_versions(n, r).unwrap().len(), 4);
}
