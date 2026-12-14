use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{io::AsyncWriteExt, sync::watch};

const WHISPER_SOURCE: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1";
const COHERE_SOURCE: &str =
    "https://huggingface.co/cstr/cohere-transcribe-2.0-GGUF/resolve/2965d8452a2b9f951439f66bc287ec469a4118af";
const QWEN_2B_SOURCE: &str =
    "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae";
const QWEN_4B_SOURCE: &str =
    "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveModelId {
    WhisperSmall,
    Medium,
    WhisperTurboFp16,
    WhisperTurboQ5,
    #[serde(rename = "cohere_transcribe_2")]
    CohereTranscribe2,
}

impl LiveModelId {
    pub(crate) const ALL: [Self; 5] = [
        Self::WhisperSmall,
        Self::Medium,
        Self::WhisperTurboFp16,
        Self::WhisperTurboQ5,
        Self::CohereTranscribe2,
    ];

    const fn artifact(self) -> Artifact {
        // These are the same pinned artifacts supported by the preparation scripts.
        let (name, bytes, sha256) = match self {
            Self::WhisperSmall => (
                "ggml-small-q5_1.bin",
                190_085_487,
                "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
            ),
            Self::Medium => (
                "ggml-medium-q5_0.bin",
                539_212_467,
                "19fea4b380c3a618ec4723c3eef2eb785ffba0d0538cf43f8f235e7b3b34220f",
            ),
            Self::WhisperTurboFp16 => (
                "ggml-large-v3-turbo.bin",
                1_624_555_275,
                "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
            ),
            Self::WhisperTurboQ5 => (
                "ggml-large-v3-turbo-q5_0.bin",
                574_041_195,
                "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
            ),
            Self::CohereTranscribe2 => (
                crate::transcription::cohere::MODEL,
                2_313_732_064,
                "4f9e7fa9b5af1f4f993d6984f2218ffa38502a8578dc821f99aecefbea561820",
            ),
        };
        Artifact {
            name,
            bytes,
            sha256,
        }
    }

    pub(crate) const fn name(self) -> &'static str {
        self.artifact().name
    }

    pub(crate) const fn bytes(self) -> u64 {
        self.artifact().bytes
    }

    pub(crate) fn path(self, dir: &Path) -> PathBuf {
        let subdirectory = match self {
            Self::CohereTranscribe2 => "cohere-asr",
            _ => "whisper",
        };
        dir.join(subdirectory).join(self.name())
    }

    pub(crate) fn matches_size(self, path: &Path) -> bool {
        path.metadata()
            .is_ok_and(|file| file.is_file() && file.len() == self.bytes())
    }

    fn source(self) -> &'static str {
        match self {
            Self::CohereTranscribe2 => COHERE_SOURCE,
            _ => WHISPER_SOURCE,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum TranslationModelId {
    #[serde(rename = "qwen_2b")]
    Qwen2B,
    #[serde(rename = "qwen_4b")]
    Qwen4B,
}

impl TranslationModelId {
    pub const ALL: [Self; 2] = [Self::Qwen2B, Self::Qwen4B];

    pub(crate) const fn bytes(self) -> u64 {
        self.artifact().bytes
    }

    pub const fn name(self) -> &'static str {
        self.artifact().name
    }

    const fn artifact(self) -> Artifact {
        match self {
            Self::Qwen2B => Artifact {
                name: "Qwen3.5-2B-Q4_K_M.gguf",
                bytes: 1_280_835_840,
                sha256: "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223",
            },
            Self::Qwen4B => Artifact {
                name: "Qwen3.5-4B-Q4_K_M.gguf",
                bytes: 2_740_937_888,
                sha256: "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
            },
        }
    }

    fn source(self) -> &'static str {
        match self {
            Self::Qwen2B => QWEN_2B_SOURCE,
            Self::Qwen4B => QWEN_4B_SOURCE,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ModelId {
    Caption(LiveModelId),
    Translation(TranslationModelId),
}

impl ModelId {
    fn artifact(self) -> Artifact {
        match self {
            Self::Caption(model) => model.artifact(),
            Self::Translation(model) => model.artifact(),
        }
    }

    fn path(self, directory: &Path) -> PathBuf {
        match self {
            Self::Caption(model) => model.path(directory),
            Self::Translation(model) => directory.join(model.name()),
        }
    }

    pub fn managed(self, directory: &Path) -> bool {
        let path = self.path(directory);
        let Some(parent) = path.parent() else {
            return false;
        };
        directory.symlink_metadata().is_ok_and(|m| m.is_dir())
            && parent.symlink_metadata().is_ok_and(|m| m.is_dir())
            && path
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() == self.artifact().bytes)
    }

    fn url(self) -> String {
        let source = match self {
            Self::Caption(model) => model.source(),
            Self::Translation(model) => model.source(),
        };
        format!("{source}/{}?download=true", self.artifact().name)
    }
}

#[derive(Clone, Copy)]
struct Artifact {
    name: &'static str,
    bytes: u64,
    sha256: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableModel {
    pub model: ModelId,
    pub installed: bool,
    pub installed_bytes: Option<u64>,
    pub runtime_ready: bool,
}

#[derive(Serialize)]
pub struct ModelInstallStatus {
    pub managed: Vec<ModelId>,
    pub models: Vec<AvailableModel>,
    pub job: Option<DownloadProgress>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum DownloadProgress {
    Downloading {
        model: ModelId,
        received: u64,
        total: u64,
    },
    Verifying {
        model: ModelId,
    },
    Installed {
        model: ModelId,
    },
    Cancelled {
        model: ModelId,
    },
    Failed {
        model: ModelId,
        message: String,
    },
}

#[derive(Default)]
struct State {
    progress: Option<DownloadProgress>,
    cancel: Option<watch::Sender<bool>>,
}

#[derive(Clone, Default)]
pub struct ModelDownloads(Arc<Mutex<State>>);

impl ModelDownloads {
    pub fn status(&self) -> Option<DownloadProgress> {
        self.0.lock().unwrap().progress.clone()
    }

    pub fn start(&self, model: ModelId, directory: &Path) -> Result<(), String> {
        let destination = model.path(directory);
        let artifact = model.artifact();
        check_space(available_bytes(&destination), artifact.bytes)?;
        let mut state = self.0.lock().unwrap();
        if state.cancel.is_some() {
            return Err("다른 모델을 설치하는 중입니다.".into());
        }
        let (cancel, mut cancellation) = watch::channel(false);
        state.cancel = Some(cancel);
        state.progress = Some(DownloadProgress::Downloading {
            model,
            received: 0,
            total: artifact.bytes,
        });
        let shared = self.clone();
        tokio::spawn(async move {
            let transfer = async {
                let client = Client::builder()
                    .https_only(true)
                    .connect_timeout(Duration::from_secs(15))
                    .read_timeout(Duration::from_secs(45))
                    .build()
                    .map_err(|_| "모델 다운로드 연결을 만들지 못했습니다.")?;
                let mut last_update = Instant::now();
                fetch_verified(&client, &model.url(), artifact, &destination, |received| {
                    let progress = match received {
                        None => DownloadProgress::Verifying { model },
                        Some(received) if last_update.elapsed() >= Duration::from_millis(200) => {
                            last_update = Instant::now();
                            DownloadProgress::Downloading {
                                model,
                                received,
                                total: artifact.bytes,
                            }
                        }
                        Some(_) => return,
                    };
                    shared.0.lock().unwrap().progress = Some(progress);
                })
                .await
            };
            let job = tokio::select! {
                biased;
                _ = cancellation.wait_for(|cancel| *cancel) => DownloadProgress::Cancelled { model },
                outcome = transfer => match outcome {
                    Ok(()) => DownloadProgress::Installed { model },
                    Err(message) => DownloadProgress::Failed { model, message },
                },
            };
            let mut state = shared.0.lock().unwrap();
            state.progress = Some(job);
            state.cancel = None;
        });
        Ok(())
    }

    pub fn remove(&self, model: ModelId, dir: &Path) -> Result<(), String> {
        let mut state = self.0.lock().unwrap();
        if state.cancel.is_some() {
            return Err("모델 설치가 끝난 뒤 삭제해 주세요.".into());
        }
        if !model.managed(dir) {
            return Err("앱 데이터 폴더에 설치한 모델만 삭제할 수 있습니다.".into());
        }
        std::fs::remove_file(model.path(dir)).map_err(|_| "모델을 삭제하지 못했습니다.")?;
        state.progress = None;
        Ok(())
    }

    pub fn cancel(&self) {
        if let Some(cancel) = self.0.lock().unwrap().cancel.as_ref() {
            cancel.send_replace(true);
        }
    }

    pub async fn shutdown(&self) {
        let cancel = self.0.lock().unwrap().cancel.clone();
        if let Some(cancel) = cancel {
            cancel.send_replace(true);
            cancel.closed().await;
        }
    }
}

async fn fetch_verified(
    client: &Client,
    url: &str,
    artifact: Artifact,
    destination: &Path,
    mut update: impl FnMut(Option<u64>),
) -> Result<(), String> {
    let directory = destination.parent().ok_or("모델 저장 폴더가 없습니다.")?;
    let save_error =
        |_| "모델 파일을 저장하지 못했습니다. 디스크 공간과 폴더 권한을 확인해 주세요.";
    tokio::fs::create_dir_all(directory)
        .await
        .map_err(save_error)?;
    let pending = tempfile::Builder::new()
        .prefix(".model-download-")
        .tempfile_in(directory)
        .map_err(save_error)?;
    let mut output = tokio::fs::File::from_std(pending.reopen().map_err(save_error)?);
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| {
            "모델을 다운로드하지 못했습니다. 인터넷 연결을 확인한 뒤 다시 시도해 주세요."
        })?;
    let invalid_size = "다운로드한 모델의 크기가 예상값과 다릅니다.";
    if response
        .content_length()
        .is_some_and(|length| length != artifact.bytes)
    {
        return Err(invalid_size.into());
    }
    let mut bytes = 0;
    let mut digest = Sha256::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "모델 다운로드 연결이 끊겼습니다.")?
    {
        bytes += chunk.len() as u64;
        if bytes > artifact.bytes {
            return Err(invalid_size.into());
        }
        digest.update(&chunk);
        output.write_all(&chunk).await.map_err(save_error)?;
        update(Some(bytes));
    }
    update(None);
    if bytes != artifact.bytes {
        return Err(invalid_size.into());
    }
    if hex::encode(digest.finalize()) != artifact.sha256 {
        return Err("모델 파일의 SHA-256이 일치하지 않습니다. 다시 설치해 주세요.".into());
    }
    output.flush().await.map_err(save_error)?;
    output.sync_all().await.map_err(save_error)?;
    pending
        .persist(destination)
        .map_err(|_| "검증된 모델을 설치하지 못했습니다.".to_owned())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::get, Router};

    #[test]
    fn removal_only_touches_the_selected_installed_file() {
        let sandbox = tempfile::tempdir().unwrap();
        let dir = sandbox.path();
        let model = ModelId::Caption(LiveModelId::WhisperTurboQ5);
        let path = model.path(dir);
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        let other = dir.join("do-not-touch.gguf");
        std::fs::write(&other, b"keep").unwrap();
        let downloads = ModelDownloads::default();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&other, &path).unwrap();
            assert!(downloads.remove(model, dir).is_err());
            std::fs::remove_file(&path).unwrap();
        }
        std::fs::File::create(&path)
            .unwrap()
            .set_len(model.artifact().bytes)
            .unwrap();
        downloads.remove(model, dir).unwrap();
        assert!(!path.exists());
        assert_eq!(std::fs::read(other).unwrap(), b"keep");
    }
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn downloads_only_replace_models_after_size_and_hash_verification() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new()
                    .route("/valid", get(|| async { "abc" }))
                    .route("/wrong-hash", get(|| async { "def" }))
                    .route("/short", get(|| async { "ab" })),
            )
            .await
            .unwrap();
        });
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("model.bin");
        std::fs::write(&destination, b"existing").unwrap();
        let artifact = Artifact {
            name: "model.bin",
            bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        let client = Client::builder().no_proxy().build().unwrap();

        for path in ["wrong-hash", "short"] {
            assert!(fetch_verified(
                &client,
                &format!("{base}/{path}"),
                artifact,
                &destination,
                |_| {}
            )
            .await
            .is_err());
            assert_eq!(std::fs::read(&destination).unwrap(), b"existing");
            assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
        }

        let mut progress = Vec::new();
        fetch_verified(
            &client,
            &format!("{base}/valid"),
            artifact,
            &destination,
            |received| {
                progress.push(received);
            },
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&destination).unwrap(), b"abc");
        assert!(progress.contains(&Some(3)));
        assert_eq!(progress.last(), Some(&None));
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
        server.abort();
    }
}

/// Query the volume containing the target, even before the first install creates it.
#[cfg(target_os = "macos")]
pub fn available_bytes(path: &Path) -> Option<u64> {
    use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};
    let existing = path.ancestors().find(|p| p.exists())?;
    let c = CString::new(existing.as_os_str().as_bytes()).ok()?;
    let mut stats = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: statfs fills the entire struct on success. c is live and NUL-terminated.
    if unsafe { libc::statfs(c.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return None;
    }
    let stats = unsafe { stats.assume_init() };
    stats.f_bavail.checked_mul(u64::from(stats.f_bsize))
}
#[cfg(not(target_os = "macos"))]
pub fn available_bytes(_: &Path) -> Option<u64> {
    None
}

fn check_space(free: Option<u64>, size: u64) -> Result<(), String> {
    if let Some(bytes) = free.filter(|n| *n < size) {
        return Err(format!("저장 공간이 부족합니다. 모델 {} MB · 사용 가능 {} MB. 모델 안내에서 공간을 확보한 뒤 다시 시도하세요.",size.div_ceil(1_000_000),bytes/1_000_000));
    }
    Ok(())
}

impl ModelId {
    pub fn download_size(self) -> u64 {
        self.artifact().bytes
    }
}

impl ModelDownloads {
    // Only the three known model directories and tempfile's exact download pattern.
    pub fn pending_files(&self, root: &Path, remove: bool) -> Result<(usize, u64), String> {
        let state = self.0.lock().map_err(|_| "설치 상태를 읽지 못했습니다.")?;
        if remove && state.cancel.is_some() {
            return Err("모델 설치 후 다시 시도하세요.".into());
        }
        if !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Ok((0, 0));
        }
        let mut count = 0;
        let mut total = 0;
        let old = Duration::from_secs(86400);
        for dir in [
            root.to_owned(),
            root.join("whisper"),
            root.join("cohere-asr"),
        ] {
            if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                continue;
            }
            for item in std::fs::read_dir(dir).map_err(|_| "모델 폴더를 읽지 못했습니다.")?
            {
                let file = item.map_err(|_| "임시 파일을 확인할 수 없습니다.")?.path();
                let candidate = file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_prefix(".model-download-"))
                    .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_alphanumeric()));
                if !candidate {
                    continue;
                }
                let Ok(meta) = file.symlink_metadata() else {
                    continue;
                };
                if !meta.is_file()
                    || !meta
                        .modified()
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age >= old)
                {
                    continue;
                }
                if remove {
                    std::fs::remove_file(file)
                        .map_err(|_| "일부 임시 파일을 정리하지 못했습니다. 다시 확인하세요.")?;
                }
                count += 1;
                total += meta.len();
            }
        }
        Ok((count, total))
    }
}

#[cfg(test)]
mod space_tests {
    use super::*;
    #[test]
    fn storage_preflight_and_cleanup_only_touch_stale_model_downloads() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let whisper = dir.join("whisper");
        std::fs::create_dir(&whisper).unwrap();
        let stale = whisper.join(".model-download-ab12CD");
        std::fs::write(&stale, b"partial").unwrap();
        let past = std::time::SystemTime::now() - Duration::from_secs(48 * 3600);
        std::fs::File::open(&stale)
            .unwrap()
            .set_modified(past)
            .unwrap();
        let fresh = dir.join(".model-download-ABC123");
        std::fs::write(&fresh, b"recent").unwrap();
        let unrelated = dir.join("notes.txt");
        std::fs::write(&unrelated, b"notes").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&unrelated, dir.join(".model-download-sym123")).unwrap();
        let manager = ModelDownloads::default();
        assert_eq!(manager.pending_files(dir, false).unwrap(), (1, 7));
        assert!(stale.exists());
        assert!(check_space(Some(99), 100).is_err());
        assert!(check_space(Some(100), 100).is_ok());
        assert!(check_space(None, 100).is_ok());
        #[cfg(target_os = "macos")]
        assert!(available_bytes(&dir.join("not-created")).is_some());
        manager.0.lock().unwrap().cancel = Some(watch::channel(false).0);
        assert!(manager.pending_files(dir, true).is_err());
        manager.0.lock().unwrap().cancel = None;
        assert_eq!(manager.pending_files(dir, true).unwrap(), (1, 7));
        assert!(!stale.exists() && fresh.exists() && unrelated.exists());
        assert_eq!(manager.pending_files(dir, true).unwrap(), (0, 0));
    }
}
