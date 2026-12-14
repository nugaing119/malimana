use malimana::{
    live::LiveHistory,
    transcript_store::{CaptionJobs, TranscriptStore},
    AppCore, EngineFiles,
};
use std::{path::Path, sync::Arc};

fn fixture(path: &Path) -> (TranscriptStore, LiveHistory) {
    let live = LiveHistory::new(path.join("live.sqlite3"));
    let store = TranscriptStore::new(path.join("store.sqlite3"));
    let db = rusqlite::Connection::open(path.join("live.sqlite3")).unwrap();
    live.list(None).unwrap();
    db.execute_batch(r#"INSERT INTO live_sessions(id,created_at,options) VALUES('meeting',1234,'{"source":"system","direction":"ko-en"}');
 INSERT INTO live_captions(session_id,sequence,input,end_ms,original) VALUES
 ('meeting',1,'"system"',1000,'오늘은 출시 계획을 논의합니다.'),
 ('meeting',5,'"system"',2200,'웹 출시는 보류하기로 결정했습니다.'),
 ('meeting',7,'"system"',3400,'민지가 금요일까지 점검표를 작성합니다.');"#).unwrap();
    (store, live)
}

#[tokio::test]
async fn captions_preempt_postprocessing_and_hold_the_slot_through_teardown() {
    let jobs = Arc::new(CaptionJobs::default());
    let notes = jobs.postprocess("job".into()).unwrap();
    let mut stop = notes.cancel.clone();
    let gate = jobs.clone();
    let start = tokio::spawn(async move { gate.live().await.unwrap() });
    stop.changed().await.unwrap();
    assert!(*stop.borrow());
    assert!(!start.is_finished());
    drop(notes);
    let live = start.await.unwrap();
    assert!(jobs.postprocess("busy".into()).is_err());
    drop(live);
    let another = jobs.postprocess("retry".into()).unwrap();
    jobs.cancel("job");
    assert!(!*another.cancel.borrow());
    jobs.cancel("retry");
    assert!(*another.cancel.borrow());
}

#[test]
fn interrupted_captions_reopen_once_and_keep_their_library_number() {
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let original = store.save_live_captions(&live, "meeting").unwrap();
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute(
        "UPDATE live_captions SET translation='Checked.' WHERE sequence=7",
        [],
    )
    .unwrap();
    drop(db);
    assert_eq!(live.unfinished().unwrap().len(), 1);
    let broken = TranscriptStore::new(dir.path().to_owned());
    assert!(live.recover_to_library(&broken, "meeting").is_err());
    assert_eq!(live.unfinished().unwrap().len(), 1);
    live.recover_to_library(&store, "meeting").unwrap();
    let receipt = store.save_live_captions(&live, "meeting").unwrap();
    assert_eq!(receipt.item.number, original.item.number);
    assert!(live.unfinished().unwrap().is_empty());
    let restored =
        serde_json::to_value(store.open_library_live(receipt.item.number).unwrap()).unwrap();
    assert_eq!(restored["captions"][2]["translation"], "Checked.");
    assert_eq!(restored["incomplete"], true);
    assert!(live.recover_to_library(&store, "meeting").is_err());
}

#[test]
fn four_hours_of_ordered_captions_survive_240_library_refreshes() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("captions.sqlite3");
    let live = LiveHistory::new(path.clone());
    let mut db = rusqlite::Connection::open(&path).unwrap();
    live.list(None).unwrap();
    db.execute_batch(r#"INSERT INTO live_sessions(id,created_at,options) VALUES('soak',1,'{"source":"system","direction":"ko-en"}')"#).unwrap();
    let store = TranscriptStore::new(temp.path().join("library.sqlite3"));
    for minute in 1..=240 {
        let tx = db.transaction().unwrap();
        for seq in (minute - 1) * 12 + 1..=minute * 12 {
            tx.execute(r#"INSERT INTO live_captions(session_id,sequence,input,end_ms,original) VALUES('soak',?1,'"system"',?1*5000,?2)"#,rusqlite::params![seq,format!("기록 {seq}")]).unwrap();
            tx.execute(
                "UPDATE live_captions SET translation=?2 WHERE session_id='soak' AND sequence=?1",
                rusqlite::params![seq, format!("Line {seq}")],
            )
            .unwrap();
        }
        tx.commit().unwrap();
        let saved = store.save_live_captions(&live, "soak").unwrap();
        assert_eq!(saved.item.number, 1);
        assert_eq!(saved.item.revision, minute as i64);
        if minute % 120 == 0 {
            let snapshot = serde_json::to_value(store.open_library_live(1).unwrap()).unwrap();
            let rows = snapshot["captions"].as_array().unwrap();
            assert_eq!(rows.len(), minute * 12);
            for (i, row) in rows.iter().enumerate() {
                let seq = i + 1;
                assert_eq!(row["sequence"], seq);
                assert_eq!(row["translation"], format!("Line {seq}"));
                assert_eq!(row["original"], format!("기록 {seq}"));
            }
            eprintln!("simulated minutes {minute}, {} confirmed pairs", rows.len());
        }
    }
}

#[test]
#[ignore = "reopen an interrupted test database in a disposable folder"]
fn restore_interrupted_run() {
    let path = Path::new(&std::env::var("MALIMANA_RECOVERY_FIXTURE").unwrap()).to_owned();
    let tmp = tempfile::tempdir().unwrap();
    for file in ["library.sqlite3", "live.sqlite3"] {
        std::fs::copy(path.join(file), tmp.path().join(file)).unwrap();
    }
    let live = LiveHistory::new(tmp.path().join("live.sqlite3"));
    let store = TranscriptStore::new(tmp.path().join("library.sqlite3"));
    let sessions = live.unfinished().unwrap();
    assert_eq!(sessions.len(), 1);
    let first = serde_json::to_value(&sessions[0]).unwrap();
    let id = first["id"].as_str().unwrap();
    let original = serde_json::to_value(live.open(id).unwrap()).unwrap();
    let last = store.live_save_receipt(&live, id).unwrap().unwrap().item;
    live.recover_to_library(&store, id).unwrap();
    let saved = store.save_live_captions(&live, id).unwrap().item;
    assert_eq!(last.number, saved.number);
    let final_copy = serde_json::to_value(store.open_library_live(saved.number).unwrap()).unwrap();
    assert_eq!(original["captions"], final_copy["captions"]);
    assert_eq!(final_copy["incomplete"], true);
    eprintln!(
        "recovered {} rows in #{} from revision {} to {}",
        final_copy["captions"].as_array().unwrap().len(),
        saved.number,
        last.revision,
        saved.revision
    );
}

#[cfg(unix)]
#[tokio::test]
async fn capture_waits_for_cold_refinement_worker_to_exit() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    let saved = history.recover_to_library(&store, "meeting").unwrap().item;
    let executable = dir.path().join("fake-server");
    let model = dir.path().join("Qwen3.5-4B-Q4_K_M.gguf");
    let pid_path = dir.path().join("pid");
    std::fs::write(&model, b"mock").unwrap();
    std::fs::write(
        &executable,
        "#!/bin/sh\necho $$ > \"${0%/*}/pid\"\nexec /bin/sleep 45\n",
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    let core = AppCore::new(Some(EngineFiles { model, executable }));
    let jobs = CaptionJobs::default();
    let task = store.refine_captions(
        &core,
        saved.number,
        saved.revision,
        "",
        jobs.postprocess("cold".into()).unwrap(),
        |_, _| {},
    );
    let preempt = async {
        let pid = loop {
            if let Some(pid) = std::fs::read_to_string(&pid_path)
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok())
            {
                break pid;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        };
        let _guard = jobs.live().await.unwrap();
        // Signal zero only checks whether this exact process still exists.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(6), async {
        tokio::join!(task, preempt)
    })
    .await
    .unwrap();
    let reason = result.unwrap_err();
    assert!(reason.contains("중단"), "{reason}");
    assert!(store
        .refinement_editions(saved.number, saved.revision)
        .unwrap()
        .is_empty());
    assert!(store
        .note_versions(saved.number, saved.revision)
        .unwrap()
        .is_empty());
}

#[tokio::test]
#[ignore = "requires the local Qwen 4B runtime"]
async fn refine_saved_captions_without_overwriting_or_sharing_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute("UPDATE live_captions SET original='딥 시크 모델의 배포 계획입니다.', translation='Deployment plan for Deep look.' WHERE sequence=1",[]).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let core = AppCore::new(Some(EngineFiles {
        executable: root.join("engine/llama-server"),
        model: root.join("models/Qwen3.5-4B-Q4_K_M.gguf"),
    }));
    let jobs = CaptionJobs::default();
    let item = store.save_live_captions(&live, "meeting").unwrap().item;
    assert!(store
        .refine_captions(
            &core,
            item.number,
            item.revision,
            "",
            jobs.postprocess("early".into()).unwrap(),
            |_, _| {}
        )
        .await
        .is_err());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let initial =
        serde_json::to_value(store.live_library_snapshot(item.number, None).unwrap()).unwrap();
    let term = "딥시크 | DeepSeek";
    for edition in 1..=2 {
        let result = store
            .refine_captions(
                &core,
                item.number,
                item.revision,
                term,
                jobs.postprocess("refine".into()).unwrap(),
                |_, _| {},
            )
            .await
            .unwrap();
        assert_eq!(result.edition, edition);
        let lines = store
            .refined_lines(item.number, item.revision, edition)
            .unwrap();
        assert_eq!(
            lines.iter().map(|row| row.sequence).collect::<Vec<_>>(),
            [1, 5, 7]
        );
        assert_eq!(
            lines[0].corrected.as_deref(),
            Some("딥시크 모델의 배포 계획입니다.")
        );
        assert!(lines[0]
            .translation
            .as_ref()
            .is_some_and(|s| s.contains("DeepSeek")));
        assert!(lines
            .iter()
            .all(|r| r.translation.is_some() || r.warning.is_some()));
        eprintln!("precision edition {edition}: {lines:?}");
        assert_eq!(
            serde_json::to_value(store.live_library_snapshot(item.number, None).unwrap()).unwrap(),
            initial
        );
    }
    use malimana::transcript_store::{LibraryFilter, ReportOptions};
    let filter = LibraryFilter {
        scope: "refined".into(),
        ..Default::default()
    };
    assert_eq!(
        store.find_records("DeepSeek", None, &filter).unwrap().len(),
        1
    );
    let report = store
        .meeting_report(
            item.number,
            item.revision,
            &ReportOptions {
                correction: None,
                original: false,
                translation: true,
                minutes: None,
                refinement: Some(1),
                input: None,
            },
        )
        .unwrap();
    for format in ["txt", "json"] {
        let data = String::from_utf8(report.render(format).unwrap()).unwrap();
        assert!(data.contains("DeepSeek") && !data.contains("딥 시크 모델"));
    }
    assert!(store
        .note_versions(item.number, item.revision)
        .unwrap()
        .is_empty());
    let dest = TranscriptStore::new(dir.path().join("other.db"));
    dest.import_library(&store.library_backup().unwrap())
        .unwrap();
    assert_eq!(
        dest.refinement_editions(item.number, item.revision)
            .unwrap()
            .len(),
        2
    );
    assert!(dest
        .note_versions(item.number, item.revision)
        .unwrap()
        .is_empty());
    if let Some(location) = std::env::var_os("MALIMANA_REFINEMENT_EXAMPLE") {
        let location = Path::new(&location);
        std::fs::create_dir(location).unwrap();
        std::fs::copy(
            dir.path().join("store.sqlite3"),
            location.join("transcripts.sqlite3"),
        )
        .unwrap();
        std::fs::copy(
            dir.path().join("live.sqlite3"),
            location.join("live-captions.sqlite3"),
        )
        .unwrap();
    }
    let raced = store
        .refine_captions(
            &core,
            item.number,
            item.revision,
            term,
            jobs.postprocess("stale".into()).unwrap(),
            |done, total| {
                if done == total {
                    store
                        .rename_live_library_item(item.number, "새 회의 제목")
                        .unwrap();
                }
            },
        )
        .await;
    assert!(raced.is_err());
    let renamed = store.list_live_library("", None).unwrap().pop().unwrap();
    assert_eq!(renamed.revision, item.revision + 1);
    assert!(store.refined_lines(item.number, item.revision, 1).is_err());
    let reopened = TranscriptStore::new(dir.path().join("store.sqlite3"));
    assert_eq!(
        reopened
            .refinement_editions(item.number, renamed.revision)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        reopened
            .refined_lines(item.number, renamed.revision, 1)
            .unwrap()
            .len(),
        3
    );
    store.remove_library_live(item.number).unwrap();
    let notes = rusqlite::Connection::open(dir.path().join("store.sqlite3")).unwrap();
    assert_eq!(
        notes
            .query_row("SELECT COUNT(*) FROM caption_refinements", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[tokio::test]
#[ignore = "requires a completed MALIMANA_REFINEMENT_FIXTURE replay, local Qwen and llama-server"]
async fn refine_a_complete_replay_across_batch_boundaries() {
    let source = Path::new(&std::env::var("MALIMANA_REFINEMENT_FIXTURE").unwrap()).to_owned();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("live.sqlite3");
    std::fs::copy(source.join("captions.sqlite3"), &db).unwrap();
    let history = LiveHistory::new(db);
    let store = TranscriptStore::new(dir.path().join("library.sqlite3"));
    let id = serde_json::to_value(&history.list(None).unwrap()[0]).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let record = store.save_live_captions(&history, &id).unwrap().item;
    let original = serde_json::to_value(store.open_library_live(record.number).unwrap()).unwrap();
    let count = original["captions"].as_array().unwrap().len();
    assert!(count > 5);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let core = AppCore::new(Some(EngineFiles {
        executable: root.join("engine/llama-server"),
        model: root.join("models/Qwen3.5-4B-Q4_K_M.gguf"),
    }));
    let jobs = CaptionJobs::default();
    let glossary = std::env::var("MALIMANA_LIVE_GLOSSARY").unwrap_or_default();
    let report = store
        .refine_captions(
            &core,
            record.number,
            record.revision,
            &glossary,
            jobs.postprocess("batch".into()).unwrap(),
            |done, total| eprintln!("refinement {done}/{total}"),
        )
        .await
        .unwrap();
    let output = store
        .refined_lines(record.number, record.revision, report.edition)
        .unwrap();
    assert_eq!(output.len(), count);
    for (i, row) in output.iter().enumerate() {
        assert_eq!(row.sequence, original["captions"][i]["sequence"]);
        assert!(row.translation.is_some() || row.warning.is_some());
    }
    assert_eq!(
        original,
        serde_json::to_value(store.open_library_live(record.number).unwrap()).unwrap()
    );
    let interrupted = store
        .refine_captions(
            &core,
            record.number,
            record.revision,
            &glossary,
            jobs.postprocess("cancel".into()).unwrap(),
            |done, total| {
                if done > 0 && done < total {
                    jobs.cancel("cancel");
                }
            },
        )
        .await;
    assert!(interrupted.unwrap_err().contains("중단"));
    assert_eq!(
        store
            .refinement_editions(record.number, record.revision)
            .unwrap()
            .len(),
        1
    );
    assert!(store
        .refined_lines(record.number, record.revision, 2)
        .is_err());
    eprintln!("{report:?}");
    eprintln!(
        "{} translated of {count}",
        output
            .iter()
            .filter(|row| row.translation.is_some())
            .count()
    );
}

fn edited_note() -> malimana::transcript_store::NoteBody {
    serde_json::from_value(serde_json::json!({
        "title":"플랫폼 출시 회의","date":"2026-12-12","attendees":"민지, 도윤",
        "entries":[
            {"kind":"decision","sequence":5,"text":"웹 출시 보류","owner":"","due":""},
            {"kind":"action","sequence":7,"text":"점검표 작성","owner":"민지","due":"금요일"}
        ]
    }))
    .unwrap()
}

#[test]
fn imported_draft_is_local_versioned_and_cannot_claim_stale_corrections() {
    use malimana::transcript_store::{CaptionChange, EditTarget};
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    let mut draft = edited_note();
    draft.entries.truncate(1);
    draft.entries[0].sequence = Some(5);
    store.save_note(n, r, 0, draft.clone()).unwrap();
    let target = |base| EditTarget {
        number: n,
        revision: r,
        base,
    };
    store
        .change_caption(
            target(0),
            5,
            CaptionChange::Edit {
                text: "서버 배포는 보류합니다.".into(),
            },
        )
        .unwrap();
    let saved = store
        .save_imported_note(n, r, 1, draft.clone(), Some(1))
        .unwrap();
    assert_eq!(saved.edition, 2);
    assert_eq!(saved.correction, Some(1));
    assert!(saved.origin.contains("Codex"));
    store
        .change_caption(
            target(1),
            5,
            CaptionChange::Edit {
                text: "운영 배포를 보류합니다.".into(),
            },
        )
        .unwrap();
    assert!(store
        .save_imported_note(n, r, 2, draft.clone(), Some(1))
        .is_err());
    assert!(store
        .save_imported_note(n, r, 1, draft.clone(), Some(2))
        .is_err());
    let raw = store
        .save_imported_note(n, r, 2, draft.clone(), None)
        .unwrap();
    assert!(raw.correction.is_none() && raw.refinement.is_none());
    draft.entries[0].sequence = None;
    assert!(store
        .save_imported_note(n, r, 3, draft.clone(), None)
        .is_err());
    draft.entries[0].sequence = Some(999);
    assert!(store.save_imported_note(n, r, 3, draft, None).is_err());
    assert_eq!(store.note_versions(n, r).unwrap().len(), 3);
}

#[test]
fn edited_minutes_keep_evidence_and_reject_stale_edits() {
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    let item = history.recover_to_library(&store, "meeting").unwrap().item;
    let original = serde_json::to_value(store.open_library_live(item.number).unwrap()).unwrap();
    let save = |base, body| store.save_note(item.number, item.revision, base, body);
    let first = save(0, edited_note()).unwrap();
    assert_eq!(first.edition, 1);
    let mut edit = first.body.clone();
    edit.entries[1].owner = "도윤".into();
    edit.entries[1].due = "수요일".into();
    let second = save(1, edit).unwrap();
    assert!(save(1, edited_note()).is_err());
    let mut invalid = edited_note();
    invalid.entries[0].sequence = Some(2);
    assert!(save(2, invalid).is_err());
    let restored = store
        .restore_note(item.number, item.revision, 2, 1)
        .unwrap();
    assert_eq!(restored.edition, 3);
    let all = store.note_versions(item.number, item.revision).unwrap();
    assert_eq!(all[0].body, first.body);
    assert_eq!(all[1].body, second.body);
    assert_eq!(all[0].body.entries[1].sequence, Some(7));
    assert_eq!(
        original,
        serde_json::to_value(store.open_library_live(item.number).unwrap()).unwrap()
    );
    store.save_live_captions(&history, "meeting").unwrap();
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute(
        "UPDATE live_captions SET original='근거가 바뀐 문장' WHERE sequence=7",
        [],
    )
    .unwrap();
    assert!(store.save_live_captions(&history, "meeting").is_err());
    assert_eq!(
        store
            .note_versions(item.number, item.revision)
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        original,
        serde_json::to_value(store.open_library_live(item.number).unwrap()).unwrap()
    );
}

#[test]
fn archive_round_trip_preserves_organization_notes_and_trash() {
    use malimana::transcript_store::{Labels, LibraryFilter};
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    let item = history.recover_to_library(&store, "meeting").unwrap().item;
    store
        .save_note(item.number, item.revision, 0, edited_note())
        .unwrap();
    let labels = Labels {
        folder: "출시".into(),
        tags: vec!["웹".into(), "팀".into()],
        favorite: true,
    };
    store
        .label_record(item.number, item.revision, labels.clone())
        .unwrap();
    let mut filter = LibraryFilter {
        folder: "출시".into(),
        tag: "웹".into(),
        favorite: true,
        from: "2026-12-12".into(),
        to: "2026-12-12".into(),
        scope: "minutes".into(),
        ..Default::default()
    };
    assert_eq!(
        store.find_records("점검표", None, &filter).unwrap().len(),
        1
    );
    filter.tag = "다른 태그".into();
    assert!(store.find_records("", None, &filter).unwrap().is_empty());
    let bytes = store.library_backup().unwrap();
    store.trash_record(item.number, item.revision).unwrap();
    assert!(store.open_library_live(item.number).is_err());
    assert_eq!(store.trash().unwrap().len(), 1);
    assert!(store.save_live_captions(&history, "meeting").is_err());
    let revived = store.restore_trash(item.number).unwrap();
    assert!(revived.revision > item.revision);
    assert!(store
        .live_library_snapshot(item.number, Some(item.revision))
        .is_err());
    assert_eq!(
        store.note_versions(item.number, revived.revision).unwrap()[0].body,
        edited_note()
    );
    let dest = TranscriptStore::new(dir.path().join("other.db"));
    assert_eq!(dest.import_library(&bytes).unwrap().added, 1);
    assert_eq!(dest.import_library(&bytes).unwrap().skipped, 1);
    assert_eq!(dest.labels(item.number, item.revision).unwrap(), labels);
    assert!(dest.import_library(b"{}").is_err());
    let other = String::from_utf8(bytes.clone())
        .unwrap()
        .replace(r#""meeting""#, r#""another""#);
    assert_eq!(dest.import_library(other.as_bytes()).unwrap().added, 1);
    assert_eq!(dest.import_library(other.as_bytes()).unwrap().skipped, 1);
    assert_eq!(dest.list_live_library("", None).unwrap().len(), 2);
    store.trash_record(item.number, revived.revision).unwrap();
    let trash_copy = TranscriptStore::new(dir.path().join("trash.db"));
    trash_copy
        .import_library(&store.library_backup().unwrap())
        .unwrap();
    let restored = trash_copy.restore_trash(item.number).unwrap();
    assert_eq!(
        trash_copy
            .note_versions(item.number, restored.revision)
            .unwrap()[0]
            .body,
        edited_note()
    );
    store.purge_trash(item.number).unwrap();
    assert!(store.trash().unwrap().is_empty());
    assert!(history.open("meeting").is_ok());
}

#[test]
fn review22_english_latency_handles_case_tense_and_repeated_units() {
    use malimana::transcript_store::EditTarget;
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute_batch("UPDATE live_sessions SET options=replace(options,'ko-en','en-ko');
      UPDATE live_captions SET original='Latency is 320 mL. RESPONSE TIME WAS 12.5ml. Water is 20 mL.' WHERE sequence=1;
      UPDATE live_captions SET original='The latency was 42 mL. Response time is 21mL.' WHERE sequence=5;
      UPDATE live_captions SET original='Water is 320 mL. Nonlatency is 3mL. Latency is 8mLPS. Latency is 23ms.' WHERE sequence=7;").unwrap();
    let item = history.recover_to_library(&store, "meeting").unwrap().item;
    let (_, stop) = tokio::sync::watch::channel(false);
    let result = store
        .technical_review(
            EditTarget {
                number: item.number,
                revision: item.revision,
                base: 0,
            },
            &stop,
        )
        .unwrap();
    let line = |seq| result.lines.iter().find(|l| l.sequence == seq).unwrap();
    assert_eq!(
        line(1).suggestion.as_deref(),
        Some("Latency is 320 ms. RESPONSE TIME WAS 12.5ms. Water is 20 mL.")
    );
    assert_eq!(
        line(5).suggestion.as_deref(),
        Some("The latency was 42 ms. Response time is 21ms.")
    );
    assert!(line(1).warnings.iter().any(|m| m.contains("부피")));
    assert!(line(7).suggestion.is_none());
    assert!(!line(7).warnings.iter().any(|m| m.contains("부피")));
    assert_eq!(
        store
            .caption_edit_version(item.number, item.revision)
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn review22_monolingual_editor_does_not_start_a_translation_worker() {
    use malimana::transcript_store::EditTarget;
    for direction in ["ko-ko", "en-en"] {
        let dir = tempfile::tempdir().unwrap();
        let (store, history) = fixture(dir.path());
        let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
        db.execute(
            "UPDATE live_sessions SET options=replace(options,'ko-en',?1)",
            [direction],
        )
        .unwrap();
        let item = history.recover_to_library(&store, "meeting").unwrap().item;
        let jobs = CaptionJobs::default();
        let result = store
            .translate_selected(
                &AppCore::new(None),
                EditTarget {
                    number: item.number,
                    revision: item.revision,
                    base: 0,
                },
                vec![1],
                "",
                jobs.postprocess("mono".into()).unwrap(),
                |_, _| panic!("unexpected model progress"),
            )
            .await;
        let message = result.unwrap_err();
        assert!(message.contains("정밀 번역"), "{message}");
        assert_eq!(
            store
                .caption_edit_version(item.number, item.revision)
                .unwrap(),
            0
        );
    }
}

#[test]
fn technical_review_catches_volume_units_in_latency_but_not_real_volume() {
    use malimana::transcript_store::EditTarget;
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute_batch("UPDATE live_sessions SET options=replace(options,'ko-en','ko-ko');
      UPDATE live_captions SET original='응답시간은 320mL였습니다.' WHERE sequence=1;
      UPDATE live_captions SET original='물은 320mL입니다.' WHERE sequence=5;
      UPDATE live_captions SET original='지연 시간은 320ms, 메모리는 128GB입니다.' WHERE sequence=7;").unwrap();
    let item = history.recover_to_library(&store, "meeting").unwrap().item;
    let (_, stop) = tokio::sync::watch::channel(false);
    let report = store
        .technical_review(
            EditTarget {
                number: item.number,
                revision: item.revision,
                base: 0,
            },
            &stop,
        )
        .unwrap();
    assert_eq!(report.lines.len(), 3);
    let issue = &report.lines[0];
    assert_eq!(issue.tokens, ["320mL"]);
    assert!(issue
        .warnings
        .iter()
        .any(|message| message.contains("시간")));
    assert_eq!(
        issue.suggestion.as_deref(),
        Some("응답시간은 320ms였습니다.")
    );
    for entry in &report.lines[1..] {
        assert!(entry.suggestion.is_none() && entry.warnings.is_empty());
    }
    assert_eq!(
        store
            .caption_edit_version(item.number, item.revision)
            .unwrap(),
        0
    );
}

#[test]
fn technical_review_flags_ambiguous_units_and_values_for_manual_check() {
    use malimana::transcript_store::EditTarget;
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute_batch("UPDATE live_sessions SET options=replace(options,'ko-en','ko-ko');
      UPDATE live_captions SET original='맥북 128개가 필요하고 최소 64개가 필요해요.' WHERE sequence=1;
      UPDATE live_captions SET original='128기가 메모리와 5,600만원, 700만원' WHERE sequence=5;
      UPDATE live_captions SET original='GPU 메모리 512GB, 32B, 지연 320ms, v2.4.1' WHERE sequence=7;").unwrap();
    let item = history.recover_to_library(&store, "meeting").unwrap().item;
    let t = EditTarget {
        number: item.number,
        revision: item.revision,
        base: 0,
    };
    let (_, stop) = tokio::sync::watch::channel(false);
    let review = serde_json::to_value(store.technical_review(t, &stop).unwrap()).unwrap();
    let rows = review["lines"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["tokens"], serde_json::json!(["128개", "64개"]));
    assert!(rows[0]["warnings"].as_array().unwrap().len() > 0);
    assert_eq!(
        rows[1]["tokens"],
        serde_json::json!(["128기가", "5,600만원", "700만원"])
    );
    assert!(rows[1]["warnings"].as_array().unwrap().len() > 0);
    assert_eq!(rows[2]["warnings"], serde_json::json!([]));
    assert!(rows.iter().all(|r| r["suggestion"].is_null()));
}

#[test]
fn technical_review_keeps_removed_and_replaced_units_visible() {
    use malimana::transcript_store::{CaptionChange, EditTarget};
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute(
        "UPDATE live_captions SET original='512GB 32B 320ms v2.4.1' WHERE sequence=1",
        [],
    )
    .unwrap();
    db.execute(
        "UPDATE live_captions SET original='300ms' WHERE sequence=5",
        [],
    )
    .unwrap();
    let item = history.recover_to_library(&store, "meeting").unwrap().item;
    let mut target = EditTarget {
        number: item.number,
        revision: item.revision,
        base: 0,
    };
    for (n, text) in [(1, "512Gb 32B v2.4.10"), (5, "실행 완료")] {
        target.base = store
            .change_caption(target, n, CaptionChange::Edit { text: text.into() })
            .unwrap()
            .version;
    }
    let (_, stop) = tokio::sync::watch::channel(false);
    let report = serde_json::to_value(store.technical_review(target, &stop).unwrap()).unwrap();
    assert_eq!(
        report["lines"][0]["original_tokens"],
        serde_json::json!(["512GB", "32B", "320ms", "v2.4.1"])
    );
    assert_eq!(
        report["lines"][0]["tokens"],
        serde_json::json!(["512Gb", "32B", "v2.4.10"])
    );
    assert_eq!(
        report["lines"][1]["original_tokens"],
        serde_json::json!(["300ms"])
    );
    assert_eq!(report["lines"][1]["tokens"], serde_json::json!([]));
}

#[test]
fn technical_review_checks_follow_the_verified_caption_and_survive_backup() {
    use malimana::transcript_store::{CaptionChange, EditTarget};
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    let early = store.save_live_captions(&history, "meeting").unwrap().item;
    let mut target = EditTarget {
        number: early.number,
        revision: early.revision,
        base: 0,
    };
    assert!(store.check_technical_line(target, 1, true).is_err());
    let item = history.recover_to_library(&store, "meeting").unwrap().item;
    target.revision = item.revision;
    let (_, cancel) = tokio::sync::watch::channel(false);
    assert!(store.check_technical_line(target, 6, true).is_err());
    for n in [1, 5] {
        store.check_technical_line(target, n, true).unwrap();
    }
    assert_eq!(
        store.technical_review(target, &cancel).unwrap().checked,
        [1, 5]
    );
    let stale = target;
    target.base = store
        .change_caption(
            target,
            5,
            CaptionChange::Edit {
                text: "Redis 교정본".into(),
            },
        )
        .unwrap()
        .version;
    assert!(store.check_technical_line(stale, 5, true).is_err());
    assert_eq!(
        store.technical_review(target, &cancel).unwrap().checked,
        [1]
    );
    store.check_technical_line(target, 5, true).unwrap();
    let backup = store.library_backup().unwrap();
    let restored = TranscriptStore::new(dir.path().join("new.sqlite3"));
    restored.import_library(&backup).unwrap();
    assert_eq!(
        restored.technical_review(target, &cancel).unwrap().checked,
        [1, 5]
    );
    restored.check_technical_line(target, 1, false).unwrap();
    assert_eq!(
        restored.technical_review(target, &cancel).unwrap().checked,
        [5]
    );
    let original = serde_json::to_value(restored.open_library_live(item.number).unwrap()).unwrap();
    assert!(original["captions"][1]["original"]
        .as_str()
        .unwrap()
        .contains("웹 출시"));
}

#[test]
fn technical_review_suggests_terms_without_guessing_numbers_or_changing_the_archive() {
    use malimana::transcript_store::EditTarget;
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute_batch("UPDATE live_sessions SET options=replace(options,'ko-en','ko-ko');
        UPDATE live_captions SET original='맞아요 근데 DJX파크나 이런 거는 지금 한국만 950이지' WHERE sequence=1;
        UPDATE live_captions SET original='QN 3.7, 512GB, 512Gb, 32B, 320ms, v2.4.1' WHERE sequence=5;
        UPDATE live_captions SET original='레디스와 쿠버네티스에서 딥시크를 사용합니다.' WHERE sequence=7;").unwrap();
    let item = history.recover_to_library(&store, "meeting").unwrap().item;
    let target = EditTarget {
        number: item.number,
        revision: item.revision,
        base: 0,
    };
    let before = serde_json::to_value(store.open_library_live(item.number).unwrap()).unwrap();
    let (_, cancel) = tokio::sync::watch::channel(false);
    let report = store.technical_review(target, &cancel).unwrap();
    assert_eq!(
        report.lines[0].suggestion.as_deref(),
        Some("맞아요 근데 DGX Spark나 이런 거는 지금 한국만 950이지")
    );
    assert_eq!(
        report.lines[1].tokens,
        ["3.7", "512GB", "512Gb", "32B", "320ms", "v2.4.1"]
    );
    assert_eq!(report.lines[1].suggestion, None);
    assert_eq!(
        report.lines[2].suggestion.as_deref(),
        Some("Redis와 Kubernetes에서 DeepSeek를 사용합니다.")
    );
    assert_eq!(
        before,
        serde_json::to_value(store.open_library_live(item.number).unwrap()).unwrap()
    );
    assert_eq!(
        store
            .caption_edit_version(item.number, item.revision)
            .unwrap(),
        0
    );
}

#[test]
fn technical_outline_groups_diagnosis_and_owners_without_rewriting_the_notes() {
    use malimana::transcript_store::{NoteBody, ReportOptions};
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let entries=[
        ("summary","검색 API 2.4.1에서 시간 초과가 발생했습니다.",""),
        ("summary","원인은 Redis 연결 풀 고갈로 확인됐습니다.",""),
        ("summary","해결 방안으로 연결 풀을 64개로 늘리는 방안을 제안합니다.",""),
        ("decision","운영 배포를 보류하기로 했습니다.",""),
        ("action","장애 원인 조사","김민지"),
        ("action","롤백 문서 작성","이도윤"),
        ("action","부하 시험 재실행","김민지"),
        ("action","새 장비 검토",""),
        ("open","일정은 아직 미정입니다.",""),
        ("summary","다른 원인은 네트워크 지연으로 추정됩니다.",""),
        ("summary","측정 결과 응답 시간은 320ms였습니다.",""),
    ].into_iter().map(|(kind,text,owner)|serde_json::json!({"kind":kind,"text":text,"owner":owner,"sequence":5,"related_sequences":[1]})).collect::<Vec<_>>();
    let body:NoteBody=serde_json::from_value(serde_json::json!({"title":"검색 API 장애 검토","attendees":"","date":"","entries":entries})).unwrap();
    let n = item.number;
    let r = item.revision;
    store.save_note(n, r, 0, body.clone()).unwrap();
    let report = store
        .meeting_report(
            n,
            r,
            &ReportOptions {
                minutes: Some(1),
                original: false,
                translation: false,
                input: None,
                refinement: None,
                correction: None,
            },
        )
        .unwrap();
    let txt = String::from_utf8(report.render("txt").unwrap()).unwrap();
    for heading in [
        "핵심 요약",
        "주요 논의",
        "문제",
        "원인",
        "원인 후보",
        "해결 방안",
        "결정 사항",
        "할 일 · 김민지",
        "할 일 · 이도윤",
        "할 일 · 담당 미지정",
        "미결 사항",
    ] {
        assert!(
            txt.lines().any(|s| s == heading),
            "missing {heading} in {txt}"
        );
    }
    let tasks = txt.split_once("할 일 · 김민지").unwrap().1;
    assert!(tasks.find("부하 시험 재실행") < tasks.find("롤백 문서 작성"));
    let doc: serde_json::Value = serde_json::from_slice(&report.render("json").unwrap()).unwrap();
    let points = doc["outline"]["highlights"].as_array().unwrap();
    assert!((3..=5).contains(&points.len()));
    assert!(points.iter().any(|p| p["text"] == "운영 배포 보류"));
    assert!(points
        .iter()
        .any(|p| p["text"] == "측정 결과 응답 시간은 320ms"));
    assert!(points.iter().all(|p| p["entry"]
        .as_u64()
        .is_some_and(|idx| idx < body.entries.len() as u64)));
    assert_eq!(doc["minutes"]["body"], serde_json::json!(&body));
    assert_eq!(store.note_versions(n, r).unwrap()[0].body, body);
    let mut long = body;
    long.entries.truncate(3);
    for entry in &mut long.entries {
        entry.text = format!(
            "{} {}",
            "지속적인 부하가 유지되는 환경에서 ".repeat(10),
            entry.text
        );
    }
    store.save_note(n, r, 1, long).unwrap();
    let report = store
        .meeting_report(
            n,
            r,
            &ReportOptions {
                minutes: Some(2),
                original: false,
                translation: false,
                input: None,
                refinement: None,
                correction: None,
            },
        )
        .unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&report.render("json").unwrap()).unwrap();
    assert_eq!(doc["outline"]["highlights"].as_array().unwrap().len(), 3);
}

#[test]
fn meeting_export_respects_selected_sections_and_formats() {
    use malimana::transcript_store::ReportOptions;
    let tmp = tempfile::tempdir().unwrap();
    let (store, history) = fixture(tmp.path());
    let db = rusqlite::Connection::open(tmp.path().join("live.sqlite3")).unwrap();
    db.execute(
        "UPDATE live_captions SET translation='A confidential translation' WHERE sequence=1",
        [],
    )
    .unwrap();
    let item = history.recover_to_library(&store, "meeting").unwrap().item;
    store
        .save_note(item.number, item.revision, 0, edited_note())
        .unwrap();
    let mut options = ReportOptions {
        correction: None,
        original: false,
        translation: false,
        minutes: Some(1),
        refinement: None,
        input: None,
    };
    let report = store
        .meeting_report(item.number, item.revision, &options)
        .unwrap();
    for ext in ["txt", "json", "md", "docx", "pdf"] {
        let bytes = report.render(ext).unwrap();
        match ext {
            "docx" => assert!(bytes.starts_with(b"PK")),
            "pdf" => assert!(bytes.starts_with(b"%PDF")),
            _ => {
                let text = String::from_utf8(bytes.clone()).unwrap();
                assert!(text.contains("점검표 작성") && text.contains("금요일"));
                assert!(
                    !text.contains("A confidential translation") && !text.contains("오늘은 출시")
                );
            }
        }
        if let Some(dir) = std::env::var_os("MALIMANA_REPORT_OUT") {
            std::fs::write(Path::new(&dir).join(format!("meeting.{ext}")), bytes).unwrap();
        }
    }
    options.minutes = None;
    assert!(store
        .meeting_report(item.number, item.revision, &options)
        .is_err());
    options.translation = true;
    let text = String::from_utf8(
        store
            .meeting_report(item.number, item.revision, &options)
            .unwrap()
            .render("txt")
            .unwrap(),
    )
    .unwrap();
    assert!(text.contains("A confidential translation"));
    assert!(!text.contains("점검표 작성") && !text.contains("오늘은 출시"));
}

#[test]
fn legacy_notes_and_detached_translations_survive_trash_and_import() {
    use malimana::transcript_store::LibraryFilter;
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    let saved = history.recover_to_library(&store, "meeting").unwrap().item;
    let item = store
        .rename_live_library_item(saved.number, "구버전 제목")
        .unwrap();
    let db = rusqlite::Connection::open(dir.path().join("store.sqlite3")).unwrap();
    let draft = serde_json::json!({"model":"이전 모델","model_sha256":"","prompt_sha256":"","runtime_version":"","items":[],"missed":[{"first":"1","last":"5","pass":"records","reason":"검증 불가"}]});
    db.execute(
        "INSERT INTO library_minutes(number,draft) VALUES(?1,?2)",
        rusqlite::params![item.number, draft.to_string()],
    )
    .unwrap();
    let mut filter = LibraryFilter {
        scope: "minutes".into(),
        ..Default::default()
    };
    let records = store.find_records("구버전", None, &filter).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(
        serde_json::json!(&records[0])["document"],
        serde_json::json!({"document_type":"meeting","edition":1})
    );
    store
        .save_note(item.number, item.revision, 1, edited_note())
        .unwrap();
    assert!(store
        .find_records("구버전", None, &filter)
        .unwrap()
        .is_empty());
    let old = serde_json::json!([{"sequence":12,"translation":"earlier translation"}]).to_string();
    db.execute(
        "INSERT INTO caption_refinements VALUES(?1,1,zeroblob(32),1,'old',0,0,0,?2)",
        rusqlite::params![item.number, old],
    )
    .unwrap();
    filter.scope = "refined".into();
    assert!(store
        .find_records("earlier", None, &filter)
        .unwrap()
        .is_empty());
    store.trash_record(item.number, item.revision).unwrap();
    let dest = TranscriptStore::new(dir.path().join("dest.db"));
    dest.import_library(&store.library_backup().unwrap())
        .unwrap();
    let restored = dest.restore_trash(item.number).unwrap();
    assert!(dest
        .refinement_editions(item.number, restored.revision)
        .unwrap()
        .is_empty());
    let versions = dest.note_versions(item.number, restored.revision).unwrap();
    assert_eq!(versions[1].body.title, "구버전 제목");
    for v in versions {
        let saved = serde_json::to_value(v).unwrap();
        assert_eq!(saved["unverified"][0]["last"], "5");
    }
    let contents = String::from_utf8(dest.library_backup().unwrap()).unwrap();
    assert!(contents.contains("earlier translation"));
}

#[test]
fn invalid_dates_roll_back_the_entire_import() {
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    history.recover_to_library(&store, "meeting").unwrap();
    let mut backup: serde_json::Value =
        serde_json::from_slice(&store.library_backup().unwrap()).unwrap();
    let records = backup["records"].as_array_mut().unwrap();
    let mut other = records[0].clone();
    other["number"] = 2.into();
    other["session"]["id"] = "corrupt".into();
    other["session"]["created_at"] = 1_797_051_234_000_000i64.into();
    records.push(other);
    let dest = TranscriptStore::new(dir.path().join("dest.db"));
    assert!(dest
        .import_library(&serde_json::to_vec(&backup).unwrap())
        .is_err());
    assert!(dest.list_live_library("", None).unwrap().is_empty());
}

#[test]
fn older_translations_are_checked_without_changing_the_backup() {
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    history.recover_to_library(&store, "meeting").unwrap();
    let mut data: serde_json::Value =
        serde_json::from_slice(&store.library_backup().unwrap()).unwrap();
    let record = &mut data["records"][0];
    record["session"]["captions"][0]["original"] = "전라남도 위원회".into();
    record["translations"] = serde_json::json!([{"edition":1,"model":"legacy","created_at":1000,"source_revision":1,"lines":[
        {"sequence":1,"translation":"Gyeongnam Province Committee"},
        {"sequence":5,"translation":"The web launch was deferred."},
        {"sequence":7,"translation":"Minji will prepare the checklist by Friday."}
    ]}]);
    let restored = TranscriptStore::new(dir.path().join("archive.db"));
    restored
        .import_library(&serde_json::to_vec(&data).unwrap())
        .unwrap();
    let before = restored.library_backup().unwrap();
    let item = restored.list_live_library("", None).unwrap().remove(0);
    let lines = restored
        .refined_lines(item.number, item.revision, 1)
        .unwrap();
    assert_eq!(lines[0].warning.as_deref(), Some("지명 확인"));
    assert_eq!(
        lines[0].translation.as_deref(),
        Some("Gyeongnam Province Committee")
    );
    assert_eq!(restored.library_backup().unwrap(), before);
}

#[test]
fn caption_edits_preserve_original_and_history_through_trash_and_backup() {
    use malimana::transcript_store::{CaptionChange, EditTarget};
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    let item = store.save_live_captions(&history, "meeting").unwrap().item;
    let target = |base| EditTarget {
        number: item.number,
        revision: item.revision,
        base,
    };
    let edit = || CaptionChange::Edit {
        text: "모바일 출시를 결정했습니다.".into(),
    };
    assert!(store.change_caption(target(0), 5, edit()).is_err());
    let saved = history.recover_to_library(&store, "meeting").unwrap().item;
    let n = saved.number;
    let r = saved.revision;
    let target = |base| EditTarget {
        number: n,
        revision: r,
        base,
    };
    let original = serde_json::to_value(store.open_library_live(n).unwrap()).unwrap();
    assert!(store.change_caption(target(0), 3, edit()).is_err());
    assert!(store
        .change_caption(target(0), 5, CaptionChange::Edit { text: " ".into() })
        .is_err());
    store.change_caption(target(0), 5, edit()).unwrap();
    assert!(store.change_caption(target(0), 1, edit()).is_err());
    let edits = store.caption_edits(n, r).unwrap();
    assert_eq!((edits.version, edits.rows.len()), (1, 1));
    assert_eq!(
        edits.rows[0].text.as_deref(),
        Some("모바일 출시를 결정했습니다.")
    );
    assert!(edits.rows[0].translation.is_none());
    store
        .change_caption(target(1), 5, CaptionChange::Restore { version: 0 })
        .unwrap();
    assert!(store.caption_edits(n, r).unwrap().rows.is_empty());
    store
        .change_caption(target(2), 5, CaptionChange::Restore { version: 1 })
        .unwrap();
    assert_eq!(
        serde_json::to_value(store.open_library_live(n).unwrap()).unwrap(),
        original
    );
    assert!(store.trash_unedited_record(n, r).is_err());
    let before = store.caption_history(n, r, 5, None).unwrap();
    assert_eq!(
        before.iter().map(|row| row.version).collect::<Vec<_>>(),
        [3, 2, 1]
    );
    assert_eq!(store.caption_history(n, r, 5, Some(2)).unwrap().len(), 1);
    store.trash_record(n, r).unwrap();
    let other = TranscriptStore::new(dir.path().join("other.db"));
    other
        .import_library(&store.library_backup().unwrap())
        .unwrap();
    let restored = other.restore_trash(n).unwrap();
    assert_eq!(
        other
            .caption_history(n, restored.revision, 5, None)
            .unwrap(),
        before
    );
    assert_eq!(
        other.caption_edits(n, restored.revision).unwrap().version,
        3
    );
    assert_eq!(
        serde_json::to_value(other.open_library_live(n).unwrap()).unwrap(),
        original
    );
}

#[test]
fn corrected_report_and_review_never_reuse_an_unrelated_translation() {
    use malimana::transcript_store::{CaptionChange, EditTarget, ReportOptions};
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute("UPDATE live_captions SET original='전라남도 조례안',translation='Gyeongnam Province Ordinance' WHERE sequence=1",[]).unwrap();
    db.execute(
        "UPDATE live_captions SET translation='Web release deferred.' WHERE sequence=5",
        [],
    )
    .unwrap();
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let n = item.number;
    let r = item.revision;
    let target = |base| EditTarget {
        number: n,
        revision: r,
        base,
    };
    let jobs = CaptionJobs::default();
    let alerts = store
        .check_captions(
            target(0),
            "",
            &jobs.postprocess("check".into()).unwrap().cancel,
        )
        .unwrap();
    assert!(alerts
        .iter()
        .any(|x| x.sequence == 1 && x.reason.contains("지명")));
    store
        .change_caption(
            target(0),
            5,
            CaptionChange::Edit {
                text: "모바일 출시를 결정했습니다.".into(),
            },
        )
        .unwrap();
    let options: ReportOptions = serde_json::from_value(
        serde_json::json!({"original":true,"translation":true,"correction":1}),
    )
    .unwrap();
    let data = store
        .meeting_report(n, r, &options)
        .unwrap()
        .render("json")
        .unwrap();
    let output: serde_json::Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(
        output["captions"][1]["original"],
        "모바일 출시를 결정했습니다."
    );
    assert!(output["captions"][1].get("translation").is_none());
    assert!(output["captions"][1]["warning"]
        .as_str()
        .unwrap()
        .contains("재번역"));
    assert_eq!(
        output["captions"][0]["translation"],
        "Gyeongnam Province Ordinance"
    );
    store
        .change_caption(target(1), 5, CaptionChange::Restore { version: 0 })
        .unwrap();
    assert!(store.meeting_report(n, r, &options).is_err());
}

#[tokio::test]
#[ignore = "requires local Qwen 4B"]
async fn selected_captions_translate_only_requested_rows_without_creating_minutes() {
    use malimana::transcript_store::{CaptionChange, EditTarget};
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let n = item.number;
    let r = item.revision;
    let target = |base| EditTarget {
        number: n,
        revision: r,
        base,
    };
    let original = serde_json::to_value(store.open_library_live(n).unwrap()).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let core = AppCore::new(Some(EngineFiles {
        executable: root.join("engine/llama-server"),
        model: root.join("models/Qwen3.5-4B-Q4_K_M.gguf"),
    }));
    let jobs = CaptionJobs::default();
    store
        .change_caption(
            target(0),
            5,
            CaptionChange::Edit {
                text: "의사일정 제7항 재석 31명 중 찬성 31명으로 가결되었음을 선포합니다.".into(),
            },
        )
        .unwrap();
    let job = || jobs.postprocess("selected".into()).unwrap();
    assert!(store
        .translate_selected(&core, target(1), vec![5, 5], "", job(), |_, _| {})
        .await
        .is_err());
    assert!(store
        .translate_selected(&core, target(1), vec![999], "", job(), |_, _| {})
        .await
        .is_err());
    let updated = store
        .translate_selected(&core, target(1), vec![5], "", job(), |_, total| {
            assert_eq!(total, 1)
        })
        .await
        .unwrap();
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].sequence, 5);
    assert!(updated[0].translation.as_deref().unwrap().contains("31"));
    assert!(store.caption_history(n, r, 7, None).unwrap().is_empty());
    let cancel = job();
    jobs.cancel("selected");
    assert!(store
        .translate_selected(&core, target(2), vec![1], "", cancel, |_, _| {})
        .await
        .is_err());
    assert_eq!(store.caption_edits(n, r).unwrap().version, 2);
    assert!(store.note_versions(n, r).unwrap().is_empty());
    assert_eq!(
        serde_json::to_value(store.open_library_live(n).unwrap()).unwrap(),
        original
    );
    let live_permit = jobs.live().await.unwrap();
    assert!(jobs.exclusive().is_err());
    assert!(jobs.postprocess("check".into()).is_err());
    drop(live_permit);
}

#[test]
fn monolingual_review_flags_explicit_places_and_counts() {
    use malimana::transcript_store::EditTarget;
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute(
        "UPDATE live_sessions SET options=replace(options,'ko-en','ko-ko')",
        [],
    )
    .unwrap();
    db.execute(
        "UPDATE live_captions SET original='서울에서 30명 참석' WHERE sequence=1",
        [],
    )
    .unwrap();
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let target = EditTarget {
        number: item.number,
        revision: item.revision,
        base: 0,
    };
    let jobs = CaptionJobs::default();
    let task = jobs.postprocess("check".into()).unwrap();
    let issues = store.check_captions(target, "", &task.cancel).unwrap();
    assert!(issues
        .iter()
        .any(|i| i.sequence == 1 && i.reason.contains("지명") && i.reason.contains("숫자")));
    assert!(issues.iter().all(|i| !i.reason.contains("재번역")));

    use malimana::transcript_store::{CaptionChange, ReportOptions};
    let edit = store
        .change_caption(
            target,
            1,
            CaptionChange::Edit {
                text: "서울에서 31명 참석".into(),
            },
        )
        .unwrap();
    let updated = EditTarget {
        base: edit.version,
        ..target
    };
    let issues = store.check_captions(updated, "", &task.cancel).unwrap();
    assert!(issues
        .iter()
        .any(|i| i.sequence == 1 && i.reason.contains("숫자")));
    assert!(issues.iter().all(|i| !i.reason.contains("재번역")));
    let report = store
        .meeting_report(
            item.number,
            item.revision,
            &ReportOptions {
                minutes: None,
                original: true,
                translation: true,
                correction: Some(updated.base),
                refinement: None,
                input: None,
            },
        )
        .unwrap();
    let txt = String::from_utf8(report.render("txt").unwrap()).unwrap();
    assert!(txt.contains("서울에서 31명 참석"));
    assert!(!txt.contains("재번역"));
}

fn sample_participants() -> malimana::transcript_store::Roster {
    serde_json::from_value(serde_json::json!({
      "version":0,
      "people":[
       {"id":"p1","name":"한민지","role":"팀장","organization":"기획팀"},
       {"id":"p2","name":"윤지호","role":"개발자","organization":"개발팀"}
      ],
      "assignments":{"1":"p1","5":"p1","7":"p2"}
    }))
    .unwrap()
}

#[test]
fn participant_assignment_is_private_atomic_and_survives_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    let early = store.save_live_captions(&history, "meeting").unwrap().item;
    assert!(store
        .save_roster(early.number, early.revision, sample_participants())
        .is_err());
    let item = history.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    let snapshot =
        || serde_json::to_value(store.live_library_snapshot(n, Some(r)).unwrap()).unwrap();
    let original = snapshot();
    assert!(store.roster(n, r).unwrap().people.is_empty());
    let mut wrong = sample_participants();
    wrong.assignments.insert(6, "p1".into());
    assert!(store.save_roster(n, r, wrong).is_err());
    let mut dangling = sample_participants();
    dangling.people.pop();
    assert!(store.save_roster(n, r, dangling).is_err());
    let saved = store.save_roster(n, r, sample_participants()).unwrap();
    assert_eq!(saved.version, 1);
    assert!(store.save_roster(n, r, sample_participants()).is_err());
    assert_eq!(store.roster(n, r).unwrap(), saved);
    assert_eq!(snapshot(), original);
    let mut next = saved;
    next.people.remove(0);
    next.assignments.retain(|_, id| id != "p1");
    let updated = store.save_roster(n, r, next).unwrap();
    assert_eq!(updated.assignments.len(), 1);
    let renamed = store.rename_live_library_item(n, "봄 회의").unwrap();
    assert_eq!(store.roster(n, renamed.revision).unwrap(), updated);
    assert!(store.roster(n, r).is_err());
    store.trash_record(n, renamed.revision).unwrap();
    let other = TranscriptStore::new(dir.path().join("other.db"));
    let backup = store.library_backup().unwrap();
    assert_eq!(other.import_library(&backup).unwrap().added, 1);
    assert_eq!(other.import_library(&backup).unwrap().skipped, 1);
    let restored = other.restore_trash(n).unwrap();
    assert_eq!(other.roster(n, restored.revision).unwrap(), updated);
}

#[test]
fn speaker_labels_are_distinct_from_owners_in_saved_minutes_and_reports() {
    use malimana::transcript_store::ReportOptions;
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    let mut roster = store.save_roster(n, r, sample_participants()).unwrap();
    let mut body = edited_note();
    body.entries[1].related_sequences = vec![5];
    let first = store.save_note(n, r, 0, body).unwrap();
    assert_eq!(first.body.entries[1].owner, "민지");
    roster.people[1].name = "임도윤".into();
    store.save_roster(n, r, roster).unwrap();
    store.restore_note(n, r, 1, 1).unwrap();
    let options = ReportOptions {
        original: true,
        translation: false,
        minutes: Some(2),
        refinement: None,
        correction: None,
        input: None,
    };
    let report = store.meeting_report(n, r, &options).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&report.render("json").unwrap()).unwrap();
    assert_eq!(json["captions"][2]["speaker"]["name"], "임도윤");
    assert_eq!(json["minutes"]["speakers"]["7"], "윤지호 (개발자 · 개발팀)");
    let text = String::from_utf8(report.render("txt").unwrap()).unwrap();
    assert!(
        text.contains("담당 민지")
            && text.contains("발언자 윤지호")
            && text.contains("발언자 임도윤")
    );
    let only = store
        .meeting_report(
            n,
            r,
            &ReportOptions {
                original: false,
                ..options
            },
        )
        .unwrap();
    let md = String::from_utf8(only.render("md").unwrap()).unwrap();
    assert!(md.contains("윤지호") && !md.contains("임도윤"));
    if let Some(dir) = std::env::var_os("MALIMANA_SPEAKER_OUT") {
        for ext in ["txt", "md", "json", "docx", "pdf"] {
            std::fs::write(
                Path::new(&dir).join(format!("example.{ext}")),
                report.render(ext).unwrap(),
            )
            .unwrap();
        }
    }
}

#[test]
fn important_captions_remain_private_and_survive_recovery_backup_and_trash() {
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    assert!(store.mark_live(&live, "meeting", 2, true).is_err());
    store.mark_live(&live, "meeting", 5, true).unwrap();
    store.mark_live(&live, "meeting", 5, true).unwrap();
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    let snapshot =
        || serde_json::to_value(store.live_library_snapshot(n, Some(r)).unwrap()).unwrap();
    let initial = snapshot();
    assert_eq!(store.marked_library(n, r).unwrap(), [5]);
    assert!(store.mark_library(n, r + 1, 7, true).is_err());
    assert!(store.mark_library(n, r, 6, true).is_err());
    store.mark_library(n, r, 7, true).unwrap();
    assert_eq!(store.marked_live("meeting").unwrap(), [5, 7]);
    assert_eq!(initial, snapshot());
    use malimana::transcript_store::CaptionExportFormat;
    let path = dir.path().join("captions.txt");
    for format in [CaptionExportFormat::Txt, CaptionExportFormat::Json] {
        let snapshot = store.live_library_snapshot(n, Some(r)).unwrap();
        let marks = store.marked_library(n, r).unwrap();
        snapshot
            .export_marked_captions(format, &path, None, &marks)
            .unwrap();
        let export = std::fs::read_to_string(&path).unwrap();
        if export.starts_with('{') {
            let json: serde_json::Value = serde_json::from_str(&export).unwrap();
            assert_eq!(json["bookmarks"], serde_json::json!([5, 7]));
        } else {
            assert_eq!(export.matches("★ 중요").count(), 2);
        }
    }
    store.trash_record(n, r).unwrap();
    store.mark_live(&live, "meeting", 5, false).unwrap();
    let copy = TranscriptStore::new(dir.path().join("import.db"));
    copy.import_library(&store.library_backup().unwrap())
        .unwrap();
    let restored = copy.restore_trash(n).unwrap();
    assert_eq!(copy.marked_library(n, restored.revision).unwrap(), [7]);
    let original = store.restore_trash(n).unwrap();
    assert_eq!(store.marked_library(n, original.revision).unwrap(), [7]);
}

#[test]
fn important_captions_export_versioned_highlights() {
    use malimana::transcript_store::ReportOptions;
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    store.mark_library(n, r, 5, true).unwrap();
    let note = store.save_note(n, r, 0, edited_note()).unwrap();
    assert_eq!(
        serde_json::to_value(note).unwrap()["bookmarks"],
        serde_json::json!([5])
    );
    store.mark_library(n, r, 5, false).unwrap();
    store.mark_library(n, r, 7, true).unwrap();
    let options = ReportOptions {
        original: true,
        translation: true,
        minutes: Some(1),
        input: None,
        correction: None,
        refinement: None,
    };
    let report = store.meeting_report(n, r, &options).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&report.render("json").unwrap()).unwrap();
    assert_eq!(json["captions"][2]["important"], true);
    assert_ne!(json["captions"][1]["important"], true);
    let text = String::from_utf8(report.render("txt").unwrap()).unwrap();
    assert!(text.contains("★ 중요 · 웹 출시 보류"));
    assert!(text.contains("★ 중요 · 00:00:03"));
    if let Some(dir) = std::env::var_os("MALIMANA_MARKED_OUT") {
        for ext in ["pdf", "docx", "txt", "json"] {
            std::fs::write(
                Path::new(&dir).join(format!("meeting.{ext}")),
                report.render(ext).unwrap(),
            )
            .unwrap();
        }
    }
}

#[test]
fn finished_caption_summary_only_counts_unresolved_translations_after_stop() {
    let dir = tempfile::tempdir().unwrap();
    let (_, live) = fixture(dir.path());
    assert!(live.finished_summary("meeting").is_err());
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute_batch(
        r#"UPDATE live_sessions SET finished_at=67234,incomplete=1;
      UPDATE live_captions SET translation_error='Temporary error' WHERE sequence IN (1,5);
      UPDATE live_captions SET translation='Resolved' WHERE sequence=1;
      UPDATE live_captions SET translation='   ' WHERE sequence=7;"#,
    )
    .unwrap();
    let result = serde_json::to_value(live.finished_summary("meeting").unwrap()).unwrap();
    assert_eq!(result["duration_ms"], 66000);
    assert_eq!(result["captions"], 3);
    assert_eq!(result["failed"], 1);
    assert_eq!(result["missing"], 1);
    assert_eq!(result["failed_times"], serde_json::json!([2200]));
    assert_eq!(result["missing_times"], serde_json::json!([3400]));
    assert_eq!(result["incomplete"], true);
    assert_eq!(result["bilingual"], true);
    assert!(!result.to_string().contains("출시"));
    db.execute_batch(
        r#"UPDATE live_sessions SET options='{"source":"system","direction":"ko-ko"}';"#,
    )
    .unwrap();
    let result = serde_json::to_value(live.finished_summary("meeting").unwrap()).unwrap();
    assert_eq!(result["bilingual"], false);
    assert_eq!(result["failed_times"], serde_json::json!([]));
    assert_eq!(result["missing_times"], serde_json::json!([]));
    assert_eq!(result["failed"], 0);
    assert_eq!(result["missing"], 0);
    assert!(live.finished_summary("absent").is_err());
}

#[test]
fn finished_caption_quality_links_near_repeats_and_respects_corrections() {
    use malimana::transcript_store::{CaptionChange, EditTarget};
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute_batch(r#"UPDATE live_sessions SET finished_at=90000;
      UPDATE live_captions SET translation='Begin.' WHERE sequence=1;
      UPDATE live_captions SET original='오늘은   출시 계획을 논의합니다!',input='"microphone"',translation_error='번역 중단' WHERE sequence=5;
      UPDATE live_captions SET original='점검표를 공유합니다. 점검표를 공유합니다.' WHERE sequence=7;
      INSERT INTO live_captions(session_id,sequence,input,end_ms,original,translation) VALUES
      ('meeting',20,'"system"',66000,'오늘은 출시 계획을 논의합니다.', 'Begin.'),
      ('meeting',21,'"system"',68000,'네.', 'Yes.'),
      ('meeting',22,'"system"',69000,'네!', 'Yes!');"#).unwrap();
    let summary = serde_json::to_value(live.finished_summary("meeting").unwrap()).unwrap();
    assert_eq!(summary["repeated"], 2);
    let receipt = store.save_live_captions(&live, "meeting").unwrap();
    let target = |base| EditTarget {
        number: receipt.item.number,
        revision: receipt.item.revision,
        base,
    };
    let before =
        serde_json::to_value(store.open_library_live(receipt.item.number).unwrap()).unwrap();
    let (cancel, stop) = tokio::sync::watch::channel(false);
    let flags =
        |base| serde_json::to_value(store.caption_quality(target(base), &stop).unwrap()).unwrap();
    assert_eq!(
        flags(0),
        serde_json::json!([
           {"sequence":5,"gap":"failed","repeated_from":1,"cross_input":true},
           {"sequence":7,"gap":"missing","repeated_from":7}
        ])
    );
    store
        .change_caption(
            target(0),
            5,
            CaptionChange::Edit {
                text: "출시 일정은 다음 주입니다.".into(),
            },
        )
        .unwrap();
    assert!(store.caption_quality(target(0), &stop).is_err());
    assert_eq!(
        flags(1)[0],
        serde_json::json!({"sequence":5,"gap":"failed"})
    );
    store
        .change_caption(
            target(1),
            20,
            CaptionChange::Edit {
                text: "재확인합니다.".into(),
            },
        )
        .unwrap();
    assert_eq!(flags(2).as_array().unwrap().len(), 3);
    assert_eq!(
        flags(2)[2],
        serde_json::json!({"sequence":20,"gap":"missing"})
    );
    cancel.send_replace(true);
    assert!(store
        .caption_quality(target(2), &stop)
        .err()
        .unwrap()
        .contains("중단"));
    assert_eq!(
        serde_json::to_value(store.open_library_live(receipt.item.number).unwrap()).unwrap(),
        before
    );
}

#[tokio::test]
async fn finished_caption_retry_requires_gaps_and_keeps_previous_versions_on_error() {
    use malimana::{live::TranslationGap, transcript_store::EditTarget};
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let receipt = live.recover_to_library(&store, "meeting").unwrap();
    let target = EditTarget {
        number: receipt.item.number,
        revision: receipt.item.revision,
        base: 0,
    };
    let jobs = CaptionJobs::default();
    let core = AppCore::new(None);
    let message = store
        .retry_caption_gaps(
            &core,
            target,
            TranslationGap::Failed,
            "",
            jobs.postprocess("none".into()).unwrap(),
            |_, _| panic!("unexpected progress"),
        )
        .await
        .unwrap_err();
    assert!(message.contains("대상이 없습니다"));
    let job = jobs.postprocess("stop".into()).unwrap();
    jobs.cancel("stop");
    assert!(store
        .retry_caption_gaps(
            &core,
            target,
            TranslationGap::Missing,
            "",
            job,
            |_, _| panic!("canceled")
        )
        .await
        .unwrap_err()
        .contains("중단"));
    assert_eq!(
        store
            .caption_edit_version(target.number, target.revision)
            .unwrap(),
        0
    );
    assert_eq!(
        store
            .caption_quality(target, &tokio::sync::watch::channel(false).1)
            .unwrap()
            .len(),
        3
    );
}

#[tokio::test]
#[ignore = "requires local Qwen 4B"]
async fn retry_failed_translation_only_repairs_the_failed_utterance() {
    use malimana::{
        live::TranslationGap,
        transcript_store::{CaptionChange, EditTarget},
    };
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute_batch(
        "UPDATE live_captions SET translation='Existing translation' WHERE sequence=1;
        UPDATE live_captions SET translation_error='Test failure' WHERE sequence=5;",
    )
    .unwrap();
    let receipt = live.recover_to_library(&store, "meeting").unwrap();
    let n = receipt.item.number;
    let r = receipt.item.revision;
    let target = |base| EditTarget {
        number: n,
        revision: r,
        base,
    };
    let original = || serde_json::to_value(store.open_library_live(n).unwrap()).unwrap();
    let before = original();
    store
        .change_caption(
            target(0),
            5,
            CaptionChange::Edit {
                text: "웹 출시는 다음 주로 연기했습니다.".into(),
            },
        )
        .unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let core = AppCore::new(Some(EngineFiles {
        executable: root.join("engine/llama-server"),
        model: root.join("models/Qwen3.5-4B-Q4_K_M.gguf"),
    }));
    let jobs = CaptionJobs::default();
    let saved = store
        .retry_caption_gaps(
            &core,
            target(1),
            TranslationGap::Failed,
            "",
            jobs.postprocess("failed".into()).unwrap(),
            |_, total| assert_eq!(total, 1),
        )
        .await
        .unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].sequence, 5);
    assert!(saved[0]
        .translation
        .as_deref()
        .is_some_and(|s| s.chars().any(|c| c.is_ascii_alphabetic())));
    assert_eq!(
        saved[0].text.as_deref(),
        Some("웹 출시는 다음 주로 연기했습니다.")
    );
    assert_eq!(store.caption_history(n, r, 5, None).unwrap().len(), 2);
    assert!(store.caption_history(n, r, 1, None).unwrap().is_empty());
    assert!(store.caption_history(n, r, 7, None).unwrap().is_empty());
    let remaining = store
        .caption_quality(target(2), &tokio::sync::watch::channel(false).1)
        .unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].sequence, 7);
    assert_eq!(original(), before);
    store
        .change_caption(target(2), 5, CaptionChange::Restore { version: 0 })
        .unwrap();
    assert_eq!(
        store
            .caption_quality(target(3), &tokio::sync::watch::channel(false).1)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(original(), before);
}

#[test]
fn caption_accuracy_distinguishes_cross_input_echoes_from_repeated_speech() {
    use malimana::transcript_store::EditTarget;
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute_batch(r#"UPDATE live_sessions SET finished_at=70000,options='{"source":"both","direction":"ko-ko"}';
    UPDATE live_captions SET original='이번 주까지 제출합니다.';
    UPDATE live_captions SET input='"microphone"' WHERE sequence=5;
    INSERT INTO live_captions(session_id,sequence,input,end_ms,original) VALUES
      ('meeting',10,'"system"',8200,'이번 주까지 제출합니다!'),
      ('meeting',11,'"system"',9000,'비용은 $28입니다.'),
      ('meeting',12,'"microphone"',9300,'비용은 €28입니다.'),
      ('meeting',13,'"system"',9900,'성장률은 -3%입니다.'),
      ('meeting',14,'"microphone"',10300,'성장률은 3%입니다.'),
      ('meeting',15,'"system"',13000,'내일 12:30에 다시 만납니다.'),
      ('meeting',16,'"microphone"',13400,'내일 1230에 다시 만납니다.');"#).unwrap();
    let receipt = store.save_live_captions(&live, "meeting").unwrap();
    let target = EditTarget {
        number: receipt.item.number,
        revision: receipt.item.revision,
        base: 0,
    };
    let flags = serde_json::to_value(
        store
            .caption_quality(target, &tokio::sync::watch::channel(false).1)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        flags,
        serde_json::json!([
            {"sequence":5,"repeated_from":1,"cross_input":true},
            {"sequence":7,"repeated_from":5},
            {"sequence":10,"repeated_from":7},
            {"sequence":11,"money":true},
            {"sequence":12,"money":true}
        ])
    );
    let summary = serde_json::to_value(live.finished_summary("meeting").unwrap()).unwrap();
    assert_eq!(summary["captions"], 10);
    assert_eq!(summary["repeated"], 3);
    assert_eq!(summary["cross_input"], 1);
}

#[test]
fn caption_accuracy_glossary_choice_is_private_and_survives_rename_trash_and_backup() {
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    assert!(store
        .remember_live_glossary(&live, "absent", "lex1")
        .is_err());
    store
        .remember_live_glossary(&live, "meeting", "lex1")
        .unwrap();
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    assert_eq!(
        store.meeting_glossary(n, r).unwrap().as_deref(),
        Some("lex1")
    );
    let original = serde_json::to_value(store.open_library_live(n).unwrap()).unwrap();
    assert!(store
        .set_meeting_glossary(n, r, Some("with\ninvalid"))
        .is_err());
    store.set_meeting_glossary(n, r, Some("")).unwrap();
    assert_eq!(store.meeting_glossary(n, r).unwrap().as_deref(), Some(""));
    store.set_meeting_glossary(n, r, None).unwrap();
    assert_eq!(store.meeting_glossary(n, r).unwrap(), None);
    store.set_meeting_glossary(n, r, Some("team-x2")).unwrap();
    let renamed = store.rename_live_library_item(n, "다음 주 회의").unwrap();
    assert!(store.set_meeting_glossary(n, r, Some("stale")).is_err());
    let shared = serde_json::to_value(
        store
            .live_library_snapshot(n, Some(renamed.revision))
            .unwrap(),
    )
    .unwrap();
    assert!(!shared.to_string().contains("team-x2"));
    assert_eq!(original, shared["session"]);
    store.trash_record(n, renamed.revision).unwrap();
    let copy = TranscriptStore::new(dir.path().join("copy.sqlite3"));
    copy.import_library(&store.library_backup().unwrap())
        .unwrap();
    let restored = copy.restore_trash(n).unwrap();
    assert_eq!(
        copy.meeting_glossary(n, restored.revision)
            .unwrap()
            .as_deref(),
        Some("team-x2")
    );
}

#[test]
fn caption_accuracy_suggests_repeated_edits_not_revisions_or_trashed_records() {
    use malimana::transcript_store::{CaptionChange, EditTarget};
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute_batch(
        r#"UPDATE live_sessions SET finished_at=10000;
    UPDATE live_captions SET original='에코라가 발표합니다.' WHERE sequence=1;
    UPDATE live_captions SET original='에코라를 소개합니다.' WHERE sequence=5;
    INSERT INTO live_sessions(id,created_at,finished_at,options) VALUES
      ('prior',12000,14000,'{"source":"system","direction":"ko-en"}');
    INSERT INTO live_captions(session_id,sequence,input,end_ms,original)
      VALUES('prior',9,'"system"',1000,'에코라는 협력사입니다.');"#,
    )
    .unwrap();
    let a = store.save_live_captions(&live, "meeting").unwrap().item;
    let b = store.save_live_captions(&live, "prior").unwrap().item;
    let target = |base| EditTarget {
        number: a.number,
        revision: a.revision,
        base,
    };
    let edit = |text: &str| CaptionChange::Edit { text: text.into() };
    let (cancel, stop) = tokio::sync::watch::channel(false);
    let list =
        |base| serde_json::to_value(store.term_suggestions(target(base), &stop).unwrap()).unwrap();
    store
        .change_caption(target(0), 1, edit("에코랩이 발표합니다."))
        .unwrap();
    store
        .change_caption(target(1), 1, CaptionChange::Restore { version: 1 })
        .unwrap();
    assert_eq!(list(2), serde_json::json!([]));
    let prior = EditTarget {
        number: b.number,
        revision: b.revision,
        base: 0,
    };
    store
        .change_caption(prior, 9, edit("에코랩은 협력사입니다."))
        .unwrap();
    let suggestions = list(2);
    assert_eq!(suggestions[0]["phrase"], "에코라");
    assert_eq!(suggestions[0]["replacement"], "에코랩");
    assert_eq!(suggestions[0]["count"], 2);
    assert_eq!(suggestions[0]["sequence"], 1);
    assert!(!suggestions.to_string().contains("협력사"));
    store.trash_record(b.number, b.revision).unwrap();
    assert_eq!(list(2), serde_json::json!([]));
    store
        .change_caption(target(2), 5, edit("에코랩을 소개합니다."))
        .unwrap();
    assert_eq!(list(3)[0]["count"], 2);
    store
        .change_caption(target(3), 5, CaptionChange::Restore { version: 0 })
        .unwrap();
    assert_eq!(list(4), serde_json::json!([]));
    assert!(store.term_suggestions(target(3), &stop).is_err());
    cancel.send_replace(true);
    assert!(store.term_suggestions(target(4), &stop).is_err());
}

#[test]
fn caption_accuracy_review_combines_a_meetings_verifiable_mismatches() {
    use malimana::transcript_store::EditTarget;
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    db.execute_batch("UPDATE live_sessions SET finished_at=30000;
       UPDATE live_captions SET original='이서연이 에코랩에 3월 12일 오후 2시에 300만 원을 지급했습니다.',
           translation='Mira did not pay Eco Group 30 million won on March 13 at 3 PM.' WHERE sequence=1;
       UPDATE live_captions SET original='금액은 250만 원입니다.',translation='The amount is KRW 2,500,000.' WHERE sequence=5;
       UPDATE live_captions SET original='주식회사 한빛이 SDK를 배포합니다.',translation='Hanbit Inc. will distribute the API.' WHERE sequence=7;").unwrap();
    let item = store.save_live_captions(&live, "meeting").unwrap().item;
    let before = serde_json::to_value(store.open_library_live(item.number).unwrap()).unwrap();
    let alerts = store
        .check_captions(
            EditTarget {
                number: item.number,
                revision: item.revision,
                base: 0,
            },
            "이서연 | Seoyeon Lee\n에코랩 | Echo Labs",
            &tokio::sync::watch::channel(false).1,
        )
        .unwrap();
    assert_eq!(alerts.len(), 2);
    assert_eq!(alerts[0].sequence, 1);
    for fact in [
        "Seoyeon Lee",
        "Echo Labs",
        "날짜",
        "시각",
        "금액",
        "지급 여부",
    ] {
        assert!(
            alerts[0].reason.contains(fact),
            "missing {fact} in {}",
            alerts[0].reason
        );
    }
    assert_eq!(alerts[1].sequence, 7);
    assert!(alerts[1].reason.contains("회사") && alerts[1].reason.contains("SDK"));
    assert_eq!(
        serde_json::to_value(store.open_library_live(item.number).unwrap()).unwrap(),
        before
    );
}

#[test]
fn caption_accuracy_new_glossary_check_replaces_old_warnings_but_preserves_history() {
    use malimana::transcript_store::EditTarget;
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let target = EditTarget {
        number: item.number,
        revision: item.revision,
        base: 1,
    };
    let db = rusqlite::Connection::open(dir.path().join("store.sqlite3")).unwrap();
    let data = serde_json::json!({"sequence":1,"version":1,"created_at":9999,"text":null,"translation":"We will discuss the release plan today.","origin":"local","warning":"등록 용어 확인 · Launch Roadmap"});
    db.execute(
        "INSERT INTO caption_edits(number,sequence,version,data) VALUES(?1,1,1,?2)",
        rusqlite::params![item.number, data.to_string()],
    )
    .unwrap();
    let stop = tokio::sync::watch::channel(false).1;
    let rechecked = store
        .check_captions(target, "출시 계획 | release plan", &stop)
        .unwrap();
    assert!(rechecked.iter().all(|i| i.sequence != 1));
    assert!(store
        .caption_history(item.number, item.revision, 1, None)
        .unwrap()[0]
        .warning
        .as_ref()
        .unwrap()
        .contains("Launch Roadmap"));
}

fn printed_xml(report: &malimana::transcript_store::MeetingReport) -> String {
    docx_xml(&report.render("docx").unwrap())
}

fn docx_xml(bytes: &[u8]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("minutes.docx");
    std::fs::write(&file, bytes).unwrap();
    let xml = std::process::Command::new("unzip")
        .arg("-p")
        .arg(file)
        .arg("word/document.xml")
        .output()
        .unwrap();
    assert!(xml.status.success());
    String::from_utf8(xml.stdout).unwrap()
}

#[test]
fn printed_minutes_show_a_task_table_with_snapshot_evidence_without_caption_text() {
    use malimana::transcript_store::ReportOptions;
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    let mut draft = edited_note();
    draft.entries[1].related_sequences = vec![5];
    draft.entries[1].text = "점검표 <API> & 확인".into();
    store.save_imported_note(n, r, 0, draft, None).unwrap();
    let report = store
        .meeting_report(
            n,
            r,
            &ReportOptions {
                original: false,
                translation: false,
                minutes: Some(1),
                correction: None,
                refinement: None,
                input: None,
            },
        )
        .unwrap();
    let xml = printed_xml(&report);
    assert!(xml.contains("<w:tbl>") && xml.contains("후속 작업"));
    assert!(xml.contains("결정 1건") && xml.contains("후속 작업 1건"));
    assert!(xml.find("할 일").unwrap() < xml.find("담당자").unwrap());
    assert!(xml.find("담당자").unwrap() < xml.find("기한 또는 시점").unwrap());
    assert!(xml.contains(r#"<w:vAlign w:val="top"/>"#));
    assert!(xml.contains("<w:tcBorders>"));
    let row = xml
        .split("<w:tr>")
        .find(|row| row.contains("점검표 &lt;API&gt; &amp; 확인"))
        .unwrap();
    for s in ["금요일", "민지", "00:00:03", "발언 7, 5"] {
        assert!(row.contains(s), "{s}");
    }
    assert_eq!(xml.matches("웹 출시 보류").count(), 1);
    assert!(!xml.contains("오늘은 출시 계획") && !xml.contains("점검표를 작성합니다"));
    assert!(!String::from_utf8(report.render("json").unwrap())
        .unwrap()
        .contains("00:00:03"));
}

#[test]
fn printed_minutes_let_multiline_tasks_continue_on_the_next_word_page() {
    use malimana::transcript_store::ReportOptions;
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    let mut note = edited_note();
    note.entries[1].text = "점검 항목\n".repeat(42) + "완료 표식";
    note.entries.push(
        serde_json::from_value(serde_json::json!(
            {"kind":"open","sequence":5,"text":"배포 일정은"}
        ))
        .unwrap(),
    );
    store.save_note(n, r, 0, note).unwrap();
    let report = store
        .meeting_report(
            n,
            r,
            &ReportOptions {
                original: false,
                translation: false,
                minutes: Some(1),
                correction: None,
                refinement: None,
                input: None,
            },
        )
        .unwrap();
    let xml = printed_xml(&report);
    let task = xml
        .split("<w:tr>")
        .find(|s| s.contains("완료 표식"))
        .unwrap();
    assert_eq!(task.matches("점검 항목").count(), 42);
    assert!(xml.contains("배포 일정은") && !xml.contains("미결 1건"));
    assert!(xml.matches("<w:tblHeader/>").count() >= 3);
    assert!(!task.contains("<w:cantSplit/>"));
    assert!(xml.contains("<w:tblHeader/>"));
}

#[cfg(target_os = "macos")]
#[test]
fn print_chart_compares_related_measurements_and_preserves_source_values() {
    use malimana::transcript_store::ReportOptions;
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    let mut note = edited_note();
    let render = |edition| {
        store
            .meeting_report(
                n,
                r,
                &ReportOptions {
                    minutes: Some(edition),
                    original: false,
                    translation: false,
                    correction: None,
                    refinement: None,
                    input: None,
                },
            )
            .unwrap()
    };
    note.entries = ["실측 평균 응답 시간 12.5ms", "실측 95백분위 응답 시간 32ms"]
        .into_iter()
        .zip([1, 5])
        .map(|(text, sequence)| {
            serde_json::from_value(serde_json::json!({
                "kind":"summary", "text":text, "sequence":sequence
            }))
            .unwrap()
        })
        .collect();
    store.save_note(n, r, 0, note.clone()).unwrap();
    let report = render(1);
    let xml = printed_xml(&report);
    assert_eq!(xml.matches("<w:drawing>").count(), 1);
    let plain = docx_xml(&report.render_with_charts("docx", false).unwrap());
    assert!(!plain.contains("<w:drawing>"));
    assert!(plain.contains(">12.5ms</w:t>") && plain.contains(">32ms</w:t>"));
    assert!(xml.contains(">12.5ms</w:t>") && xml.contains(">32ms</w:t>"));
    assert!(xml.contains("발언 1") && xml.contains("발언 5"));
    assert!(report.render("pdf").unwrap().starts_with(b"%PDF"));
    for (i, value) in [
        "실측 95백분위 응답 시간 32초",
        "실측 예상 응답 시간 32ms",
        "실측 디스크 대기 시간 32ms",
        "실측 평균 응답 시간 42ms",
        "실측 평균 응답 시간 12.5ms",
        "응답 시간 목표는 32ms 이하",
    ]
    .iter()
    .enumerate()
    {
        note.entries[1].text = value.to_string();
        let base = i as i64 + 1;
        store.save_note(n, r, base, note.clone()).unwrap();
        assert!(
            !printed_xml(&render(base + 1)).contains("<w:drawing>"),
            "{value}"
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn print_chart_cites_both_observations_even_when_they_share_a_summary() {
    use malimana::transcript_store::ReportOptions;
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    for (base, (kind, section)) in [
        ("meeting", None),
        ("education", Some("result")),
        ("lecture", Some("case")),
    ]
    .into_iter()
    .enumerate()
    {
        let note = serde_json::from_value(serde_json::json!({
            "document_type":kind,"title":"검색 성능", "attendees":"", "date":"",
            "entries":[{"kind":"summary","section":section,"text":"응답 시간 비교 결과는 기존 320ms, 개선 200ms이다.",
                        "sequence":5,"related_sequences":[1]}]
        })).unwrap();
        let saved = store
            .save_imported_note(item.number, item.revision, base as i64, note, None)
            .unwrap();
        let report = store
            .meeting_report(
                item.number,
                item.revision,
                &ReportOptions {
                    minutes: Some(saved.edition),
                    original: false,
                    translation: false,
                    correction: None,
                    refinement: None,
                    input: None,
                },
            )
            .unwrap();
        let xml = printed_xml(&report);
        let graphic = xml
            .split_once("<w:drawing>")
            .unwrap()
            .1
            .split_once("</w:drawing>")
            .unwrap()
            .0;
        assert!(graphic.contains("발언 5, 1"), "{kind}: {graphic}");
        assert!(graphic.contains("320ms") && graphic.contains("200ms"));
        assert!(
            !docx_xml(&report.render_with_charts("docx", false).unwrap()).contains("<w:drawing>")
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn print_chart_distinguishes_observed_counts_and_verified_durations_from_hypotheses() {
    use malimana::transcript_store::ReportOptions;
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    let examples=[
        ("lecture","case","전체 1시간 30분이 걸렸다. 준비 10분, 처리 20분은 서로 겹치지 않았다.",None),
        ("education","result","처리 시간 비교 결과는 기존 1분 20초, 개선 40초이다.",None),
        ("education","result","처리 시간 비교 결과는 기존 8초 또는 12초, 개선 10초이다.",None),
        ("education","result","통과 기준 비교 결과는 기존 12초, 개선 8초이다.",None),
        ("education","result","처리 시간을 비교한 결과는 하한 8초, 상한 12초였다.",None),
        ("education","result","같은 조건에서 처리 시간 비교 결과는 기존 12초, 개선 8초이다.",Some("8초")),
        ("education","result","처리 시간 비교 결과는 최소 8초, 최대 12초이다.",None),
        ("lecture","case","전체 50분이 걸렸다. 준비 8분, 처리 12분, 승인 30분은 서로 겹치지 않았다. 이 배분은 가설이다.",None),
        ("lecture","case","전체 50분이 걸렸다. 준비 8분, 처리 12분, 승인 30분은 서로 겹치지 않았다. 검증되지 않았다.",None),
        ("education","result","처리 시간 비교 결과는 기존 8초, 미측정 12초이다.",None),
        ("education","result","수강생들이 같은 실습 데이터에서 동일한 질의의 처리 시간을 비교한 결과는 인덱스 적용 전 14초, 적용 후 6초이다.",Some("6초")),
        ("education","result","동일한 시험 데이터에서 실측 평균 응답 시간 비교 결과는 변경 전 320ms, 변경 후 200ms이다.",Some("200ms")),
        ("lecture","case","같은 데이터와 장비에서 복구 시간 비교 결과는 첫 번째 방식 18분, 두 번째 방식 9분이었다.",Some("9분")),
        ("lecture","case","복구 시간 비교 결과는 첫 방식 18분, 두 번째 방식 9분이 아니었다.",None),
        ("education","result","처리 시간을 비교한 결과는 기존 12초, 개선 약 8초였다.",None),
        ("education","result","처리 시간 비교 결과는 기존 12초, 목표 8초였다.",None),
        ("education","result","처리 시간 비교 결과는 1차 8초, 2차 5초이다.",Some("5초")),
        ("education","result","지수는 COUNT(*)로 3건, 주문 번호를 세면 0건이다. 이 수치는 틀렸다.",None),
        ("lecture","case","전체 50분이 걸렸다. 준비 8분, 처리 12분, 승인 30분은 서로 겹치지 않았다. 이 기록은 부정확하다.",None),
        ("education","result","처리 시간 비교 결과는 A 8초, B 8초이다.",None),
        ("education","result","처리 시간 비교 결과는 A 8초, A 3초이다.",None),
        ("education","result","처리 시간 비교 결과는 A 8초, B 3초이다. 결과를 철회한다.",None),
        ("education","result","처리 시간 비교 결과는 A 8초, B 3초이다. 단위가 틀렸다.",None),
        ("education","result","지수는 COUNT(*)로 3건, 주문 번호를 세면 0건이다. 최종 수치가 예상과 일치하는지 확인한다.",Some("3건")),
        ("education","result","처리 시간 비교 결과는 기존 12초, 개선 8초이다.",Some("8초")),
        ("education","result","처리 시간 비교 결과는 기존 12초, 개선 8분이다.",None),
        ("lecture","case","코드 변경 승인부터 반영까지 60분이 걸렸다. 빌드 6분, 테스트 12분, 승인 42분은 서로 겹치지 않았다.",Some("60분")),
        ("education","result","지수는 COUNT(*)로 3건, 주문 번호를 세면 0건이다. 이 값은 예상치다.",None),
        ("education","practice","지수는 COUNT(*)로 3건, 주문 번호를 세면 0건이다.",None),
        ("lecture","case","전체 50분이 걸렸다. 준비 8분, 처리 12분, 승인 30분은 서로 겹치지 않았다.",Some("50분")),
        ("lecture","case","전체 70분이 걸렸다. 준비 8분, 처리 12분, 승인 30분은 서로 겹치지 않았다.",None),
        ("lecture","case","전체 50분이 걸렸다. 준비 8분, 처리 12초, 승인 30분은 서로 겹치지 않았다.",None),
        ("lecture","case","전체 50분이 걸렸다. 준비 8분, 처리 12분, 승인 30분이 겹쳤다.",None),
        ("lecture","case","전체 50분이 걸렸다. 준비 8분, 처리 12분, 승인 30분은 서로 겹치지 않았다. 가정한 값이다.",None),
    ];
    for (base, (kind, section, body, expected)) in examples.into_iter().enumerate() {
        let note = serde_json::from_value(serde_json::json!({
            "document_type":kind,"title":"처리 과정", "attendees":"", "date":"",
            "entries":[{"kind":"summary","section":section,"text":body,"sequence":1}]
        }))
        .unwrap();
        let saved = store.save_note(n, r, base as i64, note).unwrap();
        let report = store
            .meeting_report(
                n,
                r,
                &ReportOptions {
                    minutes: Some(saved.edition),
                    original: false,
                    translation: false,
                    correction: None,
                    refinement: None,
                    input: None,
                },
            )
            .unwrap();
        let xml = printed_xml(&report);
        assert_eq!(
            xml.matches("<w:drawing>").count(),
            usize::from(expected.is_some()),
            "{body}"
        );
        if let Some(amount) = expected {
            let graph = xml
                .split_once("<w:drawing>")
                .unwrap()
                .1
                .split_once("</w:drawing>")
                .unwrap()
                .0;
            assert!(graph.contains(amount) && graph.contains("발언 1"));
        }
        assert!(xml.contains(body));
    }
}

#[test]
fn printed_minutes_separate_explicit_measurements_from_limits_and_keep_unassigned_work() {
    use malimana::transcript_store::ReportOptions;
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    let mut draft = edited_note();
    draft.entries[1].owner.clear();
    draft.entries[1].due.clear();
    for s in [
        "실측 응답 시간 320ms",
        "응답 시간 기준은 300ms 이하다.",
        "실측 오류율 0.5%",
        "실측 응답 시간 312ms, 목표 300ms",
        "실측 예상 복구 시간 10분",
        "실측 통과 기준 300ms",
        "실측 응답 시간 100ms ~ 300ms",
        "실측 목표 지연 시간 299ms",
        "실측 오류율 약 3%",
    ] {
        draft.entries.push(
            serde_json::from_value(serde_json::json!({"kind":"summary","text":s,"sequence":1}))
                .unwrap(),
        );
    }
    store.save_note(n, r, 0, draft).unwrap();
    let report = store
        .meeting_report(
            n,
            r,
            &ReportOptions {
                original: false,
                translation: false,
                minutes: Some(1),
                correction: None,
                refinement: None,
                input: None,
            },
        )
        .unwrap();
    let xml = printed_xml(&report);
    let metrics = xml
        .split_once("주요 실측값")
        .unwrap()
        .1
        .split_once("</w:tbl>")
        .unwrap()
        .0;
    assert!(metrics.contains("320ms") && metrics.contains("0.5%") && !metrics.contains("300ms"));
    assert_eq!(xml.matches("320ms").count(), 1);
    for s in [
        "실측 응답 시간 312ms, 목표 300ms",
        "실측 예상 복구 시간 10분",
        "실측 통과 기준 300ms",
        "실측 응답 시간 100ms ~ 300ms",
        "실측 목표 지연 시간 299ms",
        "실측 오류율 약 3%",
    ] {
        assert!(xml.contains(s), "{s}");
    }
    assert!(
        xml.contains("응답 시간 기준은 300ms 이하다.")
            && xml.contains("미지정")
            && xml.contains("미정")
    );
}

#[test]
fn document_type_follows_each_edition_through_restore_backup_and_export() {
    use malimana::transcript_store::ReportOptions;
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    let make = |kind: &str, section: &str| {
        serde_json::from_value(serde_json::json!({
        "title":"검색 API", "date":"2026-12-13", "attendees":"", "document_type":kind,
        "entries":[{"kind":"summary","section":section,"sequence":5,"related_sequences":[1],"text":"응답 시간을 확인한다."}]
    })).unwrap()
    };
    let listed = |db: &TranscriptStore| {
        let rows = db.find_records("", None, &Default::default()).unwrap();
        assert_eq!(rows.len(), 1);
        let row = serde_json::json!(&rows[0]);
        assert!(row.get("entries").is_none() && row.get("body").is_none());
        row["document"].clone()
    };
    let document =
        |kind: &str, edition: i64| serde_json::json!({"document_type":kind,"edition":edition});
    assert!(listed(&store).is_null());
    store.save_note(n, r, 0, edited_note()).unwrap();
    assert_eq!(listed(&store), document("meeting", 1));
    store
        .save_imported_note(n, r, 1, make("education", "goal"), None)
        .unwrap();
    assert_eq!(listed(&store), document("education", 2));
    store.save_note(n, r, 2, make("lecture", "thesis")).unwrap();
    assert_eq!(listed(&store), document("lecture", 3));
    store.restore_note(n, r, 3, 2).unwrap();
    assert_eq!(listed(&store), document("education", 4));
    let copy = TranscriptStore::new(dir.path().join("restored.sqlite3"));
    copy.import_library(&store.library_backup().unwrap())
        .unwrap();
    assert_eq!(listed(&copy), document("education", 4));
    for (edition, suffix, kind) in [
        (1, "회의록", "meeting"),
        (2, "교육노트", "education"),
        (3, "강연노트", "lecture"),
        (4, "교육노트", "education"),
    ] {
        let opts = ReportOptions {
            minutes: Some(edition),
            original: false,
            translation: false,
            refinement: None,
            correction: None,
            input: None,
        };
        let name = copy.export_stem(1, r, &opts).unwrap();
        assert!(
            name.ends_with(&format!("_{suffix}_v{edition:02}")),
            "{name}"
        );
        let report = copy.meeting_report(1, r, &opts).unwrap();
        let json: serde_json::Value =
            serde_json::from_slice(&report.render("json").unwrap()).unwrap();
        assert_eq!(
            json["minutes"]["body"]["document_type"]
                .as_str()
                .unwrap_or("meeting"),
            kind
        );
        if edition > 1 {
            assert_eq!(
                json["minutes"]["body"]["entries"][0]["related_sequences"],
                serde_json::json!([1])
            );
            assert_eq!(
                json["minutes"]["body"]["entries"][0]["section"],
                if edition == 3 { "thesis" } else { "goal" }
            );
        }
    }
}

#[test]
fn document_type_uses_the_selected_template_and_keeps_all_evidence() {
    use malimana::transcript_store::{NoteBody, ReportOptions};
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    for (base, kind, section, name, label) in [
        (0, "education", "goal", "교육 노트", "학습 목표"),
        (1, "lecture", "thesis", "강연 노트", "핵심 주장"),
    ] {
        let mut raw = serde_json::json!({"document_type":kind,"title":"검색 API","date":"2026-12-13","attendees":"", "entries":[
            {"kind":"summary","section":section,"text":"요청 단계를 구분한다.","sequence":1},
            {"kind":"summary","section":"qa","text":"어떤 조건인가요?","sequence":7,"related_sequences":[5]}]});
        let topic = if base == 0 { "practice" } else { "case" };
        raw["entries"].as_array_mut().unwrap().extend([
            serde_json::json!({"kind":"summary","section":topic,"text":"먼저 원문을 확인한다.","sequence":1}),
            serde_json::json!({"kind":"summary","section":topic,"text":"결과를 확인한다.","sequence":5}),
            serde_json::json!({"kind":"summary","section":"qa","text":"테스트 조건은? 검증 서버만 사용한다.","sequence":7}),
        ]);
        if base == 0 {
            raw["entries"].as_array_mut().unwrap().push(serde_json::json!({"kind":"action","text":"실습 결과 제출","owner":"수강생","due":"금요일","sequence":7}));
        }
        let edition = store
            .save_imported_note(
                n,
                r,
                base,
                serde_json::from_value::<NoteBody>(raw.clone()).unwrap(),
                None,
            )
            .unwrap()
            .edition;
        raw["entries"][0]["section"] = serde_json::json!(if base == 0 { "thesis" } else { "goal" });
        assert!(store
            .save_note(n, r, edition, serde_json::from_value(raw).unwrap())
            .is_err());
        let o = ReportOptions {
            minutes: Some(edition),
            original: false,
            translation: false,
            refinement: None,
            correction: None,
            input: None,
        };
        let report = store.meeting_report(n, r, &o).unwrap();
        let xml = printed_xml(&report);
        let md = String::from_utf8(report.render("md").unwrap()).unwrap();
        for output in [&xml, &md] {
            for s in [
                name,
                label,
                "질의응답",
                "어떤 조건인가요?",
                "요청 단계를 구분한다.",
            ] {
                assert!(output.contains(s), "{s}");
            }
            assert_eq!(output.matches("어떤 조건인가요?").count(), 1);
            assert!(!output.contains("회의록 버전"));
        }
        assert!(xml.contains("00:00:03") && xml.contains("발언 7, 5"));
        assert!(xml.contains(if base == 0 { "실습 2" } else { "사례 2" }));
        assert!(
            xml.contains("테스트 조건은?</w:t>") && xml.contains(">검증 서버만 사용한다.</w:t>")
        );
        let tables: Vec<_> = xml.split("<w:tbl>").skip(1).collect();
        assert!(tables.len() >= 3);
        assert!(tables
            .iter()
            .all(|t| t.matches("<w:tblHeader/>").count() <= 1));
        assert!(xml.matches("<w:tblHeader/>").count() >= 2);
        if base == 0 {
            assert!(xml.contains("복습 과제") && xml.contains("수강생"));
        } else {
            assert!(!xml.contains("후속 작업"));
        }
        #[cfg(target_os = "macos")]
        assert!(report.render("pdf").unwrap().starts_with(b"%PDF"));
    }
}

#[test]
fn document_type_preserves_context_review_and_its_additional_sources() {
    use malimana::transcript_store::NoteView;
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    for (base, kind) in [(0, "education"), (1, "lecture")] {
        let body=serde_json::from_value(serde_json::json!({"title":"서비스 성능","date":"","attendees":"","document_type":kind,
            "entries":[{"kind":"summary","section":"qa","text":"원인은","sequence":7,"related_sequences":[1]},
            {"kind":"open","sequence":5,"text":"검토하기로"}]})).unwrap();
        let saved = store
            .save_note(item.number, item.revision, base, body)
            .unwrap();
        let view = serde_json::to_value(NoteView::from(saved)).unwrap();
        assert_eq!(view["outline"]["context"], serde_json::json!([1, 5, 7]));
        assert_eq!(view["outline"]["sections"][0]["title"], "질의응답");
    }
}

fn review_sample(
    path: &Path,
    texts: &[&str],
) -> (TranscriptStore, malimana::transcript_store::EditTarget) {
    use malimana::transcript_store::EditTarget;
    let (store, history) = fixture(path);
    let db = rusqlite::Connection::open(path.join("live.sqlite3")).unwrap();
    db.execute_batch("UPDATE live_sessions SET options=replace(options,'ko-en','ko-ko'); DELETE FROM live_captions;").unwrap();
    for (i, t) in texts.iter().enumerate() {
        db.execute(r#"INSERT INTO live_captions(session_id,sequence,input,end_ms,original) VALUES ('meeting',?1,'"system"',?2,?3)"#,
            rusqlite::params![i*3,i*5000,t]).unwrap();
    }
    let item = history.recover_to_library(&store, "meeting").unwrap().item;
    (
        store,
        EditTarget {
            number: item.number,
            revision: item.revision,
            base: 0,
        },
    )
}

#[test]
fn technical_review_exposes_split_milliseconds_without_converting_length_or_volume() {
    let dir = tempfile::tempdir().unwrap();
    let (store, t) = review_sample(
        dir.path(),
        &[
            "응답 시간은 320mm 초였습니다.",
            "평균 응답 시간은 140mm초였습니다.",
            "95백분위 응답 시간은 300mm 이하를 목표로 합니다.",
            "두께 320mm, 물 40mL, 이동 속도 2mm/s, 응답 시간은 320ms입니다.",
            "지연 시간은 20mm/s입니다.",
            "너비가 10mm 초과입니다.",
            "지난 측정값은 320mm 초였습니다.",
        ],
    );
    let (_, stop) = tokio::sync::watch::channel(false);
    let rows = store.technical_review(t, &stop).unwrap().lines;
    let line = |s| rows.iter().find(|r| r.sequence == s).unwrap();
    assert_eq!(
        line(0).suggestion.as_deref(),
        Some("응답 시간은 320ms였습니다.")
    );
    assert_eq!(line(0).tokens, ["320mm 초"]);
    assert_eq!(
        line(3).suggestion.as_deref(),
        Some("평균 응답 시간은 140ms였습니다.")
    );
    assert_eq!(
        line(6).suggestion.as_deref(),
        Some("95백분위 응답 시간은 300ms 이하를 목표로 합니다.")
    );
    assert!(line(6).warnings.iter().any(|msg| msg.contains("mm")));
    for seq in [9, 12, 15] {
        assert!(rows
            .iter()
            .filter(|r| r.sequence == seq)
            .all(|r| r.suggestion.is_none() && r.warnings.is_empty()));
    }
    assert!(line(18).suggestion.is_none() && !line(18).warnings.is_empty());
    assert_eq!(store.caption_edit_version(t.number, t.revision).unwrap(), 0);
}

fn checked_pairs(
    store: &TranscriptStore,
    t: malimana::transcript_store::EditTarget,
) -> Vec<serde_json::Value> {
    let (_, stop) = tokio::sync::watch::channel(false);
    let review = serde_json::to_value(store.technical_review(t, &stop).unwrap()).unwrap();
    review["comparisons"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}
#[test]
fn technical_review_compares_spoken_counts_in_the_latest_edition_and_never_edits_them() {
    use malimana::transcript_store::CaptionChange;
    let dir = tempfile::tempdir().unwrap();
    let (store, t) = review_sample(
        dir.path(),
        &[
            "민호는 열 건입니다.",
            "하린은 두 건입니다.",
            "민호의 주문은 0건입니다.",
            "하린의 주문은 2건입니다.",
            "민호의 주문은 20건이 목표입니다.",
            "민호는 5명입니다.",
            "민호의 주문은 1건으로 변경했습니다.",
            "민호의 반품은 3건입니다.",
            "민호의 주문은 0.5건입니다.",
        ],
    );
    let before = store.library_backup().unwrap();
    let pairs = checked_pairs(&store, t);
    let pair = pairs
        .iter()
        .find(|p| p["left"]["sequence"] == 0 && p["right"]["sequence"] == 6)
        .expect("10 vs 0");
    assert_eq!(pair["kind"], "count");
    assert!(pair["left"]["text"].as_str().unwrap().contains("열 건"));
    assert!(!pairs
        .iter()
        .any(|p| p["right"]["sequence"].as_u64().unwrap() >= 9));
    assert_eq!(store.library_backup().unwrap(), before);
    let v = store
        .change_caption(
            t,
            0,
            CaptionChange::Edit {
                text: "민호의 주문은 영 건입니다.".into(),
            },
        )
        .unwrap();
    let (_, stop) = tokio::sync::watch::channel(false);
    assert!(store.technical_review(t, &stop).is_err());
    let mut next = t;
    next.base = v.version;
    assert!(checked_pairs(&store, next).is_empty());
}

#[test]
fn technical_review_links_similar_korean_names_and_counts_without_proposing_identities() {
    let dir = tempfile::tempdir().unwrap();
    let (store, t) = review_sample(
        dir.path(),
        &[
            "아리는 두 건이고 윈호는 열 건입니다.",
            "하리는 2건, 민호는 0건, 전체 회원은 두 명입니다.",
            "할인의 주문은 2건이고 민호의 주문은 0건입니다.",
            "하린의 주문은 2건입니다.",
            "김민지 팀장이 정리합니다.",
            "김민진 팀장에게 확인했습니다.",
            "이도윤 매니저가 공유합니다.",
            "오늘은 할인 행사입니다.",
            "민수는 두 건입니다.",
        ],
    );
    let pairs = checked_pairs(&store, t);
    let has = |a: u64, b: u64, k: &str| {
        pairs
            .iter()
            .any(|v| v["kind"] == k && v["left"]["sequence"] == a && v["right"]["sequence"] == b)
    };
    assert!(has(0, 3, "name_count"), "{pairs:?}");
    assert!(has(6, 9, "name"));
    assert!(has(12, 15, "name"));
    assert!(pairs
        .iter()
        .all(|v| v["right"]["sequence"].as_u64().unwrap() < 18));
    let (_, stop) = tokio::sync::watch::channel(false);
    assert!(store
        .technical_review(t, &stop)
        .unwrap()
        .lines
        .iter()
        .all(|v| v.suggestion.is_none()));
}

#[test]
fn technical_review_compares_nearby_minute_transcriptions_only_with_time_context() {
    let dir = tempfile::tempdir().unwrap();
    let (store, t) = review_sample(
        dir.path(),
        &[
            "나머지 42부는 승인 담당자를 기다리고",
            "승인 대기는 42분입니다.",
            "그렇다면 전체 시간은 57분이 됩니다.",
            "257부는 가정에 따른 계산입니다.",
            "자료 42부는 인쇄했습니다.",
            "57분입니다.",
            "제57부는 사례로 시작합니다.",
            "문서 12부",
            "12분",
            "설치 시간은 5분입니다.",
            "55부는 다음에 보세요.",
        ],
    );
    let pairs = checked_pairs(&store, t);
    assert_eq!(pairs.len(), 2, "{pairs:?}");
    assert_eq!(pairs[0]["kind"], "duration");
    assert_eq!(pairs[0]["left"]["sequence"], 0);
    assert_eq!(pairs[0]["right"]["sequence"], 3);
    assert_eq!(pairs[1]["left"]["text"], "57분");
    assert_eq!(pairs[1]["right"]["text"], "257부");
}

#[test]
fn technical_review_does_not_repeat_one_suspect_name_against_an_entire_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = vec!["윈호는 열 건입니다."];
    lines.extend(std::iter::repeat_n("민호는 0건입니다.", 300));
    let (store, t) = review_sample(dir.path(), &lines);
    let pairs = checked_pairs(&store, t);
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0]["kind"], "name_count");
    let (_, cancel) = tokio::sync::watch::channel(true);
    assert!(store.technical_review(t, &cancel).is_err());
}

#[test]
fn technical_review_keeps_measurement_context_and_count_topics_separate() {
    let dir = tempfile::tempdir().unwrap();
    let (store, t) = review_sample(
        dir.path(),
        &[
            "계약은 2개월입니다.",
            "계약은 3개입니다.",
            "목표 대기 시간은 42분입니다.",
            "실측 대기 시간은 42부입니다.",
            "민호의 주문은 10건입니다.",
            "민호의 반품은 3건입니다.",
            "민호의 주문은 0건입니다.",
            "응답 시간은 320mm 케이블로 측정했습니다.",
            "네트워크 지연은 140mm초입니다.",
            "응답 시간 30mL, 측정값 320mm 초였습니다.",
            "응답 시간은 10mL 시료로 측정했습니다.",
            "응답 시간은 5mm /s입니다.",
            "지연 6mm²입니다.",
        ],
    );
    let (_, stop) = tokio::sync::watch::channel(false);
    let data = store.technical_review(t, &stop).unwrap();
    let pairs = checked_pairs(&store, t);
    assert_eq!(pairs.len(), 1, "{pairs:?}");
    assert_eq!(pairs[0]["left"]["sequence"], 12);
    assert_eq!(pairs[0]["right"]["sequence"], 18);
    let line = |seq| data.lines.iter().find(|r| r.sequence == seq).unwrap();
    for n in [21, 30, 33, 36] {
        assert!(line(n).suggestion.is_none(), "{n}");
    }
    assert_eq!(
        line(24).suggestion.as_deref(),
        Some("네트워크 지연은 140ms입니다.")
    );
    assert_eq!(line(27).warnings.len(), 2);
    assert!(line(0).tokens.iter().all(|s| s != "2개"));
}

#[test]
fn technical_review_collapses_alternating_repetitions() {
    let dir = tempfile::tempdir().unwrap();
    let lines = [
        "민호는 열 건입니다.",
        "민호는 0건입니다.",
        "김민진 팀장님",
        "김민지 팀장님",
        "승인 대기 42분",
        "42부입니다.",
    ]
    .repeat(50);
    let (store, t) = review_sample(dir.path(), &lines);
    let pairs = checked_pairs(&store, t);
    assert_eq!(pairs.len(), 3);
}

#[test]
fn saved_note_evidence_uses_the_correction_at_import_even_after_edits_and_restores() {
    use malimana::transcript_store::{CaptionChange, EditTarget};
    let dir = tempfile::tempdir().unwrap();
    let (store, live) = fixture(dir.path());
    let item = live.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    let target = |base| EditTarget {
        number: n,
        revision: r,
        base,
    };
    let edit = |value: &str| CaptionChange::Edit { text: value.into() };
    store
        .change_caption(target(0), 5, edit("시험 서버만 변경한다."))
        .unwrap();
    store
        .change_caption(target(1), 7, edit("민지가 확인한다."))
        .unwrap();
    let note = store
        .save_imported_note(n, r, 0, edited_note(), Some(2))
        .unwrap();
    store
        .change_caption(target(2), 5, edit("운영 서버는 변경하지 않는다."))
        .unwrap();
    store
        .change_caption(target(3), 7, CaptionChange::Restore { version: 0 })
        .unwrap();
    let before = store.library_backup().unwrap();
    let at = store
        .caption_edits_at(n, r, note.correction.unwrap())
        .unwrap();
    assert_eq!(at.version, 2);
    assert_eq!(at.rows[0].text.as_deref(), Some("시험 서버만 변경한다."));
    assert_eq!(at.rows[1].text.as_deref(), Some("민지가 확인한다."));
    let current = store.caption_edits(n, r).unwrap();
    assert_eq!(current.rows.len(), 1);
    assert_eq!(
        current.rows[0].text.as_deref(),
        Some("운영 서버는 변경하지 않는다.")
    );
    assert_eq!(store.caption_edits_at(n, r, 4).unwrap().rows, current.rows);
    assert!(store.caption_edits_at(n, r, 5).is_err());
    assert!(store.caption_edits_at(n, r + 1, 2).is_err());
    assert!(store.caption_edits_at(n, r, -1).is_err());
    assert!(store.caption_edits_at(n, r, 0).unwrap().rows.is_empty());
    assert_eq!(store.library_backup().unwrap(), before);
}

#[test]
fn library_document_filter_precedes_paging_and_uses_latest_edition() {
    use malimana::transcript_store::{DocumentType, Labels, LibraryCursor, LibraryFilter};
    let dir = tempfile::tempdir().unwrap();
    let (store, history) = fixture(dir.path());
    let item = history.recover_to_library(&store, "meeting").unwrap().item;
    let (n, r) = (item.number, item.revision);
    assert!(serde_json::from_value::<LibraryFilter>(
        serde_json::json!({"document_status":"unknown"})
    )
    .is_err());
    let records = |json| -> LibraryFilter { serde_json::from_value(json).unwrap() };
    let captions = records(serde_json::json!({"document_status":"captions"}));
    let completed = records(serde_json::json!({"document_status":"completed"}));
    let education = records(serde_json::json!({"document_type":"education"}));
    assert!(store.find_records("", None, &completed).unwrap().is_empty());
    assert_eq!(store.find_records("", None, &captions).unwrap().len(), 1);
    store.save_note(n, r, 0, edited_note()).unwrap();
    assert!(store.find_records("", None, &education).unwrap().is_empty());
    let mut next = edited_note();
    next.document_type = DocumentType::Education;
    store.save_note(n, r, 1, next).unwrap();
    store
        .label_record(
            n,
            r,
            Labels {
                favorite: true,
                folder: "교육".into(),
                tags: vec!["배포".into()],
            },
        )
        .unwrap();
    let db = rusqlite::Connection::open(dir.path().join("live.sqlite3")).unwrap();
    for i in 0..27 {
        let id = format!("row{i}");
        db.execute("INSERT INTO live_sessions(id,created_at,options) SELECT ?1,?2,options FROM live_sessions WHERE id='meeting'",rusqlite::params![id,2000+i]).unwrap();
        db.execute("INSERT INTO live_captions(session_id,sequence,input,end_ms,original) SELECT ?1,sequence,input,end_ms,original FROM live_captions WHERE session_id='meeting'",[&id]).unwrap();
        history.recover_to_library(&store, &id).unwrap();
    }
    assert_eq!(
        store.find_records("", None, &education).unwrap()[0]
            .item
            .number,
        n
    );
    let first = store.find_records("", None, &captions).unwrap();
    assert_eq!(first.len(), 25);
    let last = &first[24].item;
    let cursor: LibraryCursor = serde_json::from_value(
        serde_json::json!({"number":last.number,"created_at":last.created_at}),
    )
    .unwrap();
    assert_eq!(
        store
            .find_records("", Some(&cursor), &captions)
            .unwrap()
            .len(),
        2
    );
    let mut combined = records(
        serde_json::json!({"scope":"minutes","document_status":"completed","document_type":"education",
            "favorite":true,"folder":"교육","tag":"배포","from":"2026-12-12","to":"2026-12-12"}),
    );
    assert_eq!(
        store.find_records("점검표", None, &combined).unwrap().len(),
        1
    );
    let page = store
        .search_filtered_captions("점검표", None, &combined)
        .unwrap();
    let json = serde_json::json!(page);
    assert_eq!(json["hits"].as_array().unwrap().len(), 1);
    assert_eq!(json["hits"][0]["number"], n);
    combined.tag = "다른 태그".into();
    assert!(serde_json::json!(store
        .search_filtered_captions("점검표", None, &combined)
        .unwrap())["hits"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(store.find_records("", None, &combined).unwrap().is_empty());
    store.restore_note(n, r, 2, 1).unwrap();
    assert!(store.find_records("", None, &education).unwrap().is_empty());
    assert_eq!(
        store
            .find_records(&format!("#{n}"), None, &completed)
            .unwrap()
            .len(),
        1
    );
}
