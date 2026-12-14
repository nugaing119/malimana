//! No edits, scans or history queries while a live capture owns the caption slot.
use super::{db_task, Desktop};
use malimana::transcript_store::{
    CaptionChange, CaptionEdit, CaptionEdits, CaptionIssue, EditTarget, TranscriptStore,
};
use tauri::State;

#[tauri::command]
pub fn technical_glossary(topic: Option<String>) -> Result<&'static str, String> {
    match topic.as_deref() {
        Some("identity") => Ok(include_str!("../resources/identity-glossary.txt")),
        Some("database") => Ok(include_str!("../resources/database-glossary.txt")),
        None | Some("development") => Ok(malimana::transcript_store::TECHNICAL_GLOSSARY),
        _ => Err("용어집 주제를 다시 선택하세요.".into()),
    }
}

#[tauri::command]
pub async fn technical_review(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    target: EditTarget,
    job_id: String,
) -> Result<malimana::transcript_store::TechnicalReview, String> {
    let job = desktop.jobs.postprocess(job_id)?;
    let stop = job.cancel.clone();
    let store = store.inner().clone();
    tokio::task::spawn_blocking(move || store.technical_review(target, &stop))
        .await
        .map_err(|_| "기술 검수를 중단했습니다.")?
}

#[tauri::command]
pub async fn check_technical_line(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    target: EditTarget,
    sequence: u64,
    checked: bool,
) -> Result<(), String> {
    let _permit = desktop.jobs.exclusive()?;
    db_task(store, move |s| {
        s.check_technical_line(target, sequence, checked)
    })
    .await
}

#[tauri::command]
pub async fn caption_edit_version(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
) -> Result<i64, String> {
    let _permit = desktop.jobs.exclusive()?;
    db_task(store, move |s| s.caption_edit_version(number, revision)).await
}

#[tauri::command]
pub async fn caption_edits(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
    at_version: Option<i64>,
) -> Result<CaptionEdits, String> {
    let _permit = desktop.jobs.exclusive()?;
    db_task(store, move |s| match at_version {
        Some(version) => s.caption_edits_at(number, revision, version),
        None => s.caption_edits(number, revision),
    })
    .await
}

#[tauri::command]
pub async fn caption_history(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
    sequence: u64,
    before: Option<i64>,
) -> Result<Vec<CaptionEdit>, String> {
    let _permit = desktop.jobs.exclusive()?;
    db_task(store, move |s| {
        s.caption_history(number, revision, sequence, before)
    })
    .await
}

#[tauri::command]
pub async fn change_caption(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    target: EditTarget,
    sequence: u64,
    change: CaptionChange,
) -> Result<CaptionEdit, String> {
    let _permit = desktop.jobs.exclusive()?;
    db_task(store, move |s| s.change_caption(target, sequence, change)).await
}

#[tauri::command]
pub async fn check_captions(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    target: EditTarget,
    glossary_text: String,
    job_id: String,
) -> Result<Vec<CaptionIssue>, String> {
    let job = desktop.jobs.postprocess(job_id)?;
    let stop = job.cancel.clone();
    let store = store.inner().clone();
    tokio::task::spawn_blocking(move || store.check_captions(target, &glossary_text, &stop))
        .await
        .map_err(|_| "자막 검사가 중단됐습니다.")?
}

#[tauri::command]
pub async fn translate_selected(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    target: EditTarget,
    sequences: Option<Vec<u64>>,
    gap: Option<malimana::live::TranslationGap>,
    glossary_text: String,
    job_id: String,
    progress: tauri::ipc::Channel<(usize, usize)>,
) -> Result<Vec<CaptionEdit>, String> {
    let job = desktop.jobs.postprocess(job_id)?;
    let notify = move |a, b| {
        let _ = progress.send((a, b));
    };
    match (sequences, gap) {
        (Some(sequences), None) => {
            store
                .translate_selected(
                    &desktop.core,
                    target,
                    sequences,
                    &glossary_text,
                    job,
                    notify,
                )
                .await
        }
        (None, Some(gap)) => {
            store
                .retry_caption_gaps(&desktop.core, target, gap, &glossary_text, job, notify)
                .await
        }
        _ => Err("재번역 범위를 하나만 선택하세요.".into()),
    }
}

#[derive(serde::Serialize)]
pub struct QualityReview {
    flags: Vec<malimana::transcript_store::CaptionQuality>,
    suggestions: Vec<malimana::transcript_store::TermSuggestion>,
}

#[tauri::command]
pub async fn caption_quality(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    target: EditTarget,
    job_id: String,
) -> Result<QualityReview, String> {
    let job = desktop.jobs.postprocess(job_id)?;
    let stop = job.cancel.clone();
    let store = store.inner().clone();
    tokio::task::spawn_blocking(move || {
        let flags = store.caption_quality(target, &stop)?;
        let suggestions = if target.base > 0 {
            store
                .term_suggestions(target, &stop)
                .map_err(|e| e.to_string())?
        } else {
            vec![]
        };
        Ok(QualityReview { flags, suggestions })
    })
    .await
    .map_err(|_| "자막 점검을 중단했습니다.")?
}
