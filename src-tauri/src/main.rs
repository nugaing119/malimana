mod app_updates;
mod caption_overlay;
mod close;
mod edit_tools;
mod library_tools;
mod maintenance;
#[cfg(target_os = "macos")]
mod power;
mod selection;
use malimana::history::{Cursor, History, HistoryError, Record, Snapshot};
use malimana::live::{
    AppleSpeechStatus, AudioInput, CaptureSource, GlossaryCandidateEvidence, LiveDirection,
    LiveEngine, LiveHistory, LiveSetupStatus, LiveTranslation, SavedCaption, SavedSession,
    SessionSummary, SubtitleEvent, WhisperTranslator,
};
use malimana::mcp::{Mcp, McpAccess};
use malimana::model_install::{ModelDownloads, ModelId, ModelInstallStatus, TranslationModelId};
use malimana::openai::{OpenAi, Settings as OpenAiSettings, Status as OpenAiStatus};
use malimana::transcript_store::{
    CaptionExportFormat, CaptionSaveReceipt, LibraryCaptionCursor, LibraryCaptionPage,
    LibraryCitation, LibraryCitationResolution, LibraryCursor, LibraryItem, LibrarySharing,
    LibrarySnapshot, TranscriptStore,
};
use malimana::{Access, AppCore, EngineFiles, Rest, Translation, TranslationRequest};
use std::sync::Arc;
use tauri::{Manager, State};
use tokio::sync::Mutex;

const DEVELOPMENT_APP_ID: &str = "app.malimana.desktop.dev";

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct AudioFolder {
    token: String,
    display_path: std::path::PathBuf,
}

struct Desktop {
    core: Arc<AppCore>,
    model_downloads: ModelDownloads,
    model_directory: std::path::PathBuf,
    rest: Mutex<Rest>,
    mcp: Mutex<Mcp>,
    mcp_directory: std::path::PathBuf,
    library_sharing: LibrarySharing,
    jobs: malimana::transcript_store::CaptionJobs,
    audio_folder: Mutex<Option<AudioFolder>>,
    last_audio: Arc<std::sync::Mutex<Option<std::path::PathBuf>>>,
}

async fn db_task<S: Clone + Send + Sync + 'static, T: Send + 'static>(
    store: State<'_, S>,
    work: impl FnOnce(S) -> Result<T, HistoryError> + Send + 'static,
) -> Result<T, String> {
    let store = store.inner().clone();
    tokio::task::spawn_blocking(move || work(store))
        .await
        .map_err(|_| "기록 작업이 중단됐습니다.".to_owned())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[tauri::command]
fn live_setup_status(service: State<'_, Arc<LiveTranslation>>) -> LiveSetupStatus {
    service.setup_status()
}

#[tauri::command]
fn model_install_status(
    state: State<'_, Desktop>,
    live: State<'_, Arc<LiveTranslation>>,
) -> ModelInstallStatus {
    let models: Vec<_> = live
        .caption_model_availability()
        .into_iter()
        .chain(
            TranslationModelId::ALL.map(|model| state.core.translation_model_availability(model)),
        )
        .collect();
    ModelInstallStatus {
        managed: models
            .iter()
            .map(|m| m.model)
            .filter(|m| m.managed(&state.model_directory))
            .collect(),
        models,
        job: state.model_downloads.status(),
    }
}

#[tauri::command]
async fn install_model(
    state: State<'_, Desktop>,
    live: State<'_, Arc<LiveTranslation>>,
    model: ModelId,
) -> Result<(), String> {
    let availability = match model {
        ModelId::Caption(model) => live.model_availability(model),
        ModelId::Translation(model) => state.core.translation_model_availability(model),
    };
    if !availability.runtime_ready {
        return Err("이 모델의 실행기를 먼저 준비해 주세요.".into());
    }
    if availability.installed {
        return Ok(());
    }
    state.model_downloads.start(model, &state.model_directory)
}

#[tauri::command]
fn cancel_model_install(state: State<'_, Desktop>) {
    state.model_downloads.cancel();
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum PrivacyPane {
    Microphone,
    System,
    Accessibility,
}

#[tauri::command]
async fn open_privacy_settings(pane: PrivacyPane) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let target = match pane {
            PrivacyPane::Microphone => "Privacy_Microphone",
            PrivacyPane::System => "Privacy_ScreenCapture",
            PrivacyPane::Accessibility => "Privacy_Accessibility",
        };
        let url = format!("x-apple.systempreferences:com.apple.preference.security?{target}");
        let opened = tokio::process::Command::new("/usr/bin/open")
            .arg(url)
            .status()
            .await;
        if opened.is_ok_and(|status| status.success()) {
            Ok(())
        } else {
            Err(
                "시스템 설정을 열지 못했습니다. 개인정보 보호 및 보안에서 직접 확인해 주세요."
                    .into(),
            )
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pane;
        Err("시스템 설정 바로가기는 macOS에서 지원합니다.".into())
    }
}

#[tauri::command]
async fn apple_speech_status(
    service: State<'_, Arc<LiveTranslation>>,
    direction: Option<LiveDirection>,
    translation_only: Option<bool>,
) -> Result<AppleSpeechStatus, String> {
    let live = service.inner().clone();
    let direction = direction.unwrap_or(LiveDirection::KoreanOnly);
    Ok(if translation_only == Some(true) {
        live.apple_translation_status(direction).await
    } else {
        live.apple_speech_status(direction).await
    })
}

#[tauri::command]
fn validate_live_glossary(text: String) -> Result<(), String> {
    LiveTranslation::validate_glossary(&text)
}

#[tauri::command]
async fn pick_audio_folder(desktop: State<'_, Desktop>) -> Result<Option<AudioFolder>, String> {
    let Some(folder) = rfd::AsyncFileDialog::new()
        .set_title("이번 자막의 M4A 녹음을 저장할 폴더 선택")
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    let selection = AudioFolder {
        token: uuid::Uuid::new_v4().to_string(),
        display_path: folder.path().to_owned(),
    };
    *desktop.audio_folder.lock().await = Some(selection.clone());
    Ok(Some(selection))
}

#[tauri::command]
async fn reveal_last_audio(desktop: State<'_, Desktop>) -> Result<(), String> {
    let file = desktop
        .last_audio
        .lock()
        .unwrap()
        .clone()
        .ok_or("저장한 녹음이 없습니다.")?;
    if tokio::fs::metadata(&file).await.is_ok()
        && tokio::process::Command::new("/usr/bin/open")
            .arg("-R")
            .arg(file)
            .status()
            .await
            .is_ok_and(|s| s.success())
    {
        return Ok(());
    }
    Err("파일이 이동되었거나 Finder에서 열 수 없습니다.".into())
}

#[tauri::command]
async fn start_live_translation(
    desktop: State<'_, Desktop>,
    service: State<'_, Arc<LiveTranslation>>,
    source: CaptureSource,
    direction: LiveDirection,
    engine: Option<LiveEngine>,
    whisper_translator: Option<WhisperTranslator>,
    glossary_text: Option<String>,
    glossary_hints: Option<bool>,
    events: tauri::ipc::Channel<SubtitleEvent>,
    store: State<'_, TranscriptStore>,
    save_on_stop: Option<bool>,
    audio_token: Option<String>,
) -> Result<u64, String> {
    let permit = desktop.jobs.live().await?;
    let selection = desktop.audio_folder.lock().await.take();
    let folder = match audio_token {
        Some(token) => Some(
            selection
                .filter(|choice| choice.token == token)
                .ok_or("녹음 폴더를 다시 선택하세요.")?
                .display_path,
        ),
        None => None,
    };
    let last = desktop.last_audio.clone();
    let archive = save_on_stop.unwrap_or(false).then(|| {
        malimana::live::AutoArchive::new(store.inner().clone(), desktop.library_sharing.clone())
    });
    service.inner().start_archiving(
        desktop.core.clone(),
        source,
        direction,
        engine,
        whisper_translator.unwrap_or_default(),
        glossary_text.as_deref(),
        glossary_hints.unwrap_or(true),
        permit,
        archive,
        folder,
        move |event| {
            if let SubtitleEvent::AudioSaved { path, .. } = &event {
                *last.lock().unwrap() = Some(path.clone());
            }
            events.send(event).is_ok()
        },
    )
}

#[tauri::command]
fn stop_live_translation(service: State<'_, Arc<LiveTranslation>>, token: u64) {
    service.stop(token);
}

#[tauri::command]
fn set_live_paused(
    service: State<'_, Arc<LiveTranslation>>,
    token: u64,
    paused: bool,
) -> Result<(), String> {
    service.set_paused(token, paused)
}

#[tauri::command]
async fn remove_model(state: State<'_, Desktop>, model: ModelId) -> Result<(), String> {
    let _permit = state.jobs.exclusive()?;
    state
        .core
        .remove_installed_model(&state.model_downloads, model, &state.model_directory)
        .await
}

#[tauri::command]
async fn unfinished_sessions(
    store: State<'_, LiveHistory>,
    desktop: State<'_, Desktop>,
) -> Result<Vec<SessionSummary>, String> {
    let _permit = desktop.jobs.exclusive()?;
    db_task(store, |s| s.unfinished()).await
}

#[tauri::command]
async fn recover_session(
    id: String,
    history: State<'_, LiveHistory>,
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
) -> Result<CaptionSaveReceipt, String> {
    let _permit = desktop.jobs.exclusive()?;
    let history = history.inner().clone();
    let store = store.inner().clone();
    desktop
        .library_sharing
        .change(move || {
            let receipt = history.recover_to_library(&store, &id)?;
            let (number, revision) = (receipt.item.number, receipt.item.revision);
            Ok((receipt, number, Some(revision)))
        })
        .await
}

#[tauri::command]
fn preview_caption_term(
    text: String,
    original: String,
    heard: String,
    direction: LiveDirection,
) -> Result<String, String> {
    LiveTranslation::preview_glossary(&text, &original, direction, &heard)
}

#[tauri::command]
async fn caption_refinements(
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
) -> Result<Vec<malimana::transcript_store::RefinementEdition>, String> {
    db_task(store, move |store| {
        store.refinement_editions(number, revision)
    })
    .await
}

#[tauri::command]
async fn refined_caption_lines(
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
    edition: i64,
) -> Result<Vec<malimana::transcript_store::RefinedLine>, String> {
    db_task(store, move |store| {
        store.refined_lines(number, revision, edition)
    })
    .await
}

#[tauri::command]
async fn refine_captions(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
    glossary_text: String,
    job_id: String,
    progress: tauri::ipc::Channel<(usize, usize)>,
) -> Result<malimana::transcript_store::RefinementEdition, String> {
    let job = desktop.jobs.postprocess(job_id)?;
    store
        .refine_captions(
            &desktop.core,
            number,
            revision,
            &glossary_text,
            job,
            move |part, total| {
                let _ = progress.send((part, total));
            },
        )
        .await
}

#[tauri::command]
fn cancel_caption_job(desktop: State<'_, Desktop>, job_id: String) {
    desktop.jobs.cancel(&job_id);
}

#[tauri::command]
async fn list_live_sessions(
    store: State<'_, LiveHistory>,
    cursor: Option<Cursor>,
) -> Result<Vec<SessionSummary>, String> {
    db_task(store, move |s| s.list(cursor.as_ref())).await
}

#[tauri::command]
async fn live_caption_rank(
    store: State<'_, LiveHistory>,
    id: String,
    sequence: u64,
    observed: u32,
) -> Result<u32, String> {
    db_task(store, move |s| s.caption_rank(&id, sequence, observed)).await
}

#[tauri::command]
async fn live_caption_page(
    store: State<'_, LiveHistory>,
    id: String,
    offset: u32,
) -> Result<Vec<SavedCaption>, String> {
    db_task(store, move |s| s.caption_page(&id, offset)).await
}

#[derive(serde::Serialize)]
struct LocalCaptionHistory {
    #[serde(flatten)]
    session: SavedSession,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    spellings: std::collections::BTreeMap<u64, String>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    boundary_checks: std::collections::BTreeMap<u64, u64>,
}

#[tauri::command]
async fn open_live_session(
    store: State<'_, LiveHistory>,
    id: String,
    with_spellings: Option<bool>,
) -> Result<LocalCaptionHistory, String> {
    db_task(store, move |s| {
        let session = s.open(&id)?;
        let spellings = if with_spellings == Some(true) {
            s.spellings(&id)?
        } else {
            Default::default()
        };
        let boundary_checks = if with_spellings == Some(true) {
            s.boundary_checks(&id)?
        } else {
            Default::default()
        };
        Ok(LocalCaptionHistory {
            session,
            spellings,
            boundary_checks,
        })
    })
    .await
}

#[tauri::command]
async fn list_library(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    query: String,
    cursor: Option<LibraryCursor>,
    filter: Option<malimana::transcript_store::LibraryFilter>,
) -> Result<Vec<malimana::transcript_store::Listed>, String> {
    let sharing = desktop.library_sharing.clone();
    db_task(store, move |s| {
        let filter = filter.unwrap_or_default().with_active_draft(&sharing)?;
        s.find_records(&query, cursor.as_ref(), &filter)
    })
    .await
}

#[tauri::command]
async fn search_library_captions(
    desktop: State<'_, Desktop>,
    filter: Option<malimana::transcript_store::LibraryFilter>,
    store: State<'_, TranscriptStore>,
    query: String,
    cursor: Option<LibraryCaptionCursor>,
) -> Result<LibraryCaptionPage, String> {
    let sharing = desktop.library_sharing.clone();
    db_task(store, move |s| {
        let filter = filter.unwrap_or_default().with_active_draft(&sharing)?;
        s.search_filtered_captions(&query, cursor, &filter)
    })
    .await
}

#[tauri::command]
async fn save_live_to_library(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    history: State<'_, LiveHistory>,
    id: String,
) -> Result<CaptionSaveReceipt, String> {
    let history = history.inner().clone();
    let store = store.inner().clone();
    desktop
        .library_sharing
        .change(move || {
            let receipt = store.save_live_captions(&history, &id)?;
            let (number, revision) = (receipt.item.number, receipt.item.revision);
            Ok((receipt, number, Some(revision)))
        })
        .await
}

#[tauri::command]
async fn finished_caption_summary(
    history: State<'_, LiveHistory>,
    id: String,
) -> Result<malimana::live::FinishedSummary, String> {
    db_task(history, move |history| history.finished_summary(&id)).await
}

#[tauri::command]
async fn live_save_receipt(
    store: State<'_, TranscriptStore>,
    history: State<'_, LiveHistory>,
    id: String,
) -> Result<Option<CaptionSaveReceipt>, String> {
    let history = history.inner().clone();
    db_task(store, move |s| s.live_save_receipt(&history, &id)).await
}

#[tauri::command]
async fn open_library_live(
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: Option<i64>,
) -> Result<LibrarySnapshot, String> {
    db_task(store, move |s| s.live_library_snapshot(number, revision)).await
}

#[tauri::command]
async fn export_library_captions(
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
    format: CaptionExportFormat,
    input: Option<AudioInput>,
    file_stem: String,
) -> Result<Option<String>, String> {
    let Some(path) = library_tools::export_destination(&file_stem, format.extension()).await?
    else {
        return Ok(None);
    };
    db_task(store, move |store| {
        let snapshot = store.live_library_snapshot(number, Some(revision))?;
        let marks = store.marked_library(number, revision)?;
        let saved = snapshot.export_marked_captions(format, &path, input, &marks)?;
        Ok(Some(library_tools::saved_filename(&saved)))
    })
    .await
}

#[tauri::command]
async fn resolve_library_citation(
    store: State<'_, TranscriptStore>,
    citation: LibraryCitation,
    accepted_revision: Option<i64>,
) -> Result<LibraryCitationResolution, String> {
    db_task(store, move |s| {
        s.resolve_library_citation(citation, accepted_revision)
    })
    .await
}

#[tauri::command]
async fn validate_library_glossary_evidence(
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
    candidates: Vec<GlossaryCandidateEvidence>,
    glossary_text: Option<String>,
) -> Result<(), String> {
    let store = store.inner().clone();
    tokio::task::spawn_blocking(move || {
        if let Some(text) = glossary_text {
            LiveTranslation::validate_glossary(&text)?;
        }
        store.validate_live_glossary_evidence(number, revision, &candidates)
    })
    .await
    .map_err(|_| "보관함 발언 확인이 중단됐습니다.".to_owned())?
}

#[tauri::command]
async fn rename_library_item(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    number: i64,
    title: String,
) -> Result<LibraryItem, String> {
    let store = store.inner().clone();
    desktop
        .library_sharing
        .change(move || {
            let item = store.rename_live_library_item(number, &title)?;
            let revision = item.revision;
            Ok((item, number, Some(revision)))
        })
        .await
}

#[tauri::command]
async fn remove_library_live(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
) -> Result<(), String> {
    let permit = desktop.jobs.exclusive().ok();
    let store = store.inner().clone();
    desktop
        .library_sharing
        .change(move || {
            if let Some(_guard) = permit {
                store.trash_record(number, revision)?;
            } else {
                store.trash_unedited_record(number, revision)?;
            }
            Ok(((), number, None))
        })
        .await
}

#[tauri::command]
async fn delete_live_session(
    desktop: State<'_, Desktop>,
    store: State<'_, LiveHistory>,
    archive: State<'_, TranscriptStore>,
    id: String,
) -> Result<(), String> {
    let _permit = desktop.jobs.exclusive()?;
    let archive = archive.inner().clone();
    db_task(store, move |s| {
        s.delete(&id)?;
        archive.forget_unarchived_preferences(&id)
    })
    .await
}

#[tauri::command]
async fn save_history(
    store: State<'_, History>,
    item: Snapshot,
    revision: Option<i64>,
) -> Result<Record, String> {
    db_task(store, move |h| h.save(&item, revision)).await
}

#[tauri::command]
async fn search_history(
    store: State<'_, History>,
    query: String,
    cursor: Option<malimana::history::Cursor>,
) -> Result<Vec<Record>, String> {
    db_task(store, move |h| h.search(query.trim(), cursor.as_ref())).await
}

#[tauri::command]
async fn delete_history(
    store: State<'_, History>,
    id: String,
    revision: i64,
) -> Result<(), String> {
    db_task(store, move |h| h.delete(&id, revision)).await
}

#[tauri::command]
async fn models(state: State<'_, Desktop>) -> Result<malimana::ModelChoices, String> {
    Ok(state.core.models().await)
}

#[tauri::command]
async fn select_model(state: State<'_, Desktop>, name: String) -> Result<(), String> {
    state.core.select_model(&name).await
}

#[tauri::command]
async fn select_text_model(state: State<'_, Desktop>, name: Option<String>) -> Result<(), String> {
    state.core.select_text_model(name.as_deref()).await
}

#[tauri::command]
async fn translate(
    state: State<'_, Desktop>,
    request: TranslationRequest,
) -> Result<Translation, String> {
    state
        .core
        .translate(request)
        .await
        .map_err(|err| err.message().to_owned())
}

async fn openai_configuration(
    state: State<'_, Desktop>,
    change: impl FnOnce(OpenAi) -> Result<OpenAiStatus, String> + Send + 'static,
) -> Result<OpenAiStatus, String> {
    let provider = state.core.openai().clone();
    tokio::task::spawn_blocking(move || change(provider))
        .await
        .map_err(|_| "OpenAI 설정 작업이 중단됐습니다.".to_owned())?
}

#[tauri::command]
fn openai_preferences(state: State<'_, Desktop>) -> OpenAiSettings {
    state.core.openai().settings()
}

#[tauri::command]
async fn openai_status(state: State<'_, Desktop>) -> Result<OpenAiStatus, String> {
    openai_configuration(state, |provider| provider.status()).await
}

#[tauri::command]
async fn openai_save_settings(
    state: State<'_, Desktop>,
    settings: OpenAiSettings,
) -> Result<OpenAiStatus, String> {
    openai_configuration(state, move |provider| provider.save_settings(settings)).await
}

#[tauri::command]
async fn openai_set_key(
    state: State<'_, Desktop>,
    key: Option<String>,
) -> Result<OpenAiStatus, String> {
    openai_configuration(state, move |provider| provider.save_key(key)).await
}

#[tauri::command]
async fn rest_status(state: State<'_, Desktop>) -> Result<Option<Access>, String> {
    Ok(state.rest.lock().await.status())
}

#[tauri::command]
async fn set_rest(state: State<'_, Desktop>, enabled: bool) -> Result<Option<Access>, String> {
    let mut rest = state.rest.lock().await;
    if enabled {
        Ok(Some(rest.enable(state.core.clone()).await?))
    } else {
        rest.disable().await;
        Ok(None)
    }
}

#[derive(serde::Deserialize)]
struct LibraryShareSelection {
    #[serde(default)]
    options: malimana::transcript_store::AgentOptions,
    number: i64,
    revision: i64,
}

#[tauri::command]
async fn set_library_rest_share(
    state: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    selection: Option<LibraryShareSelection>,
) -> Result<Option<Access>, String> {
    let mut rest = state.rest.lock().await;
    if let Some(selection) = selection {
        rest.share_library_with(
            store.inner().clone(),
            selection.number,
            selection.revision,
            selection.options,
        )
        .await?;
    } else {
        rest.revoke_library();
    }
    Ok(rest.status())
}

#[derive(serde::Serialize)]
struct DesktopMcpAccess {
    #[serde(flatten)]
    access: McpAccess,
    executable: std::path::PathBuf,
}

fn desktop_mcp_access(access: Option<McpAccess>) -> Result<Option<DesktopMcpAccess>, String> {
    access
        .map(|access| {
            let executable =
                std::env::current_exe().map_err(|_| "Malimana 실행 경로를 찾지 못했습니다.")?;
            Ok(DesktopMcpAccess { access, executable })
        })
        .transpose()
}

use malimana::transcript_store::{
    DocumentType, DraftApproval, DraftRequest, DraftTarget, IncomingDraft,
};

async fn draft_operation<T: Send + 'static>(
    state: &Desktop,
    task: impl FnOnce(LibrarySharing) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let library = state.library_sharing.clone();
    tokio::task::spawn_blocking(move || task(library))
        .await
        .map_err(|_| "초안 처리가 중단됐습니다.".to_owned())?
}

// Only the local desktop can start, inspect and discard a draft request.
// MCP exposes just the pending request metadata and a one-way submission.
#[tauri::command]
async fn share_and_request_draft(
    state: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    approval: DraftApproval,
) -> Result<Option<DesktopMcpAccess>, String> {
    let _guard = state.jobs.exclusive()?;
    let mut mcp = state.mcp.lock().await;
    mcp.share_and_request(store.inner().clone(), approval)
        .await?;
    desktop_mcp_access(mcp.status())
}

#[tauri::command]
async fn request_library_draft(
    state: State<'_, Desktop>,
    target: DraftTarget,
    document_type: Option<DocumentType>,
) -> Result<DraftRequest, String> {
    let _guard = state.jobs.exclusive()?;
    draft_operation(&state, move |library| {
        library.request_draft(&target, document_type)
    })
    .await
}
#[tauri::command]
async fn library_draft_status(
    state: State<'_, Desktop>,
    target: DraftTarget,
) -> Result<Option<DraftRequest>, String> {
    draft_operation(&state, move |library| library.draft_status(&target)).await
}
#[tauri::command]
async fn preview_library_draft(
    state: State<'_, Desktop>,
    target: DraftTarget,
    request_id: String,
) -> Result<IncomingDraft, String> {
    draft_operation(&state, move |library| {
        library.preview_draft(&target, &request_id)
    })
    .await
}
#[tauri::command]
async fn cancel_library_draft(
    state: State<'_, Desktop>,
    target: DraftTarget,
    request_id: String,
    expected_ready: bool,
) -> Result<(), String> {
    draft_operation(&state, move |library| {
        library.cancel_draft(&target, &request_id, expected_ready)
    })
    .await
}

#[tauri::command]
async fn mcp_status(state: State<'_, Desktop>) -> Result<Option<DesktopMcpAccess>, String> {
    desktop_mcp_access(
        state
            .mcp
            .lock()
            .await
            .resume_link(&state.mcp_directory)
            .await?,
    )
}

#[tauri::command]
async fn set_mcp(
    state: State<'_, Desktop>,
    enabled: bool,
    reconnect: Option<bool>,
) -> Result<Option<DesktopMcpAccess>, String> {
    let mut mcp = state.mcp.lock().await;
    if enabled {
        let access = if reconnect.unwrap_or(false) {
            mcp.enable_link(&state.mcp_directory).await?
        } else {
            mcp.enable().await?
        };
        desktop_mcp_access(Some(access))
    } else {
        mcp.disable().await?;
        Ok(None)
    }
}

#[tauri::command]
async fn set_library_mcp_share(
    state: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    selection: Option<LibraryShareSelection>,
) -> Result<Option<DesktopMcpAccess>, String> {
    let mut mcp = state.mcp.lock().await;
    if let Some(selection) = selection {
        mcp.share_library_with(
            store.inner().clone(),
            selection.number,
            selection.revision,
            selection.options,
        )
        .await?;
    } else {
        mcp.revoke_library();
    }
    desktop_mcp_access(mcp.status())
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    match args.next().as_deref().and_then(std::ffi::OsStr::to_str) {
        #[cfg(unix)]
        Some("--mcp-link") => std::process::exit(malimana::mcp::run_linked(args.next())),
        Some("--mcp") => std::process::exit(malimana::mcp::run_stdio(args.next())),
        _ => {}
    }
    let app = tauri::Builder::default()
        .manage(close::CloseHandler::default())
        .on_page_load(|webview, payload| {
            if tauri::is_dev()
                && webview.app_handle().config().identifier == DEVELOPMENT_APP_ID
                && matches!(payload.event(), tauri::webview::PageLoadEvent::Started)
            {
                // A full reload replaces the page that owns the live stop token.
                let _ = webview
                    .app_handle()
                    .run_on_main_thread(caption_overlay::reset);
                if let Some(live) = webview.try_state::<Arc<LiveTranslation>>() {
                    let live = live.inner().clone();
                    tauri::async_runtime::spawn(async move { live.shutdown().await });
                }
            }
        })
        .setup(|app| {
            #[cfg(target_os = "macos")]
            close::install_quit_guard(app.handle())?;
            let development_assets = (tauri::is_dev()
                && app.config().identifier == DEVELOPMENT_APP_ID)
                .then(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local"));
            let resources = if let Some(assets) = &development_assets {
                if let Some(window) = app.get_webview_window("main") {
                    window.set_title("Malimana · 개발 모드")?;
                }
                assets.clone()
            } else {
                app.path().resource_dir()?
            };
            let exe = std::env::current_exe()?;
            let folder = development_assets.as_deref().or_else(|| {
                exe.ancestors()
                    .find(|p| p.extension().is_some_and(|e| e == "app"))
                    .and_then(|p| p.parent())
            });
            let model = folder
                .unwrap_or(&resources)
                .join("models")
                .join(TranslationModelId::Qwen4B.name());
            let models_dir = folder.unwrap_or(&resources).join("models/whisper");
            let install_directory = if let Some(assets) = &development_assets {
                assets.join("models")
            } else {
                app.path().app_local_data_dir()?.join("models")
            };
            let cloud = OpenAi::for_desktop(
                app.path().app_config_dir()?.join("openai.json"),
                app.config().identifier.clone(),
            );
            let live_history = LiveHistory::new(
                app.path()
                    .app_local_data_dir()?
                    .join("live-captions.sqlite3"),
            );
            let live = Arc::new(
                LiveTranslation::new(
                    resources.join("engine/asr/whisper-live"),
                    models_dir.join("ggml-small-q5_1.bin"),
                    live_history.clone(),
                )
                .with_model_install_directory(install_directory.clone())
                .with_bundled_model_directory(resources.join("models")),
            );
            #[cfg(target_os = "macos")]
            power::observe(&live);
            app.manage(live);
            app.manage(live_history);
            let core = AppCore::with_preferences(
                Some(EngineFiles {
                    model,
                    executable: resources.join("engine/llama-server"),
                }),
                Some(app.path().app_config_dir()?.join("translation-model")),
            )
            .with_model_install_directory(install_directory.clone())
            .with_bundled_model_directory(resources.join("models"))
            .with_text_preference(app.path().app_config_dir()?.join("text-translation-model"))
            .with_openai(cloud);
            let core = Arc::new(core);
            app.manage(selection::SelectionTranslation::new(
                core.clone(),
                app.path().app_config_dir()?.join("selection-translation"),
            ));
            let rest = Rest::default();
            let library_sharing = rest.library_sharing();
            let mcp = Mcp::new(library_sharing.clone());
            app.manage(Desktop {
                core,
                model_downloads: ModelDownloads::default(),
                model_directory: install_directory,
                rest: Mutex::new(rest),
                mcp: Mutex::new(mcp),
                mcp_directory: app.path().app_local_data_dir()?.join("local-mcp"),
                library_sharing,
                jobs: Default::default(),
                audio_folder: Default::default(),
                last_audio: Default::default(),
            });
            app.manage(History::new(
                app.path()
                    .app_local_data_dir()?
                    .join("translations.sqlite3"),
            ));
            app.manage(TranscriptStore::new(
                app.path().app_local_data_dir()?.join("transcripts.sqlite3"),
            ));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            caption_overlay::open_caption_overlay,
            caption_overlay::update_caption_overlay,
            caption_overlay::close_caption_overlay,
            caption_overlay::bind_caption_shortcuts,
            caption_overlay::unbind_caption_shortcuts,
            caption_overlay::toggle_caption_mouse,
            translate,
            openai_preferences,
            openai_status,
            openai_save_settings,
            openai_set_key,
            selection::selection_status,
            selection::set_selection_translation,
            rest_status,
            set_library_rest_share,
            mcp_status,
            share_and_request_draft,
            request_library_draft,
            library_draft_status,
            preview_library_draft,
            cancel_library_draft,
            set_mcp,
            set_library_mcp_share,
            set_rest,
            models,
            select_model,
            select_text_model,
            save_history,
            search_history,
            delete_history,
            live_setup_status,
            maintenance::storage_status,
            maintenance::clean_model_temps,
            maintenance::caption_permissions,
            maintenance::backup_before_update,
            maintenance::load_web_backup,
            model_install_status,
            install_model,
            cancel_model_install,
            remove_model,
            unfinished_sessions,
            recover_session,
            preview_caption_term,
            caption_refinements,
            refined_caption_lines,
            refine_captions,
            cancel_caption_job,
            app_version,
            app_updates::compare_update_zip,
            open_privacy_settings,
            apple_speech_status,
            validate_live_glossary,
            pick_audio_folder,
            reveal_last_audio,
            start_live_translation,
            stop_live_translation,
            set_live_paused,
            list_live_sessions,
            open_live_session,
            live_caption_page,
            live_caption_rank,
            list_library,
            edit_tools::technical_glossary,
            edit_tools::technical_review,
            edit_tools::check_technical_line,
            edit_tools::caption_edit_version,
            edit_tools::caption_edits,
            edit_tools::caption_quality,
            edit_tools::caption_history,
            edit_tools::change_caption,
            edit_tools::check_captions,
            edit_tools::translate_selected,
            library_tools::caption_roster,
            library_tools::save_caption_roster,
            library_tools::caption_bookmarks,
            library_tools::set_caption_bookmark,
            library_tools::remember_live_glossary,
            library_tools::meeting_glossary,
            library_tools::set_meeting_glossary,
            library_tools::bookmarked_rows,
            library_tools::note_versions,
            library_tools::save_note,
            library_tools::restore_note,
            library_tools::record_labels,
            library_tools::label_record,
            library_tools::list_trash,
            library_tools::restore_trash,
            library_tools::purge_trash,
            library_tools::backup_library,
            library_tools::import_library,
            library_tools::suggest_export_name,
            library_tools::export_meeting,
            search_library_captions,
            save_live_to_library,
            finished_caption_summary,
            live_save_receipt,
            open_library_live,
            export_library_captions,
            resolve_library_citation,
            validate_library_glossary_evidence,
            rename_library_item,
            remove_library_live,
            delete_live_session,
        ])
        .build(tauri::generate_context!())
        .expect("malimana initialization failed");
    app.run(|app, event| {
        if let tauri::RunEvent::WindowEvent {
            event: tauri::WindowEvent::CloseRequested { api, .. },
            label,
            ..
        } = &event
        {
            if label == "main" {
                api.prevent_close();
                close::request(app);
            }
        }
        if matches!(event, tauri::RunEvent::Exit) {
            caption_overlay::reset();
            app.state::<selection::SelectionTranslation>().stop();
            let state = app.state::<Desktop>();
            tauri::async_runtime::block_on(async {
                state.mcp.lock().await.shutdown().await;
                let live = app.state::<Arc<LiveTranslation>>();
                let _ =
                    tokio::time::timeout(std::time::Duration::from_secs(2), live.shutdown()).await;
                let _ = tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    state.model_downloads.shutdown(),
                )
                .await;
                let _ =
                    tokio::time::timeout(std::time::Duration::from_secs(3), state.jobs.shutdown())
                        .await;
                state.rest.lock().await.disable().await;
                state.core.shutdown().await;
            });
        }
    });
}
