use super::{db_task, Desktop};
use malimana::{
    minutes::export::ExportTarget,
    transcript_store::{
        Imported, Labels, LibraryItem, NoteBody, NoteView, ReportOptions, TranscriptStore,
        TrashItem,
    },
};
use tauri::State;

#[tauri::command]
pub async fn note_versions(
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
) -> Result<Vec<NoteView>, String> {
    db_task(store, move |s| {
        s.note_versions(number, revision)
            .map(|notes| notes.into_iter().map(NoteView::from).collect())
    })
    .await
}

#[derive(serde::Deserialize)]
pub struct DraftSource {
    correction: Option<i64>,
}

#[tauri::command]
pub async fn save_note(
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
    base: i64,
    body: NoteBody,
    imported: Option<DraftSource>,
) -> Result<NoteView, String> {
    db_task(store, move |s| {
        match imported {
            Some(source) => s.save_imported_note(number, revision, base, body, source.correction),
            None => s.save_note(number, revision, base, body),
        }
        .map(NoteView::from)
    })
    .await
}

#[tauri::command]
pub async fn restore_note(
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
    base: i64,
    edition: i64,
) -> Result<NoteView, String> {
    db_task(store, move |s| {
        s.restore_note(number, revision, base, edition)
            .map(NoteView::from)
    })
    .await
}

#[tauri::command]
pub async fn record_labels(
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
) -> Result<Labels, String> {
    db_task(store, move |s| s.labels(number, revision)).await
}

#[tauri::command]
pub async fn label_record(
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
    labels: Labels,
) -> Result<(), String> {
    db_task(store, move |s| s.label_record(number, revision, labels)).await
}

#[tauri::command]
pub async fn list_trash(store: State<'_, TranscriptStore>) -> Result<Vec<TrashItem>, String> {
    db_task(store, |s| s.trash()).await
}

#[tauri::command]
pub async fn restore_trash(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    number: i64,
) -> Result<LibraryItem, String> {
    let _permit = desktop.jobs.exclusive()?;
    db_task(store, move |s| s.restore_trash(number)).await
}

#[tauri::command]
pub async fn purge_trash(
    live: State<'_, malimana::live::LiveHistory>,
    store: State<'_, TranscriptStore>,
    number: i64,
) -> Result<(), String> {
    let history = live.inner().clone();
    db_task(store, move |s| s.purge_with_history(&history, number)).await
}

#[tauri::command]
pub async fn backup_library(
    store: State<'_, TranscriptStore>,
    desktop: State<'_, Desktop>,
) -> Result<bool, String> {
    let file = rfd::AsyncFileDialog::new()
        .add_filter("JSON", &["json"])
        .set_title("보관함 백업 저장")
        .set_file_name("malimana-library.json")
        .save_file()
        .await;
    let Some(file) = file else { return Ok(false) };
    let target = ExportTarget::document(file.path(), "json")?;
    let _guard = desktop.jobs.exclusive()?;
    let bytes = db_task(store, |s| s.library_backup()).await?;
    tokio::task::spawn_blocking(move || target.write_bytes(&bytes))
        .await
        .map_err(|_| "백업 저장 실패")??;
    Ok(true)
}

#[tauri::command]
pub async fn import_library(
    store: State<'_, TranscriptStore>,
    desktop: State<'_, Desktop>,
) -> Result<Option<Imported>, String> {
    let file = rfd::AsyncFileDialog::new()
        .add_filter("JSON", &["json"])
        .set_title("보관함 백업 선택")
        .pick_file()
        .await;
    let Some(file) = file else { return Ok(None) };
    let _guard = desktop.jobs.exclusive()?;
    db_task(store, move |s| {
        s.import_library(&std::fs::read(file.path())?)
    })
    .await
    .map(Some)
}

#[tauri::command]
pub async fn suggest_export_name(
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
    options: ReportOptions,
) -> Result<String, String> {
    db_task(store, move |s| s.export_stem(number, revision, &options)).await
}

// A folder panel never asks macOS to replace an existing file. The final
// filename is assigned atomically when the completed export is published.
pub(crate) async fn export_destination(
    stem: &str,
    ext: &str,
) -> Result<Option<std::path::PathBuf>, String> {
    let name = malimana::export_file::filename(stem, ext)?;
    Ok(rfd::AsyncFileDialog::new()
        .set_title("저장할 폴더 선택")
        .pick_folder()
        .await
        .map(|folder| folder.path().join(name)))
}

pub(crate) fn saved_filename(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

#[tauri::command]
pub async fn export_meeting(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
    options: ReportOptions,
    format: String,
    file_stem: Option<String>,
    include_charts: Option<bool>,
) -> Result<Option<String>, String> {
    let store = store.inner().clone();
    let guard = || {
        options
            .correction
            .map(|_| desktop.jobs.exclusive())
            .transpose()
    };
    if format == "notion" {
        let _permit = guard()?;
        return tokio::task::spawn_blocking(move || {
            let bytes = store
                .meeting_report(number, revision, &options)?
                .render("md")?;
            String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| "복사할 내용을 읽지 못했습니다.".into())
        })
        .await
        .map_err(|_| "복사 준비가 중단됐습니다.")?;
    }
    let stem = file_stem.ok_or("파일 이름을 입력하세요.")?;
    let Some(path) = export_destination(&stem, &format).await? else {
        return Ok(None);
    };
    let _permit = guard()?;
    tokio::task::spawn_blocking(move || {
        let bytes = store
            .meeting_report(number, revision, &options)?
            .render_with_charts(&format, include_charts.unwrap_or(true))?;
        let saved = malimana::export_file::write_document(&path, &bytes).map_err(|_| {
            "파일을 저장하지 못했습니다. 폴더 권한과 여유 공간을 확인하세요.".to_owned()
        })?;
        Ok(Some(saved_filename(&saved)))
    })
    .await
    .map_err(|_| "문서 생성이 중단됐습니다.")?
}

#[tauri::command]
pub async fn caption_roster(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
) -> Result<malimana::transcript_store::Roster, String> {
    let _guard = desktop.jobs.exclusive()?;
    db_task(store, move |s| s.roster(number, revision)).await
}

#[tauri::command]
pub async fn save_caption_roster(
    desktop: State<'_, Desktop>,
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
    roster: malimana::transcript_store::Roster,
) -> Result<malimana::transcript_store::Roster, String> {
    let _guard = desktop.jobs.exclusive()?;
    db_task(store, move |s| s.save_roster(number, revision, roster)).await
}

#[derive(serde::Deserialize)]
pub struct BookmarkRecord {
    number: i64,
    revision: i64,
}

#[tauri::command]
pub async fn caption_bookmarks(
    store: State<'_, TranscriptStore>,
    id: String,
    record: Option<BookmarkRecord>,
) -> Result<Vec<u64>, String> {
    db_task(store, move |s| match record {
        Some(r) => s.marked_library(r.number, r.revision),
        None => s.marked_live(&id),
    })
    .await
}
#[tauri::command]
pub async fn set_caption_bookmark(
    store: State<'_, TranscriptStore>,
    live: State<'_, malimana::live::LiveHistory>,
    id: String,
    record: Option<BookmarkRecord>,
    sequence: u64,
    marked: bool,
) -> Result<(), String> {
    let live = live.inner().clone();
    db_task(store, move |s| match record {
        Some(r) => s.mark_library(r.number, r.revision, sequence, marked),
        None => s.mark_live(&live, &id, sequence, marked),
    })
    .await
}
#[tauri::command]
pub async fn bookmarked_rows(
    store: State<'_, TranscriptStore>,
    live: State<'_, malimana::live::LiveHistory>,
    id: String,
    page: u32,
    query: String,
) -> Result<(Vec<malimana::live::SavedCaption>, usize), String> {
    let live = live.inner().clone();
    db_task(store, move |s| {
        live.marked_page(&id, &s.marked_live(&id)?, &query, page)
    })
    .await
}

#[tauri::command]
pub async fn remember_live_glossary(
    store: State<'_, TranscriptStore>,
    live: State<'_, malimana::live::LiveHistory>,
    id: String,
    glossary: String,
) -> Result<(), String> {
    let history = live.inner().clone();
    db_task(store, move |s| {
        s.remember_live_glossary(&history, &id, &glossary)
    })
    .await
}

#[tauri::command]
pub async fn meeting_glossary(
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
) -> Result<Option<String>, String> {
    db_task(store, move |s| s.meeting_glossary(number, revision)).await
}

#[tauri::command]
pub async fn set_meeting_glossary(
    store: State<'_, TranscriptStore>,
    number: i64,
    revision: i64,
    glossary: Option<String>,
) -> Result<(), String> {
    db_task(store, move |s| {
        s.set_meeting_glossary(number, revision, glossary.as_deref())
    })
    .await
}
