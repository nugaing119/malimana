#[path = "support/captions.rs"]
mod captions;

use malimana::transcript_store::TranscriptStore;
use malimana::{AppCore, Rest};
use serde_json::{json, Value};
use std::sync::Arc;

#[tokio::test]
async fn rest_is_opt_in_and_only_accepts_authenticated_translation() {
    let core = Arc::new(AppCore::new(None));
    let mut rest = Rest::default();
    assert!(rest.status().is_none());
    let access = rest.enable(core.clone()).await.unwrap();
    let url = format!("{}/v1/translate", access.url);
    let payload = serde_json::json!({"text":"hello","direction":"en-ko"});
    let client = reqwest::Client::new();
    let denied = client.post(&url).json(&payload).send().await.unwrap();
    assert_eq!(denied.status(), 401);
    let missing = client
        .post(&url)
        .bearer_auth(&access.key)
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 503);
    let origin = client
        .post(&url)
        .header("Origin", "https://example.com")
        .bearer_auth(&access.key)
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(origin.status(), 403);
    let history = client
        .get(format!("{}/v1/history", access.url))
        .bearer_auth(&access.key)
        .send()
        .await
        .unwrap();
    assert_eq!(history.status(), 404);
    rest.disable().await;
    assert!(rest.status().is_none());
    assert!(reqwest::Client::new().post(url).send().await.is_err());
    let reopened = rest.enable(core).await.unwrap();
    assert_ne!(access.key, reopened.key);
    let stale = client
        .post(format!("{}/v1/translate", reopened.url))
        .bearer_auth(access.key)
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(stale.status(), 401);
    rest.disable().await;
}

#[tokio::test]
async fn rest_shares_only_the_chosen_caption_revision() {
    let dir = tempfile::tempdir().unwrap();
    let store = TranscriptStore::new(dir.path().join("transcripts.sqlite3"));
    let item = captions::saved_caption(dir.path(), &store, "패킷 누락을 검토해 주세요.");
    let other = captions::saved_caption(dir.path(), &store, "다른 회의 내용입니다.");
    let mut rest = Rest::default();
    let access = rest.enable(Arc::new(AppCore::new(None))).await.unwrap();
    let client = reqwest::Client::new();
    let url = format!("{}/v1/library/{}", access.url, item.number);
    let get = |key: &str| client.get(&url).bearer_auth(key);
    assert_eq!(get(&access.key).send().await.unwrap().status(), 404);

    let shared = rest
        .share_library(store.clone(), item.number, item.revision)
        .await
        .unwrap();
    assert_eq!(shared.url, url);
    assert_eq!(get(&access.key).send().await.unwrap().status(), 401);
    assert_eq!(
        get(&shared.key)
            .header("Origin", "https://example.com")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .get(format!("{}/v1/library/{}", access.url, other.number))
            .bearer_auth(&shared.key)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .post(format!("{}/v1/translate", access.url))
            .bearer_auth(&shared.key)
            .json(&json!({"text":"hello","direction":"en-ko"}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let response = get(&shared.key).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let saved = response.json::<Value>().await.unwrap();
    assert_eq!(saved["number"], item.number);
    assert_eq!(saved["revision"], item.revision);
    assert_eq!(saved["session"]["direction"], "ko-en");
    assert_eq!(saved["session"]["captions"][0]["input"], "system");
    assert_eq!(saved["session"]["captions"][0]["end_ms"], 1500);
    assert_eq!(
        saved["session"]["captions"][0]["original"],
        "패킷 누락을 검토해 주세요."
    );
    assert_eq!(
        saved["session"]["captions"][0]["translation"],
        "Please review the packet loss."
    );
    assert_eq!(saved["session"]["captions"][1]["input"], "microphone");
    assert!(saved["session"]["captions"][1]["translation"].is_null());

    let sharing = rest.library_sharing();
    let writer = store.clone();
    let updated = sharing
        .change(move || {
            let row = writer.rename_live_library_item(item.number, "검토할 회의 기록")?;
            let (number, revision) = (row.number, row.revision);
            Ok((row, number, Some(revision)))
        })
        .await
        .unwrap();
    assert!(updated.revision > item.revision);
    assert!(rest.status().unwrap().shared_library.is_none());
    assert_eq!(get(&shared.key).send().await.unwrap().status(), 404);
    assert!(rest
        .share_library(store.clone(), item.number, item.revision)
        .await
        .is_err());
    let replacement = rest
        .share_library(store, updated.number, updated.revision)
        .await
        .unwrap();
    assert_ne!(shared.key, replacement.key);
    assert_eq!(get(&replacement.key).send().await.unwrap().status(), 200);
    let db = rusqlite::Connection::open(dir.path().join("transcripts.sqlite3")).unwrap();
    db.execute(
        "UPDATE library_items SET live_snapshot=replace(live_snapshot, ?1, ?2) WHERE number=?3",
        rusqlite::params![
            "Please review the packet loss.",
            "An archived session was changed.",
            updated.number
        ],
    )
    .unwrap();
    assert!(rest.status().unwrap().shared_library.is_none());
    assert_eq!(get(&replacement.key).send().await.unwrap().status(), 404);
    rest.revoke_library();
    assert_eq!(get(&replacement.key).send().await.unwrap().status(), 404);
    rest.disable().await;
}

#[tokio::test]
async fn rest_caption_ranges_are_bounded_and_cannot_expand_the_grant() {
    let dir = tempfile::tempdir().unwrap();
    let store = TranscriptStore::new(dir.path().join("store.sqlite3"));
    let item = captions::saved_caption(dir.path(), &store, "Redis 연결을 확인합니다.");
    let mut rest = Rest::default();
    rest.enable(Arc::new(AppCore::new(None))).await.unwrap();
    let a = rest
        .share_library(store, item.number, item.revision)
        .await
        .unwrap();
    let client = reqwest::Client::new();
    let get = |query: &str| client.get(format!("{}?{query}", a.url)).bearer_auth(&a.key);
    let first = get("limit=1")
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(first["session"]["captions"].as_array().unwrap().len(), 1);
    assert_eq!(first["page"]["next_after_sequence"], 1);
    let second = get("after_sequence=1&limit=1")
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(second["session"]["captions"][0]["sequence"], 2);
    assert!(second["page"]["next_after_sequence"].is_null());
    let time = get("from_ms=1500&until_ms=2500")
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(time["session"]["captions"], first["session"]["captions"]);
    for bad in [
        "limit=0",
        "limit=201",
        "from_ms=2500&until_ms=2500",
        "correction=1",
        "speakers=true",
        "limit=-1",
        "limit=1&limit=2",
    ] {
        assert!(
            get(bad).send().await.unwrap().status().is_client_error(),
            "{bad}"
        );
    }
    assert_eq!(get("revision=99").send().await.unwrap().status(), 404);
    rest.revoke_library();
    assert_eq!(get("limit=1").send().await.unwrap().status(), 404);
    rest.disable().await;
}

#[tokio::test]
async fn corrected_sharing_is_explicit_versioned_and_private() {
    use malimana::transcript_store::{AgentOptions, CaptionChange, EditTarget, Roster};
    let dir = tempfile::tempdir().unwrap();
    let store = TranscriptStore::new(dir.path().join("store.sqlite3"));
    let item = captions::saved_caption(dir.path(), &store, "내부 테스트 320mL 외부 비공개");
    let (n, r) = (item.number, item.revision);
    let target = |base| EditTarget {
        number: n,
        revision: r,
        base,
    };
    store
        .change_caption(
            target(0),
            1,
            CaptionChange::Edit {
                text: "Redis 응답 시간 320ms".into(),
            },
        )
        .unwrap();
    let roster: Roster = serde_json::from_value(json!({"version":0,"people":[
        {"id":"a","name":"유진","role":"기획","organization":"개인 조직"},
        {"id":"b","name":"명단만","role":"","organization":""}],"assignments":{"1":"a"}}))
    .unwrap();
    store.save_roster(n, r, roster).unwrap();
    store.mark_library(n, r, 1, true).unwrap();
    store.check_technical_line(target(1), 1, true).unwrap();
    let mut rest = Rest::default();
    rest.enable(Arc::new(AppCore::new(None))).await.unwrap();
    let client = reqwest::Client::new();
    let options = AgentOptions {
        correction: Some(1),
        speaker_version: Some(1),
        bookmarks: true,
        glossary: Some("레디스 | Redis | 비공개별칭\n무관 | Unmentioned".into()),
    };
    let approved = rest
        .share_library_with(store.clone(), n, r, options.clone())
        .await
        .unwrap();
    assert!(!approved.title.contains("320mL"));
    let url = format!("{}&limit=1", approved.url);
    let first = client
        .get(&url)
        .bearer_auth(&approved.key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let c = &first["session"]["captions"][0];
    assert_eq!(first["view"]["correction"], 1);
    assert_eq!(c["original"], "Redis 응답 시간 320ms");
    assert_eq!(c["edited"], true);
    assert!(c["translation"].is_null() && c["translation_error"].is_null());
    assert_eq!(c["speaker"], "유진");
    assert_eq!(c["important"], true);
    assert_eq!(first["terms"], json!([{"ko":"레디스","en":"Redis"}]));
    for private in [
        "320mL",
        "외부 비공개",
        "packet loss",
        "명단만",
        "개인 조직",
        "기획",
        "비공개별칭",
        "Unmentioned",
        "reviewed",
        "warning",
    ] {
        assert!(!first.to_string().contains(private), "leaked {private}");
    }
    let next = client
        .get(format!("{}&after_sequence=1", approved.url))
        .bearer_auth(&approved.key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(next["session"]["captions"][0]["original"], "알겠습니다.");
    assert_eq!(next["session"]["captions"][0]["important"], false);
    assert_eq!(next["terms"], json!([]));
    let raw = store.live_library_snapshot(n, Some(r)).unwrap();
    assert!(json!(raw).to_string().contains("320mL"));
    store
        .change_caption(
            target(1),
            1,
            CaptionChange::Edit {
                text: "민감한 새 교정".into(),
            },
        )
        .unwrap();
    assert_eq!(
        client
            .get(&url)
            .bearer_auth(&approved.key)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert!(rest.status().unwrap().shared_library.is_none());
    assert!(rest
        .share_library_with(store.clone(), n, r, options)
        .await
        .is_err());
    let bare = rest
        .share_library_with(
            store.clone(),
            n,
            r,
            AgentOptions {
                correction: Some(2),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let view = client
        .get(&bare.url)
        .bearer_auth(&bare.key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let row = &view["session"]["captions"][0];
    assert_eq!(row["original"], "민감한 새 교정");
    assert!(
        row.get("speaker").is_none()
            && row.get("important").is_none()
            && view.get("terms").is_none()
    );
    assert_eq!(
        client
            .get(&url)
            .bearer_auth(&bare.key)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    rest.disable().await;
}

#[tokio::test]
async fn a_restored_mark_or_reassigned_speaker_needs_fresh_approval() {
    use malimana::transcript_store::{AgentOptions, Roster};
    let dir = tempfile::tempdir().unwrap();
    let store = TranscriptStore::new(dir.path().join("store.sqlite3"));
    let item = captions::saved_caption(dir.path(), &store, "지연 시간은 320ms입니다.");
    let (n, r) = (item.number, item.revision);
    let roster: Roster = serde_json::from_value(json!({"version":0,"people":[
        {"id":"a","name":"유진","role":"","organization":""}],"assignments":{"1":"a"}}))
    .unwrap();
    let mut roster = store.save_roster(n, r, roster).unwrap();
    let mut rest = Rest::default();
    rest.enable(Arc::new(AppCore::new(None))).await.unwrap();
    let client = reqwest::Client::new();
    let options = AgentOptions {
        speaker_version: Some(1),
        bookmarks: true,
        ..Default::default()
    };
    let a = rest
        .share_library_with(store.clone(), n, r, options.clone())
        .await
        .unwrap();
    store.mark_library(n, r, 2, true).unwrap();
    store.mark_library(n, r, 2, false).unwrap();
    assert_eq!(
        client
            .get(a.url)
            .bearer_auth(a.key)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let b = rest
        .share_library_with(store.clone(), n, r, options)
        .await
        .unwrap();
    roster.assignments.clear();
    store.save_roster(n, r, roster).unwrap();
    assert_eq!(
        client
            .get(b.url)
            .bearer_auth(b.key)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert!(rest.status().unwrap().shared_library.is_none());
    rest.disable().await;
}

#[tokio::test]
async fn long_technical_meetings_keep_sparse_sequences_across_pages() {
    use malimana::transcript_store::AgentOptions;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite3");
    let store = TranscriptStore::new(path.clone());
    let mut rest = Rest::default();
    rest.enable(Arc::new(AppCore::new(None))).await.unwrap();
    let client = reqwest::Client::new();
    for direction in ["ko-ko", "en-ko"] {
        let item = captions::saved_caption(dir.path(), &store, "Redis 응답 시간");
        let (n, r) = (item.number, item.revision);
        let db = rusqlite::Connection::open(&path).unwrap();
        let body: String = db
            .query_row(
                "SELECT live_snapshot FROM library_items WHERE number=?1",
                [n],
                |row| row.get(0),
            )
            .unwrap();
        let mut session: Value = serde_json::from_str(&body).unwrap();
        session["direction"] = json!(direction);
        // An imported archive may start with sequence zero.
        let expected: Vec<i64> = (0..205).map(|s| s * 3).collect();
        let rows: Vec<Value> = expected
            .iter()
            .map(|seq| {
                let mut line = session["captions"][0].clone();
                line["sequence"] = json!(seq);
                line["end_ms"] = json!(seq * 1000);
                line["original"] = json!("Redis 응답 시간은 320ms입니다.");
                line["translation"] = Value::Null;
                if direction == "en-ko" {
                    line["translation"] = line["original"].clone();
                    line["original"] = json!("Redis latency is 320ms.");
                }
                line
            })
            .collect();
        session["captions"] = Value::Array(rows);
        db.execute(
            "UPDATE library_items SET live_snapshot=?1 WHERE number=?2",
            rusqlite::params![session.to_string(), n],
        )
        .unwrap();
        let a = rest
            .share_library_with(
                store.clone(),
                n,
                r + 1, // The snapshot update advances the library revision.
                AgentOptions {
                    bookmarks: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let mut seen = vec![];
        let mut url = a.url.clone();
        for (index, size) in [100, 100, 5].into_iter().enumerate() {
            let page = client
                .get(&url)
                .bearer_auth(&a.key)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            let rows = page["session"]["captions"].as_array().unwrap();
            assert_eq!(rows.len(), size);
            assert_eq!(page["session"]["direction"], direction);
            let field = if direction == "ko-ko" {
                "original"
            } else {
                "translation"
            };
            assert_eq!(rows[0][field], "Redis 응답 시간은 320ms입니다.");
            seen.extend(rows.iter().map(|row| row["sequence"].as_i64().unwrap()));
            let next = &page["page"]["next_after_sequence"];
            if index < 2 {
                assert_eq!(next.as_i64(), seen.last().copied());
                url = format!("{}&after_sequence={next}", a.url);
            } else {
                assert!(next.is_null());
            }
        }
        assert_eq!(seen, expected);
    }
    rest.disable().await;
}
