#![cfg(unix)]

#[path = "support/captions.rs"]
mod captions;

use malimana::mcp::Mcp;
use malimana::transcript_store::TranscriptStore;
use malimana::{AppCore, Rest};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout, Command};

async fn send(input: &mut ChildStdin, packet: Value) {
    let mut payload = serde_json::to_vec(&packet).unwrap();
    payload.push(b'\n');
    input.write_all(&payload).await.unwrap();
}

async fn request(
    input: &mut ChildStdin,
    output: &mut BufReader<ChildStdout>,
    packet: Value,
) -> Value {
    let id = packet["id"].clone();
    send(input, packet).await;
    let mut line = String::new();
    let bytes = tokio::time::timeout(Duration::from_secs(10), output.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    assert_ne!(bytes, 0);
    let response: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(response["id"], id);
    response["result"].clone()
}

async fn session(
    socket: &str,
    key: &str,
) -> (tokio::process::Child, ChildStdin, BufReader<ChildStdout>) {
    let binary = std::env::var_os("MALIMANA_TEST_MCP_BINARY")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_malimana").into());
    let mut process = Command::new(binary)
        .args(["--mcp", socket])
        .env("MALIMANA_MCP_KEY", key)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = process.stdin.take().unwrap();
    let mut output = BufReader::new(process.stdout.take().unwrap());
    let initialized = request(&mut input, &mut output, json!({
        "jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"live-library-test","version":"1"}}
    })).await;
    assert_eq!(initialized["protocolVersion"], "2025-11-25");
    send(
        &mut input,
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    )
    .await;
    (process, input, output)
}

#[tokio::test]
async fn an_mcp_agent_reads_only_the_shared_caption_revision() {
    let folder = tempfile::tempdir().unwrap();
    let store = TranscriptStore::new(folder.path().join("transcripts.sqlite3"));
    let item = captions::saved_caption(folder.path(), &store, "패킷 누락을 검토해 주세요.");
    let other = captions::saved_caption(folder.path(), &store, "공유하지 않은 회의입니다.");
    let mut rest = Rest::default();
    let sharing = rest.library_sharing();
    let mut mcp = Mcp::new(sharing.clone());
    let access = mcp.enable().await.unwrap();
    assert!(rest.status().is_none());
    rest.enable(Arc::new(AppCore::new(None))).await.unwrap();
    let rest_share = rest
        .share_library(store.clone(), other.number, other.revision)
        .await
        .unwrap();
    let socket = std::path::Path::new(&access.socket);
    assert_eq!(
        socket
            .parent()
            .unwrap()
            .metadata()
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let denied = reqwest::Client::builder()
        .unix_socket(socket)
        .no_proxy()
        .build()
        .unwrap()
        .get("http://malimana/library")
        .bearer_auth(&rest_share.key)
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 401);
    assert!(json!(mcp.status().unwrap())["last_request_ms"].is_null());
    assert!(json!(mcp.status().unwrap())["last_codex_request_ms"].is_null());

    let (_process, mut input, mut output) = session(&access.socket, &access.key).await;
    let tools = request(
        &mut input,
        &mut output,
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
    )
    .await;
    let tools = tools["tools"].as_array().unwrap();
    let submit_tool = tools
        .iter()
        .find(|tool| tool["name"] == "submit_library_draft")
        .expect("dedicated draft delivery tool");
    assert_eq!(submit_tool["annotations"]["readOnlyHint"], false);
    assert_eq!(tools.len(), 3);
    assert!(tools
        .iter()
        .any(|tool| tool["name"] == "get_shared_library_item"));

    let list = |id| {
        json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
        "params":{"name":"list_shared_library","arguments":{}}})
    };
    let get = |id, number, revision| {
        json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
        "params":{"name":"get_shared_library_item","arguments":{"number":number,"revision":revision}}})
    };
    assert_eq!(
        request(&mut input, &mut output, list(3)).await["structuredContent"]["items"],
        json!([])
    );
    assert!(
        json!(mcp.status().unwrap())["last_request_ms"]
            .as_u64()
            .unwrap_or_default()
            > 0,
        "authorized MCP activity should be visible on this Mac"
    );
    assert!(json!(mcp.status().unwrap())["last_codex_request_ms"].is_null());
    // Modern clients identify themselves per request, without a persistent initialize handshake.
    let mut current = list(103);
    current["params"]["_meta"] =
        json!({"io.modelcontextprotocol/clientInfo":{"name":"codex-mcp-client","version":"1"}});
    assert_eq!(
        request(&mut input, &mut output, current).await["structuredContent"]["items"],
        json!([])
    );
    assert!(
        json!(mcp.status().unwrap())["last_codex_request_ms"].is_u64(),
        "use the active client identity for this call"
    );
    mcp.share_library(store.clone(), item.number, item.revision)
        .await
        .unwrap();
    assert_eq!(
        request(&mut input, &mut output, list(4)).await["structuredContent"]["items"],
        json!([{"number":item.number,"title":item.title,"revision":item.revision}])
    );
    let result = request(&mut input, &mut output, get(5, item.number, item.revision)).await;
    let saved = &result["structuredContent"];
    assert_eq!(saved["session"]["captions"][0]["sequence"], 1);
    assert_eq!(saved["session"]["captions"][0]["end_ms"], 1500);
    assert_eq!(saved["session"]["captions"][0]["input"], "system");
    assert_eq!(
        saved["session"]["captions"][0]["original"],
        "패킷 누락을 검토해 주세요."
    );
    assert_eq!(
        saved["session"]["captions"][0]["translation"],
        "Please review the packet loss."
    );
    assert_eq!(
        request(
            &mut input,
            &mut output,
            get(6, other.number, other.revision)
        )
        .await["isError"],
        true
    );
    assert_eq!(
        request(
            &mut input,
            &mut output,
            get(7, item.number, item.revision + 1)
        )
        .await["isError"],
        true
    );

    use malimana::transcript_store::{AgentOptions, CaptionChange, EditTarget};
    let target = EditTarget {
        number: item.number,
        revision: item.revision,
        base: 0,
    };
    store
        .change_caption(
            target,
            1,
            CaptionChange::Edit {
                text: "Redis 응답 시간은 320ms입니다.".into(),
            },
        )
        .unwrap();
    store
        .mark_library(item.number, item.revision, 1, true)
        .unwrap();
    let plain = request(&mut input, &mut output, get(10, item.number, item.revision)).await;
    assert!(plain["structuredContent"].to_string().contains("패킷 누락"));
    assert!(!plain.to_string().contains("320ms"));
    let options = AgentOptions {
        correction: Some(1),
        bookmarks: true,
        ..Default::default()
    };
    mcp.share_library_with(store.clone(), item.number, item.revision, options.clone())
        .await
        .unwrap();
    let listing = request(&mut input, &mut output, list(11)).await;
    assert!(!listing.to_string().contains("패킷 누락"));
    let view = &listing["structuredContent"]["items"][0]["view"];
    assert_eq!(view["correction"], 1);
    let fetch = |id, cursor, view_id: &Value| {
        json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
        "params":{"name":"get_shared_library_item","arguments":{
          "number":item.number,"revision":item.revision,"view_id":view_id,"limit":1,"after_sequence":cursor,"from_ms":0,"until_ms":3000
        }}})
    };
    assert_eq!(
        request(&mut input, &mut output, get(12, item.number, item.revision)).await["isError"],
        true
    );
    let response = request(&mut input, &mut output, fetch(13, 0, &view["id"])).await;
    let page = &response["structuredContent"];
    assert_eq!(page["page"]["next_after_sequence"], 1);
    let row = &page["session"]["captions"][0];
    assert_eq!(row["original"], "Redis 응답 시간은 320ms입니다.");
    assert_eq!(row["important"], true);
    assert!(!response.to_string().contains("packet loss"));
    assert!(!response.to_string().contains("패킷 누락"));
    let next = request(&mut input, &mut output, fetch(14, 1, &view["id"])).await;
    assert_eq!(
        next["structuredContent"]["session"]["captions"][0]["sequence"],
        2
    );
    assert!(next["structuredContent"]["page"]["next_after_sequence"].is_null());
    mcp.share_library_with(store.clone(), item.number, item.revision, options)
        .await
        .unwrap();
    assert_eq!(
        request(&mut input, &mut output, fetch(15, 1, &view["id"])).await["isError"],
        true
    );
    store
        .mark_library(item.number, item.revision, 1, false)
        .unwrap();
    assert_eq!(
        request(&mut input, &mut output, list(16)).await["structuredContent"]["items"],
        json!([])
    );
    assert_eq!(
        rest.status().unwrap().shared_library.unwrap().number,
        other.number
    );
    mcp.share_library(store.clone(), item.number, item.revision)
        .await
        .unwrap();
    sharing
        .change(move || {
            store.remove_library_live(item.number)?;
            Ok(((), item.number, None))
        })
        .await
        .unwrap();
    assert_eq!(
        request(&mut input, &mut output, list(8)).await["structuredContent"]["items"],
        json!([])
    );
    assert_eq!(
        request(&mut input, &mut output, get(9, item.number, item.revision)).await["isError"],
        true
    );
    assert_eq!(
        rest.status().unwrap().shared_library.unwrap().number,
        other.number
    );
    mcp.disable().await.unwrap();
    rest.disable().await;
}

#[tokio::test]
async fn linked_stdio_reconnects_without_restoring_a_meeting_grant() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("local-mcp");
    let store = TranscriptStore::new(dir.path().join("transcripts.sqlite3"));
    let item = captions::saved_caption(dir.path(), &store, "Redis 연결을 확인했습니다.");
    let mut server = Mcp::new(Default::default());
    assert!(server.resume_link(&root).await.unwrap().is_none());
    assert!(!root.exists());
    let first = server.enable_link(&root).await.unwrap();
    assert!(json!(&first).get("key").is_none());
    assert!(json!(&first).get("socket").is_none());
    let path = first.link.unwrap();
    assert_eq!(root.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let mut other = Mcp::new(Default::default());
    assert!(other.resume_link(&root).await.is_err());
    let binary = std::env::var_os("MALIMANA_TEST_MCP_BINARY")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_malimana").into());
    let mut child = Command::new(binary)
        .arg("--mcp-link")
        .arg(&path)
        .env_remove("MALIMANA_MCP_KEY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let response = request(&mut input,&mut output,json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"codex-mcp-client","version":"1"}}})).await;
    assert_eq!(response["protocolVersion"], "2025-11-25");
    send(
        &mut input,
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    )
    .await;
    let list = |id| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"list_shared_library","arguments":{}}});
    let get = |id| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"get_shared_library_item","arguments":{"number":item.number,"revision":item.revision}}});
    assert_eq!(
        request(&mut input, &mut output, list(2)).await["structuredContent"]["items"],
        json!([])
    );
    server
        .share_library(store.clone(), item.number, item.revision)
        .await
        .unwrap();
    assert_eq!(
        request(&mut input, &mut output, get(3)).await["structuredContent"]["session"]["captions"]
            [0]["original"],
        "Redis 연결을 확인했습니다."
    );
    assert!(
        json!(server.status().unwrap())["last_codex_request_ms"]
            .as_u64()
            .unwrap_or_default()
            > 0
    );
    let before = std::fs::read(&path).unwrap();
    server.shutdown().await;
    assert!(!path.exists());
    assert_eq!(
        request(&mut input, &mut output, list(4)).await["isError"],
        true
    );
    let mut server = Mcp::new(Default::default());
    let fresh = server.resume_link(&root).await.unwrap().unwrap();
    assert_eq!(fresh.link.as_ref(), Some(&path));
    assert_ne!(before, std::fs::read(&path).unwrap());
    assert!(fresh.shared_library.is_none());
    assert!(json!(fresh)["last_request_ms"].is_null());
    assert!(json!(fresh)["last_codex_request_ms"].is_null());
    assert_eq!(
        request(&mut input, &mut output, list(5)).await["structuredContent"]["items"],
        json!([])
    );
    assert_eq!(
        request(&mut input, &mut output, get(6)).await["isError"],
        true
    );
    server
        .share_library(store.clone(), item.number, item.revision)
        .await
        .unwrap();
    assert_eq!(
        request(&mut input, &mut output, get(7)).await["structuredContent"]["number"],
        item.number
    );
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        request(&mut input, &mut output, get(8)).await["isError"],
        true
    );
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    server.revoke_library();
    assert_eq!(
        request(&mut input, &mut output, get(9)).await["isError"],
        true
    );
    server.disable().await.unwrap();
    assert!(server.resume_link(&root).await.unwrap().is_none());
    let new = server.enable_link(&root).await.unwrap();
    assert_ne!(new.link.as_ref(), Some(&path));
    server
        .share_library(store, item.number, item.revision)
        .await
        .unwrap();
    assert_eq!(
        request(&mut input, &mut output, get(10)).await["isError"],
        true
    );
    server.disable().await.unwrap();
}

#[tokio::test]
async fn mcp_draft_is_one_shot_scoped_and_never_writes_to_the_library() {
    use malimana::transcript_store::{
        AgentOptions, CaptionChange, DocumentType, DraftTarget, EditTarget, LibrarySharing,
    };
    let tmp = tempfile::tempdir().unwrap();
    let store = TranscriptStore::new(tmp.path().join("test.sqlite3"));
    let item = captions::saved_caption(tmp.path(), &store, "시험 일정은 화요일입니다.");
    let (n, r) = (item.number, item.revision);
    let shares = LibrarySharing::default();
    let mut app = Mcp::new(shares.clone());
    let access = app.enable().await.unwrap();
    let (_process, mut input, mut output) = session(&access.socket, &access.key).await;
    let list = |id| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"list_shared_library","arguments":{}}});
    let submit = |id, body: &Value| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"submit_library_draft","arguments":body}});
    let source = DraftTarget {
        number: n,
        revision: r,
        view_id: None,
    };
    assert!(shares.request_draft(&source, None).is_err());
    app.share_library(store.clone(), n, r).await.unwrap();
    let mut body = json!({"number":n,"revision":r,"view_id":null,"correction":null,"request_id":"not-issued",
       "title":"검토 중인 초안","document_type":"meeting","entries":[{"kind":"decision","text":"화요일 시험","sequence":1,"related_sequences":[2]}]});
    let before = store.library_backup().unwrap();
    assert_eq!(
        request(&mut input, &mut output, submit(2, &body)).await["isError"],
        true
    );
    let matching = |status: &str, kind: Option<&str>| {
        let f: malimana::transcript_store::LibraryFilter =
            serde_json::from_value(json!({"document_status":status,"document_type":kind})).unwrap();
        store
            .find_records("", None, &f.with_active_draft(&shares).unwrap())
            .unwrap()
            .len()
    };
    assert_eq!(matching("captions", None), 1);
    let ticket = shares
        .request_draft(&source, Some(DocumentType::Meeting))
        .unwrap();
    assert!(!ticket.ready);
    assert!(shares.request_draft(&source, None).is_err());
    let listing = request(&mut input, &mut output, list(3)).await;
    let pending = &listing["structuredContent"]["items"][0]["draft_request"];
    assert_eq!(pending["request_id"], ticket.request_id);
    assert!(pending.get("base").is_none());
    assert_eq!(ticket.base, Some(0));
    assert_eq!(pending["document_type"], "meeting");
    body["request_id"] = ticket.request_id.clone().into();
    assert_eq!(
        request(&mut input, &mut output, submit(109, &body)).await["isError"],
        true
    );
    // Returning headers is not proof the MCP bridge received a readable body.
    let pending_read = reqwest::Client::builder()
        .unix_socket(std::path::Path::new(&access.socket))
        .no_proxy()
        .build()
        .unwrap()
        .get(format!("http://malimana/library/{n}?revision={r}"))
        .bearer_auth(&access.key)
        .send()
        .await
        .unwrap();
    assert!(pending_read.status().is_success());
    drop(pending_read);
    assert_eq!(
        request(&mut input, &mut output, submit(108, &body)).await["isError"],
        true
    );
    // A valid citation on page one does not account for later corrections.
    let get = |id, params: Value| {
        json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
        "params":{"name":"get_shared_library_item","arguments":params}})
    };
    let first = request(
        &mut input,
        &mut output,
        get(110, json!({"number":n,"revision":r,"limit":1})),
    )
    .await;
    assert_eq!(first["structuredContent"]["page"]["next_after_sequence"], 1);
    for (id, args) in [
        (111, json!({"number":n,"revision":r,"after_sequence":2})),
        (
            112,
            json!({"number":n,"revision":r,"after_sequence":1,"until_ms":2000}),
        ),
    ] {
        let _ = request(&mut input, &mut output, get(id, args)).await;
        assert_eq!(
            request(&mut input, &mut output, submit(id + 10, &body)).await["isError"],
            true
        );
        assert!(!shares.draft_status(&source).unwrap().unwrap().ready);
    }
    let last = request(
        &mut input,
        &mut output,
        get(113, json!({"number":n,"revision":r,"after_sequence":1})),
    )
    .await;
    assert!(last["structuredContent"]["page"]["next_after_sequence"].is_null());
    for (i, patch) in [
        json!({"request_id":"expired"}),
        json!({"number":n+1}),
        json!({"revision":r+1}),
        json!({"correction":1}),
        json!({"view_id":"unrelated"}),
        json!({"document_type":"lecture"}),
        json!({"title":" "}),
        json!({"entries":[]}),
        json!({"entries":[{"kind":"summary","text":"x","sequence":99}]}),
        json!({"entries":[{"kind":"action","text":"x","sequence":1,"related_sequences":[1]}]}),
        json!({"entries":[{"kind":"summary","text":"x","sequence":1,"section":"goal"}]}),
        json!({"entries":[{"kind":"action","text":"x","sequence":null}]}),
    ]
    .into_iter()
    .enumerate()
    {
        let mut invalid = body.clone();
        invalid
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        assert_eq!(
            request(&mut input, &mut output, submit(10 + i, &invalid)).await["isError"],
            true,
            "{patch}"
        );
    }
    assert!(!shares.draft_status(&source).unwrap().unwrap().ready);
    assert_eq!(matching("waiting", Some("meeting")), 1);
    assert_eq!(matching("captions", None), 0);
    assert_eq!(matching("arrived", None), 0);
    let receipt = request(&mut input, &mut output, submit(30, &body)).await;
    assert_eq!(matching("waiting", None), 0);
    assert_eq!(matching("arrived", Some("meeting")), 1);
    assert_eq!(matching("arrived", Some("education")), 0);
    assert_eq!(matching("completed", None), 0);
    assert_eq!(
        receipt["structuredContent"],
        json!({"received":true,"saved":false}),
        "{receipt}"
    );
    assert_eq!(store.library_backup().unwrap(), before);
    assert!(shares.draft_status(&source).unwrap().unwrap().ready);
    let mut replacement = body.clone();
    replacement["title"] = "다른 초안".into();
    assert_eq!(
        request(&mut input, &mut output, submit(31, &replacement)).await["isError"],
        true
    );
    assert_eq!(
        json!(app.status().unwrap())["shared_library"]["draft_request"]["ready"],
        true
    );
    let public = request(&mut input, &mut output, list(32)).await;
    assert!(
        !public.to_string().contains("검토 중인 초안")
            && !public.to_string().contains("draft_request")
    );
    assert_eq!(
        shares
            .preview_draft(&source, &ticket.request_id)
            .unwrap()
            .title,
        "검토 중인 초안"
    );
    assert!(shares.cancel_draft(&source, "wrong", true).is_err());
    // A waiting-state cancellation must not discard an arrival between polls.
    assert!(shares
        .cancel_draft(&source, &ticket.request_id, false)
        .is_err());
    assert!(shares.preview_draft(&source, &ticket.request_id).is_ok());
    shares
        .cancel_draft(&source, &ticket.request_id, true)
        .unwrap();
    assert!(shares.preview_draft(&source, &ticket.request_id).is_err());
    assert_eq!(matching("captions", None), 1);
    let other = shares.request_draft(&source, None).unwrap();
    assert_eq!(matching("waiting", None), 1);
    assert_eq!(matching("waiting", Some("meeting")), 0);
    assert_ne!(other.request_id, ticket.request_id);
    assert_eq!(
        request(&mut input, &mut output, submit(33, &body)).await["isError"],
        true
    );
    body["request_id"] = other.request_id.into();
    // A replacement request on the same grant cannot inherit completed reads.
    assert_eq!(
        request(&mut input, &mut output, submit(134, &body)).await["isError"],
        true
    );
    let whole = request(
        &mut input,
        &mut output,
        get(135, json!({"number":n,"revision":r})),
    )
    .await;
    assert_eq!(
        whole["structuredContent"]["session"]["captions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        request(&mut input, &mut output, submit(138, &body)).await["structuredContent"]["received"],
        true
    );
    app.revoke_library();
    app.share_library(store.clone(), n, r).await.unwrap();
    assert!(shares.draft_status(&source).unwrap().is_none());
    assert_eq!(
        request(&mut input, &mut output, submit(34, &body)).await["isError"],
        true
    );
    let edit = |base| EditTarget {
        number: n,
        revision: r,
        base,
    };
    store
        .change_caption(
            edit(0),
            1,
            CaptionChange::Edit {
                text: "점검은 화요일입니다.".into(),
            },
        )
        .unwrap();
    app.share_library_with(
        store.clone(),
        n,
        r,
        AgentOptions {
            correction: Some(1),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let target = DraftTarget {
        view_id: Some(
            app.status()
                .unwrap()
                .shared_library
                .unwrap()
                .view
                .unwrap()
                .id,
        ),
        ..source
    };
    let ticket = shares.request_draft(&target, None).unwrap();
    body["request_id"] = ticket.request_id.clone().into();
    assert_eq!(
        request(&mut input, &mut output, submit(35, &body)).await["isError"],
        true
    );
    body["view_id"] = json!(target.view_id);
    assert_eq!(
        request(&mut input, &mut output, submit(36, &body)).await["isError"],
        true
    );
    body["correction"] = 1.into();
    assert_eq!(
        request(&mut input, &mut output, submit(136, &body)).await["isError"],
        true
    );
    let corrected = request(
        &mut input,
        &mut output,
        get(
            137,
            json!({"number":n,"revision":r,"view_id":target.view_id}),
        ),
    )
    .await;
    assert_eq!(
        corrected["structuredContent"]["session"]["captions"][0]["original"],
        "점검은 화요일입니다."
    );
    assert_eq!(
        request(&mut input, &mut output, submit(37, &body)).await["structuredContent"]["received"],
        true
    );
    assert_eq!(matching("arrived", Some("meeting")), 1);
    store
        .change_caption(
            edit(1),
            1,
            CaptionChange::Edit {
                text: "점검은 수요일입니다.".into(),
            },
        )
        .unwrap();
    assert_eq!(matching("arrived", None), 0);
    assert!(shares.preview_draft(&target, &ticket.request_id).is_err());
    assert!(store.note_versions(n, r).unwrap().is_empty());
    app.shutdown().await;
    assert!(shares.draft_status(&target).is_err());
}
#[tokio::test]
async fn meeting_end_approval_publishes_one_request_and_never_replaces_another_grant() {
    use malimana::transcript_store::{CaptionChange, DocumentType, EditTarget, LibrarySharing};
    let tmp = tempfile::tempdir().unwrap();
    let store = TranscriptStore::new(tmp.path().join("end.sqlite3"));
    let item = captions::saved_caption(tmp.path(), &store, "부하 시험을 검토합니다.");
    let other = captions::saved_caption(tmp.path(), &store, "수업입니다.");
    let (n, r) = (item.number, item.revision);
    let mut mcp = Mcp::new(LibrarySharing::default());
    use malimana::transcript_store::DraftApproval;
    let approval = DraftApproval {
        number: n,
        revision: r,
        correction: None,
        document_type: Some(DocumentType::Education),
    };
    assert!(mcp
        .share_and_request(store.clone(), approval)
        .await
        .is_err());
    let access = mcp.enable().await.unwrap();
    let (_proc, mut input, mut output) = session(&access.socket, &access.key).await;
    let list = |id| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"list_shared_library","arguments":{}}});
    assert!(mcp
        .share_and_request(
            store.clone(),
            DraftApproval {
                revision: r + 1,
                ..approval
            }
        )
        .await
        .is_err());
    assert!(mcp
        .share_and_request(
            store.clone(),
            DraftApproval {
                correction: Some(2),
                ..approval
            }
        )
        .await
        .is_err());
    assert_eq!(
        request(&mut input, &mut output, list(2)).await["structuredContent"]["items"],
        json!([])
    );
    mcp.share_and_request(store.clone(), approval)
        .await
        .unwrap();
    let first =
        request(&mut input, &mut output, list(3)).await["structuredContent"]["items"][0].clone();
    assert_eq!(first["draft_request"]["document_type"], "education");
    assert!(first.get("view").is_none());
    assert!(mcp
        .share_and_request(
            store.clone(),
            DraftApproval {
                number: other.number,
                revision: other.revision,
                ..approval
            }
        )
        .await
        .is_err());
    assert!(mcp
        .share_and_request(
            store.clone(),
            DraftApproval {
                document_type: None,
                ..approval
            }
        )
        .await
        .is_err());
    assert_eq!(
        request(&mut input, &mut output, list(4)).await["structuredContent"]["items"],
        json!([first])
    );
    mcp.revoke_library();
    store
        .change_caption(
            EditTarget {
                number: n,
                revision: r,
                base: 0,
            },
            1,
            CaptionChange::Edit {
                text: "성능 시험입니다.".into(),
            },
        )
        .unwrap();
    mcp.share_and_request(
        store.clone(),
        DraftApproval {
            document_type: None,
            correction: Some(1),
            ..approval
        },
    )
    .await
    .unwrap();
    let item =
        request(&mut input, &mut output, list(5)).await["structuredContent"]["items"][0].clone();
    assert_eq!(item["view"]["correction"], 1);
    assert!(item["draft_request"]["request_id"].is_string());
    assert!(item["draft_request"]["document_type"].is_null());
    assert!(store.note_versions(n, r).unwrap().is_empty());
    mcp.shutdown().await;
}
