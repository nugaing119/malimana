use malimana::{AppCore, EngineFiles};

#[tokio::test]
async fn selecting_an_installed_model_persists_and_cannot_escape_the_catalog() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["small.gguf", "large.gguf", "download.gguf.part"] {
        std::fs::write(dir.path().join(name), b"GGUF").unwrap();
    }
    let pref = dir.path().join("config/model");
    let make = || {
        AppCore::with_preferences(
            Some(EngineFiles {
                model: dir.path().join("small.gguf"),
                executable: dir.path().join("llama-server"),
            }),
            Some(pref.clone()),
        )
    };
    let core = make();
    let before = core.models().await;
    assert_eq!(before.available, ["large.gguf", "small.gguf"]);
    assert_eq!(before.selected.as_deref(), Some("small.gguf"));
    core.select_model("large.gguf").await.unwrap();
    assert!(core.select_model("../large.gguf").await.is_err());
    assert_eq!(
        make().models().await.selected.as_deref(),
        Some("large.gguf")
    );
    std::fs::remove_file(dir.path().join("large.gguf")).unwrap();
    let missing = make().models().await;
    assert_eq!(missing.selected.as_deref(), Some("large.gguf"));
    assert_eq!(missing.available, ["small.gguf"]);
}

#[tokio::test]
async fn text_tab_selection_persists_separately_from_the_common_model() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["common.gguf", "text.gguf"] {
        std::fs::write(dir.path().join(name), b"GGUF").unwrap();
    }
    let make = || {
        AppCore::with_preferences(
            Some(EngineFiles {
                model: dir.path().join("common.gguf"),
                executable: dir.path().join("llama-server"),
            }),
            Some(dir.path().join("common-pref")),
        )
        .with_text_preference(dir.path().join("text-pref"))
    };
    assert!(make().models().await.text_selected.is_none());
    assert!(make()
        .select_text_model(Some("missing.gguf"))
        .await
        .is_err());
    make().select_text_model(Some("text.gguf")).await.unwrap();
    let reopened = make();
    let selection = reopened.models().await;
    assert_eq!(selection.selected.as_deref(), Some("common.gguf"));
    assert_eq!(selection.text_selected.as_deref(), Some("text.gguf"));
    reopened.select_text_model(None).await.unwrap();
    let cleared = make().models().await;
    assert_eq!(cleared.selected.as_deref(), Some("common.gguf"));
    assert!(cleared.text_selected.is_none());
}
