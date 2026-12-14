use malimana::history::Cursor;
use malimana::history::{History, Snapshot};
use tempfile::tempdir;

fn sample(source: &str) -> Snapshot {
    Snapshot {
        id: uuid::Uuid::new_v4().to_string(),
        direction: "ko-en".into(),
        source: source.into(),
        translation: "Use OCI.".into(),
        corrected: Some("Use OCI for deploy_v2.".into()),
        model: "test.gguf".into(),
        model_sha256: "a".repeat(64),
        prompt_sha256: "b".repeat(64),
        runtime_version: "llama.cpp b13032".into(),
        elapsed_ms: 42,
    }
}

#[test]
fn explicit_save_reopens_with_its_original_and_correction() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("translations.sqlite3");
    let store = History::new(path.clone());
    let input = sample("배포계획을 확인합니다.");
    assert!(store.search("", None).unwrap().is_empty());
    assert!(!path.exists());
    let saved = store.save(&input, None).unwrap();
    assert_eq!(store.save(&input, None).unwrap().revision, saved.revision);
    let reopened = History::new(path);
    let found = reopened.search("배포", None).unwrap().pop().unwrap();
    assert_eq!(found.item, input);
    assert_eq!(found.created_at, saved.created_at);
    let mut changed = found.item;
    changed.corrected = Some("Updated wording.".into());
    let updated = reopened.save(&changed, Some(found.revision)).unwrap();
    assert_eq!(updated.item.translation, input.translation);
    assert!(updated.revision > saved.revision);
    assert_eq!(reopened.search("Updated", None).unwrap()[0].item, changed);
}

#[test]
fn search_matches_short_korean_and_literal_identifiers_in_all_versions() {
    let dir = tempdir().unwrap();
    let store = History::new(dir.path().join("history.db"));
    let a = sample("배포계획을 확인합니다.");
    let mut b = sample("주간 배포 계획");
    b.corrected = Some("Test deployXv2 at 10%.".into());
    store.save(&a, None).unwrap();
    store.save(&b, None).unwrap();
    for query in ["배", "배포", "OCI", "oci"] {
        assert_eq!(store.search(query, None).unwrap().len(), 2);
    }
    assert_eq!(store.search("deploy_v2", None).unwrap()[0].item.id, a.id);
    assert_eq!(store.search("_", None).unwrap().len(), 1);
    assert_eq!(store.search("%", None).unwrap()[0].item.id, b.id);
}

#[test]
fn stale_edits_cannot_overwrite_or_resurrect_a_deleted_record() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("history.db");
    let store = History::new(path.clone());
    let mut input = sample("malimana-delete-marker-c3f9");
    let created = store.save(&input, None).unwrap();
    let marker = input.source.as_bytes();
    assert!(std::fs::read(&path)
        .unwrap()
        .windows(marker.len())
        .any(|w| w == marker));
    input.corrected = None;
    let updated = store.save(&input, Some(created.revision)).unwrap();
    input.corrected = Some("stale edit".into());
    assert!(store.save(&input, Some(created.revision)).is_err());
    let mut forged = input.clone();
    forged.translation.push_str(" replaced");
    assert!(store.save(&forged, Some(updated.revision)).is_err());
    assert!(store.delete(&input.id, created.revision).is_err());
    store.delete(&input.id, updated.revision).unwrap();
    assert!(store.save(&input, Some(updated.revision)).is_err());
    assert!(History::new(path).search("", None).unwrap().is_empty());
    for file in std::fs::read_dir(dir.path()).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        assert!(!bytes.windows(marker.len()).any(|w| w == marker));
    }
}

#[test]
fn next_page_starts_after_the_last_record_even_if_a_new_one_was_saved() {
    let dir = tempdir().unwrap();
    let store = History::new(dir.path().join("history.db"));
    let mut all = std::collections::HashSet::new();
    for _ in 0..28 {
        let entry = sample("배포");
        store.save(&entry, None).unwrap();
        all.insert(entry.id);
    }
    let first = store.search("배포", None).unwrap();
    assert_eq!(first.len(), 25);
    let last = first.last().unwrap();
    let cursor = Cursor {
        created_at: last.created_at,
        id: last.item.id.clone(),
    };
    std::thread::sleep(std::time::Duration::from_millis(2));
    store.save(&sample("새 배포 기록"), None).unwrap();
    let second = store.search("배포", Some(&cursor)).unwrap();
    assert_eq!(second.len(), 3);
    for entry in first.into_iter().chain(second) {
        assert!(all.remove(&entry.item.id));
    }
    assert!(all.is_empty());
}
