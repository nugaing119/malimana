use super::Desktop;
use malimana::{
    model_install::{available_bytes, LiveModelId, ModelId},
    openai::Settings,
    transcript_store::TranscriptStore,
};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use tauri::{Manager, State};

const DATABASES: [&str; 3] = [
    "translations.sqlite3",
    "live-captions.sqlite3",
    "transcripts.sqlite3",
];
const WEB_KEYS: [&str; 7] = [
    "malimana.live-glossaries",
    "malimana.live-caption-options",
    "malimana.live-whisper-translator",
    "malimana.meeting-preferences",
    "malimana.appearance",
    "malimana.overlay.share-hidden",
    "malimana.caption-setup-dismissed",
];
type Preferences = BTreeMap<String, String>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageStatus {
    free_bytes: Option<u64>,
    records: [Option<u64>; 3],
    stale_files: usize,
    stale_bytes: u64,
    fp16_bytes: u64,
    q5_bytes: u64,
    from_image: bool,
}

#[tauri::command]
pub async fn storage_status(
    app: tauri::AppHandle,
    state: State<'_, Desktop>,
) -> Result<StorageStatus, String> {
    let model_dir = state.model_directory.clone();
    let data = app
        .path()
        .app_local_data_dir()
        .map_err(|_| "저장 폴더를 찾지 못했습니다.")?;
    let downloads = state.model_downloads.clone();
    tokio::task::spawn_blocking(move || {
        let (stale_files, stale_bytes) = downloads.pending_files(&model_dir, false)?;
        let records = DATABASES.map(|name| match data.join(name).symlink_metadata() {
            Ok(m) if m.is_file() => Some(m.len()),
            Err(e) if e.kind() == ErrorKind::NotFound => Some(0),
            _ => None,
        });
        Ok(StorageStatus {
            free_bytes: available_bytes(&model_dir),
            records,
            stale_files,
            stale_bytes,
            fp16_bytes: ModelId::Caption(LiveModelId::WhisperTurboFp16).download_size(),
            q5_bytes: ModelId::Caption(LiveModelId::WhisperTurboQ5).download_size(),
            from_image: std::env::current_exe().is_ok_and(|p| {
                p.starts_with("/Volumes")
                    && p.ancestors().any(|a| {
                        a.join("Applications")
                            .read_link()
                            .is_ok_and(|v| v == Path::new("/Applications"))
                    })
            }),
        })
    })
    .await
    .map_err(|_| "저장 공간 확인이 중단됐습니다.")?
}

#[tauri::command]
pub async fn clean_model_temps(state: State<'_, Desktop>) -> Result<(usize, u64), String> {
    let _guard = state.jobs.exclusive()?;
    let root = state.model_directory.clone();
    let downloads = state.model_downloads.clone();
    tokio::task::spawn_blocking(move || downloads.pending_files(&root, true))
        .await
        .map_err(|_| "임시 파일 정리가 중단됐습니다.")?
}

#[derive(Serialize)]
pub struct Permissions {
    microphone: &'static str,
    system: bool,
}
#[tauri::command]
pub fn caption_permissions() -> Permissions {
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn malimana_microphone_status() -> i32;
            fn malimana_screen_preflight() -> bool;
        }
        // These APIs only read authorization status; starting capture remains a user action.
        let microphone = match unsafe { malimana_microphone_status() } {
            1 => "allowed",
            2 => "blocked",
            _ => "unknown",
        };
        Permissions {
            microphone,
            system: unsafe { malimana_screen_preflight() },
        }
    }
    #[cfg(not(target_os = "macos"))]
    Permissions {
        microphone: "unknown",
        system: false,
    }
}

fn regular(path: &Path) -> Result<bool, String> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        _ => Err("기록 또는 설정 파일 상태를 확인할 수 없어 백업을 중단했습니다.".into()),
    }
}

fn snapshot(source: &Path, target: &Path) -> Result<(), String> {
    let failed = "기록 백업에 실패했습니다. 저장 공간과 파일 상태를 확인하세요.";
    let conn = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| failed)?;
    conn.execute("VACUUM INTO ?1", [target.to_str().ok_or(failed)?])
        .map_err(|_| failed)?;
    let verify = Connection::open_with_flags(target, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| failed)?;
    let check: String = verify
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(|_| failed)?;
    if check != "ok" {
        return Err("백업 무결성 검사를 통과하지 못했습니다.".into());
    }
    Ok(())
}
fn validate_preferences(prefs: &Preferences) -> Result<(), String> {
    if prefs.keys().any(|k| !WEB_KEYS.contains(&k.as_str()))
        || prefs.values().map(String::len).sum::<usize>() > 12 * 1024 * 1024
    {
        return Err("올바른 자막 설정 파일이 아닙니다.".into());
    }
    Ok(())
}

fn read_preferences(path: &Path) -> Result<Preferences, String> {
    let invalid = "Malimana의 web-settings.json을 선택하세요.";
    if !regular(path)? || fs::metadata(path).map_err(|_| invalid)?.len() > 32 * 1024 * 1024 {
        return Err(invalid.into());
    }
    let obj: serde_json::Value =
        serde_json::from_slice(&fs::read(path).map_err(|_| invalid)?).map_err(|_| invalid)?;
    if obj["format"] != "malimana-web-settings-v1" {
        return Err(invalid.into());
    }
    let values: Preferences = serde_json::from_value(obj["values"].clone()).map_err(|_| invalid)?;
    validate_preferences(&values)?;
    Ok(values)
}

fn backup(
    output: &Path,
    data: &Path,
    config: &Path,
    prefs: &Preferences,
) -> Result<PathBuf, String> {
    validate_preferences(prefs)?;
    let failed = "백업 폴더에 쓸 수 없습니다. 저장 공간과 접근 권한을 확인하세요.";
    let prefix = format!("malimana-{}-backup-", env!("CARGO_PKG_VERSION"));
    let stage = tempfile::Builder::new()
        .prefix(&prefix)
        .tempdir_in(output)
        .map_err(|_| failed)?;
    let dir = stage.path();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|_| failed)?;
    }
    for name in DATABASES {
        let source = data.join(name);
        if regular(&source)? {
            snapshot(&source, &dir.join(name))?;
        }
    }
    let library = dir.join("transcripts.sqlite3");
    if library.exists() {
        // Export from another copy, keeping the verified database snapshot untouched.
        let work = tempfile::tempdir_in(dir).map_err(|_| failed)?;
        let path = work.path().join("export.sqlite3");
        fs::copy(&library, &path).map_err(|_| failed)?;
        let bytes = TranscriptStore::new(path)
            .library_backup()
            .map_err(|e| e.to_string())?;
        fs::write(dir.join("library.json"), bytes).map_err(|_| failed)?;
    }
    for name in [
        "translation-model",
        "text-translation-model",
        "selection-translation",
        "openai.json",
    ] {
        let source = config.join(name);
        if !regular(&source)? {
            continue;
        }
        let mut bytes = fs::read(source).map_err(|_| "설정을 읽지 못했습니다.")?;
        if name == "openai.json" {
            let settings: Settings =
                serde_json::from_slice(&bytes).map_err(|_| "처리 설정을 확인하세요.")?;
            bytes = serde_json::to_vec_pretty(&settings).map_err(|_| failed)?;
        }
        fs::write(dir.join(name), bytes).map_err(|_| failed)?;
    }
    let web = dir.join("web-settings.json");
    let envelope = serde_json::json!({"format":"malimana-web-settings-v1","version":env!("CARGO_PKG_VERSION"),"values":prefs});
    fs::write(
        &web,
        serde_json::to_vec_pretty(&envelope).map_err(|_| failed)?,
    )
    .map_err(|_| failed)?;
    if read_preferences(&web)? != *prefs {
        return Err("설정 백업 확인에 실패했습니다.".into());
    }
    fs::write(
        dir.join("복원 안내.txt"),
        include_str!("../../docs/backup-restore.txt"),
    )
    .map_err(|_| failed)?;
    Ok(stage.keep())
}

#[tauri::command]
pub async fn backup_before_update(
    app: tauri::AppHandle,
    state: State<'_, Desktop>,
    preferences: Preferences,
) -> Result<Option<String>, String> {
    let Some(folder) = rfd::AsyncFileDialog::new()
        .set_title("업데이트 백업을 저장할 폴더 선택")
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    let _guard = state.jobs.exclusive()?;
    let data = app
        .path()
        .app_local_data_dir()
        .map_err(|_| "기록 위치 확인 실패")?;
    let config = app
        .path()
        .app_config_dir()
        .map_err(|_| "설정 위치 확인 실패")?;
    tokio::task::spawn_blocking(move || {
        backup(folder.path(), &data, &config, &preferences)
            .map(|p| Some(p.to_string_lossy().into_owned()))
    })
    .await
    .map_err(|_| "백업이 중단됐습니다.")?
}

#[tauri::command]
pub async fn load_web_backup() -> Result<Option<Preferences>, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("백업의 web-settings.json 선택")
        .add_filter("JSON", &["json"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    tokio::task::spawn_blocking(move || read_preferences(file.path()).map(Some))
        .await
        .map_err(|_| "설정 확인이 중단됐습니다.")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_backup_reopens_all_stores_and_excludes_secrets() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let output = tmp.path().join("out");
        fs::create_dir(&data).unwrap();
        fs::create_dir(&output).unwrap();
        for name in DATABASES {
            let db = Connection::open(data.join(name)).unwrap();
            db.execute_batch(
                "CREATE TABLE example(value TEXT); INSERT INTO example VALUES ('보존할 기록');",
            )
            .unwrap();
        }
        fs::write(data.join("translation-model"), "local-model.gguf").unwrap();
        fs::write(data.join("rest-key"), "private").unwrap();
        fs::write(
            data.join("openai.json"),
            r#"{"live_translation":true,"api_key":"private"}"#,
        )
        .unwrap();
        let prefs = BTreeMap::from([(
            "malimana.live-glossaries".into(),
            r#"{"glossaries":[{"name":"기획팀"}]}"#.into(),
        )]);
        let written = backup(&output, &data, &data, &prefs).unwrap();
        for name in DATABASES {
            let db = Connection::open(written.join(name)).unwrap();
            assert_eq!(
                db.query_row("select value from example", [], |r| r.get::<_, String>(0))
                    .unwrap(),
                "보존할 기록"
            );
        }
        assert!(written.join("library.json").is_file());
        assert!(!written.join("rest-key").exists());
        assert!(!fs::read_to_string(written.join("openai.json"))
            .unwrap()
            .contains("private"));
        assert_eq!(
            read_preferences(&written.join("web-settings.json")).unwrap(),
            prefs
        );
        assert_eq!(
            fs::read_to_string(written.join("translation-model")).unwrap(),
            "local-model.gguf"
        );
        fs::write(data.join("live-captions.sqlite3"), b"not sqlite").unwrap();
        assert!(backup(&output, &data, &data, &prefs).is_err());
        assert_eq!(fs::read_dir(&output).unwrap().count(), 1);
        assert!(backup(
            &output,
            &data,
            &data,
            &BTreeMap::from([("secret".into(), "private".into())])
        )
        .is_err());
    }
}
