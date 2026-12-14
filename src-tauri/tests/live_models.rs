use malimana::{AppCore, EngineFiles, Rest, TranslationRequest};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};

#[tokio::test]
#[ignore = "requires the three prepared GGUF models and local llama-server"]
async fn rest_uses_the_model_selected_by_the_desktop_core() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let prefs = tempfile::tempdir().unwrap();
    let core = Arc::new(AppCore::with_preferences(
        Some(EngineFiles {
            executable: root.join("engine/llama-server"),
            model: root.join("models/Qwen3.5-4B-Q4_K_M.gguf"),
        }),
        Some(prefs.path().join("model")),
    ));
    let mut rest = Rest::default();
    let access = rest.enable(core.clone()).await.unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let mut previous = None;
    for size in ["4B", "9B", "2B"] {
        let name = format!("Qwen3.5-{size}-Q4_K_M.gguf");
        core.select_model(&name).await.unwrap();
        let payload = json!({"text":"Keep the original file.","direction":"en-ko"});
        let ui_request: TranslationRequest = serde_json::from_value(payload.clone()).unwrap();
        let from_ui = core
            .translate(ui_request)
            .await
            .map_err(|e| e.message())
            .unwrap();
        let from_rest: Value = client
            .post(format!("{}/v1/translate", access.url))
            .bearer_auth(&access.key)
            .json(&payload)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(from_ui.model, name);
        eprintln!(
            "{size}: first translation with verified fingerprint in {} ms",
            from_ui.elapsed_ms
        );
        assert_eq!(from_rest["model"], name);
        let expected_hash = match size {
            "2B" => "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223",
            "4B" => "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
            "9B" => "03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8",
            _ => unreachable!(),
        };
        assert_eq!(from_ui.model_sha256, expected_hash);
        assert_eq!(from_rest["model_sha256"], expected_hash);
        assert_eq!(from_rest["prompt_sha256"], from_ui.prompt_sha256);
        assert_eq!(from_rest["runtime_version"], "llama.cpp b13032");
        assert_eq!(from_rest["worker_pid"], from_ui.worker_pid);
        assert!(!from_rest["translation"].as_str().unwrap().is_empty());
        assert_ne!(previous, Some(from_ui.worker_pid));
        previous = Some(from_ui.worker_pid);
    }
    rest.disable().await;
    core.shutdown().await;
}
