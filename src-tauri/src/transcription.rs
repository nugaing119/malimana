//! Batch ASR for explicitly opened desktop files.
mod audio;
pub(crate) mod cohere;
pub mod diarization;
use diarization::DiarizationBackend;
mod engine;
#[cfg(all(test, target_os = "macos"))]
mod openai_file_tests;
pub mod recovery;
use crate::openai::{self, Feature, OpenAi, FILE_MODEL};
use engine::Engine;
use recovery::{RecoveryInfo, RecoveryStore};
mod provenance;
mod scratch;
mod supervisor;
pub use provenance::Provenance;
use scratch::Scratch;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::Instant,
};
pub use supervisor::supervise_worker;
use tokio::{process::Command, sync::watch};
use uuid::Uuid;

pub const MEDIA_EXTENSIONS: &[&str] = &["wav", "m4a", "mp3", "aif", "aiff", "mp4", "mov"];
const MODELS: &[&str] = &[
    "ggml-small-q5_1.bin",
    "ggml-large-v3-turbo-q5_0.bin",
    "ggml-large-v3-q5_0.bin",
];
const CANCELLED: &str = "전사를 취소했습니다.";

#[derive(Clone, Serialize)]
pub struct MediaFile {
    pub id: String,
    pub name: String,
    #[serde(skip)]
    path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TranscriptDraft {
    pub id: String,
    pub source_name: String,
    pub audio_sha256: String,
    pub engine_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diarization: Option<diarization::Diarization>,
    pub model: String,
    pub language: String,
    pub duration_ms: u64,
    pub elapsed_ms: u64,
    pub segments: Vec<Segment>,
}
#[derive(Serialize)]
pub struct Transcript {
    #[serde(flatten)]
    pub draft: TranscriptDraft,
    pub media_id: String,
    pub playback_path: PathBuf,
}

#[derive(Serialize)]
#[serde(tag = "stage", content = "info", rename_all = "snake_case")]
pub enum FileProgress {
    Checkpoint(RecoveryInfo),
    Diarizing,
}

#[derive(Default)]
struct Session {
    selected: Option<MediaFile>,
    cancel: Option<(String, watch::Sender<bool>)>,
    speaker_stop: Option<watch::Sender<bool>>,
    playback: Option<Scratch>,
    closing: bool,
}

pub enum Input<'a> {
    Selected(&'a str),
    Reconnect(&'a Path),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileProvider {
    #[default]
    #[serde(rename = "local")]
    Local,
    #[serde(rename = "openai")]
    OpenAi,
}

impl FileProvider {
    fn tag(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::OpenAi => "openai",
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "local" => Some(Self::Local),
            "openai" => Some(Self::OpenAi),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileLanguage {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "ko")]
    Korean,
    #[serde(rename = "en")]
    English,
}

impl FileLanguage {
    fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Korean => "ko",
            Self::English => "en",
        }
    }

    fn from_code(code: &str) -> Option<Self> {
        match code {
            "auto" => Some(Self::Auto),
            "ko" => Some(Self::Korean),
            "en" => Some(Self::English),
            _ => None,
        }
    }
}

pub struct FileOptions<'a> {
    pub model: &'a str,
    pub recovery: Option<(&'a RecoveryStore, Option<&'a str>)>,
    pub diarization_backend: DiarizationBackend,
    pub input_language: FileLanguage,
}

pub struct Transcriber {
    models_dir: PathBuf,
    executable: PathBuf,
    session: Mutex<Session>,
    scratch_root: PathBuf,
    openai: Option<OpenAi>,
}

// Release the job slot even if a desktop request is dropped before completion.
struct Running<'a> {
    session: &'a Mutex<Session>,
    id: String,
    stop: watch::Receiver<bool>,
    selected: Option<MediaFile>,
}
impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut session = self.session.lock().unwrap();
        session.speaker_stop = None;
        session.cancel = None;
    }
}

const QWEN_MODELS: &[(&str, &str)] = &[
    ("qwen3-asr-0.6b-int8", "0.6b"),
    ("qwen3-asr-1.7b-int8", "1.7b"),
];
const QWEN_FILES: &[&str] = &[
    "conv_frontend.onnx",
    "encoder.int8.onnx",
    "decoder.int8.onnx",
    "tokenizer/merges.txt",
    "tokenizer/vocab.json",
    "tokenizer/tokenizer_config.json",
];
#[derive(Serialize)]
pub struct LinkedAudio {
    pub media: MediaFile,
    pub playback_path: PathBuf,
}

impl Transcriber {
    pub fn new(models_dir: PathBuf, executable: PathBuf, scratch_root: PathBuf) -> Self {
        if scratch::reap(&scratch_root).is_err() {
            eprintln!("malimana: could not clean previous ASR scratch");
        }
        Self {
            models_dir,
            executable,
            session: Mutex::default(),
            scratch_root,
            openai: None,
        }
    }

    pub fn with_openai(mut self, openai: OpenAi) -> Self {
        self.openai = Some(openai);
        self
    }

    pub fn openai_model(&self) -> Option<&'static str> {
        self.openai
            .as_ref()
            .filter(|openai| openai.settings().file_transcription)
            .map(|_| FILE_MODEL)
    }

    fn qwen_worker(&self) -> PathBuf {
        self.sherpa_dir().join("qwen-asr")
    }
    fn qwen_language_worker(&self) -> PathBuf {
        self.sherpa_dir().join("qwen-asr-language")
    }
    fn sherpa_dir(&self) -> PathBuf {
        // Existing Mac bundles keep the shared sherpa-onnx / ORT libraries here.
        self.executable.with_file_name("qwen")
    }
    fn qwen_pack(&self, size: &str) -> PathBuf {
        self.models_dir.with_file_name("qwen-asr").join(size)
    }
    fn cohere_dir(&self) -> PathBuf {
        self.executable.with_file_name("cohere")
    }
    fn cohere_model(&self) -> PathBuf {
        self.models_dir
            .with_file_name("cohere-asr")
            .join(cohere::MODEL)
    }
    pub fn models(&self) -> Vec<String> {
        let mut models = Vec::new();
        if self.cohere_model().is_file()
            && cohere::WORKER_FILES
                .iter()
                .all(|f| self.cohere_dir().join(f).is_file())
        {
            models.push(cohere::MODEL.to_owned());
        }
        models.extend(
            MODELS
                .iter()
                .copied()
                .filter(|m| self.models_dir.join(m).is_file())
                .map(str::to_owned),
        );
        if self.qwen_worker().is_file() {
            for &(id, size) in QWEN_MODELS {
                let pack = self.qwen_pack(size);
                if QWEN_FILES.iter().all(|f| pack.join(f).is_file()) {
                    models.push(id.to_owned());
                }
            }
        }
        models
    }
    pub fn supports_fixed_language(&self, model: &str) -> bool {
        !QWEN_MODELS.iter().any(|(id, _)| *id == model) || self.qwen_language_worker().is_file()
    }
    pub fn selected(&self) -> Option<MediaFile> {
        self.session.lock().unwrap().selected.clone()
    }
    pub fn diarization_backends(&self) -> Vec<DiarizationBackend> {
        diarization::available_backends(self)
    }

    fn media_file(path: &Path) -> Result<MediaFile, String> {
        let path = path
            .canonicalize()
            .map_err(|_| "파일을 찾을 수 없습니다.")?;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !path.is_file() || !MEDIA_EXTENSIONS.contains(&ext.as_str()) {
            return Err("WAV, M4A, MP3, AIFF, MP4 또는 MOV 파일을 선택해 주세요.".into());
        }
        let file = MediaFile {
            id: Uuid::new_v4().to_string(),
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            path,
        };
        Ok(file)
    }
    pub fn clear(&self) -> Result<(), String> {
        let mut session = self.session.lock().unwrap();
        if session.cancel.is_some() {
            return Err("진행 중인 작업을 먼저 취소해 주세요.".into());
        }
        session.selected = None;
        session.playback = None;
        Ok(())
    }
    pub fn select(&self, path: &Path) -> Result<MediaFile, String> {
        let file = Self::media_file(path)?;
        let mut session = self.session.lock().unwrap();
        if session.cancel.is_some() {
            return Err("진행 중인 전사를 먼저 취소해 주세요.".into());
        }
        session.playback.take();
        session.selected = Some(file.clone());
        Ok(file)
    }

    pub fn cancel(&self, job_id: &str) {
        let session = self.session.lock().unwrap();
        if let Some((id, sender)) = &session.cancel {
            if id == job_id {
                sender.send_replace(true);
                if let Some(stop) = &session.speaker_stop {
                    stop.send_replace(true);
                }
            }
        }
    }

    pub fn skip_diarization(&self, job_id: &str) {
        let session = self.session.lock().unwrap();
        if session.cancel.as_ref().is_some_and(|(id, _)| id == job_id) {
            if let Some(stop) = &session.speaker_stop {
                stop.send_replace(true);
            }
        }
    }

    pub async fn shutdown(&self) {
        let cancel = {
            let mut session = self.session.lock().unwrap();
            session.closing = true;
            session.playback.take();
            let cancel = session.cancel.as_ref().map(|(_, tx)| tx.clone());
            if let Some(tx) = &cancel {
                tx.send_replace(true);
            }
            if let Some(stop) = &session.speaker_stop {
                stop.send_replace(true);
            }
            cancel
        };
        if let Some(cancel) = cancel {
            cancel.closed().await;
        }
    }

    fn begin_job(&self, required: Option<&str>) -> Result<Running<'_>, String> {
        let mut session = self.session.lock().unwrap();
        if session.closing || session.cancel.is_some() {
            return Err("다른 작업이 끝난 뒤 다시 시도해 주세요.".into());
        }
        if required.is_some_and(|id| session.selected.as_ref().is_none_or(|m| m.id != id)) {
            return Err("파일을 다시 선택해 주세요.".into());
        }
        let id = Uuid::new_v4().to_string();
        let (tx, stop) = watch::channel(false);
        session.cancel = Some((id.clone(), tx));
        Ok(Running {
            session: &self.session,
            id,
            stop,
            selected: session.selected.clone(),
        })
    }
    async fn prepare(
        &self,
        media: &MediaFile,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<(Scratch, u64, String), String> {
        let temp =
            Scratch::new(&self.scratch_root).map_err(|_| "임시 작업 폴더를 만들지 못했습니다.")?;
        let decoded = temp.path().join("decoded.wav");
        let wav = temp.path().join("input.wav");

        let mut decode = Command::new("/usr/bin/afconvert");
        decode
            .args(["-f", "WAVE", "-d", "LEI16@16000"])
            .arg(&media.path)
            .arg(&decoded);
        run_child(
            decode,
            stop,
            "오디오를 읽을 수 없습니다. 파일의 오디오 트랙과 형식을 확인해 주세요.",
        )
        .await?;
        let output = wav.clone();
        let cancel = stop.clone();
        let (duration_ms, fingerprint) =
            tokio::task::spawn_blocking(move || -> Result<_, String> {
                let duration = audio::prepare_mono(&decoded, &output, &cancel)?;
                Ok((duration, audio::pcm_hash(&output, &cancel)?))
            })
            .await
            .map_err(|_| "오디오 준비가 중단됐습니다.")??;
        Ok((temp, duration_ms, fingerprint))
    }
    pub async fn link(
        &self,
        path: &Path,
        expected: &str,
        started: impl FnOnce(String) -> Result<(), String>,
        allow: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<LinkedAudio, String> {
        let media = Self::media_file(path)?;
        let mut job = self.begin_job(None)?;
        started(job.id.clone())?;
        let (temp, _, actual) = self.prepare(&media, &mut job.stop).await?;
        if actual != expected {
            return Err("저장 당시의 음성과 다릅니다. 같은 원본 파일을 선택해 주세요.".into());
        }
        let playback_path = temp.path().join("input.wav");
        let mut session = self.session.lock().unwrap();
        if session.closing || *job.stop.borrow() {
            return Err(CANCELLED.into());
        }
        allow(&playback_path)?;
        session.selected = Some(media.clone());
        session.playback = Some(temp);
        Ok(LinkedAudio {
            media,
            playback_path,
        })
    }

    pub async fn run(
        &self,
        media_id: &str,
        model: &str,
        started: impl FnOnce(String) -> Result<(), String>,
        allow_playback: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<Transcript, String> {
        self.run_file(
            Input::Selected(media_id),
            model,
            None,
            started,
            allow_playback,
            |_| {},
        )
        .await
    }

    pub async fn run_file(
        &self,
        input: Input<'_>,
        model: &str,
        recovery: Option<(&RecoveryStore, Option<&str>)>,
        started: impl FnOnce(String) -> Result<(), String>,
        allow_playback: impl FnOnce(&Path) -> Result<(), String>,
        progress: impl Fn(FileProgress),
    ) -> Result<Transcript, String> {
        self.run_file_with_options(
            input,
            FileOptions {
                model,
                recovery,
                diarization_backend: DiarizationBackend::Sherpa,
                input_language: FileLanguage::Auto,
            },
            started,
            allow_playback,
            progress,
        )
        .await
    }

    pub async fn run_file_with_options(
        &self,
        input: Input<'_>,
        options: FileOptions<'_>,
        started: impl FnOnce(String) -> Result<(), String>,
        allow_playback: impl FnOnce(&Path) -> Result<(), String>,
        progress: impl Fn(FileProgress),
    ) -> Result<Transcript, String> {
        let FileOptions {
            model,
            recovery,
            diarization_backend,
            input_language,
        } = options;
        let checkpoint = match recovery {
            Some((store, Some(id))) => Some(
                store
                    .status()?
                    .filter(|info| info.id == id)
                    .ok_or("선택한 진행 기록이 없습니다.")?,
            ),
            _ => None,
        };
        let settings = self.openai.as_ref().map(OpenAi::settings);
        let openai_enabled = settings.as_ref().is_some_and(|s| s.file_transcription);
        let (provider, model, input_language, diarization_backend) = match &checkpoint {
            Some(info) => (
                info.provider,
                info.model.as_str(),
                info.input_language,
                info.diarization_backend,
            ),
            None => {
                if openai_enabled != (model == FILE_MODEL) {
                    return Err(
                        "파일 전사 설정이 바뀌었습니다. 전사 모델을 확인하고 다시 시작해 주세요."
                            .into(),
                    );
                }
                (
                    if openai_enabled {
                        FileProvider::OpenAi
                    } else {
                        FileProvider::Local
                    },
                    model,
                    input_language,
                    diarization_backend,
                )
            }
        };
        match provider {
            FileProvider::Local if !self.models().iter().any(|m| m == model) => {
                return Err(if checkpoint.is_some() {
                    "진행 기록의 로컬 전사 모델을 설치한 뒤 다시 시도해 주세요."
                } else {
                    "설치된 전사 모델을 선택해 주세요."
                }
                .into());
            }
            FileProvider::OpenAi if model != FILE_MODEL => {
                return Err("진행 기록에 저장된 OpenAI 전사 모델을 사용할 수 없습니다.".into());
            }
            _ => {}
        }
        if input_language != FileLanguage::Auto && !self.supports_fixed_language(model) {
            return Err("Qwen3-ASR 언어 지정을 사용하려면 전사 실행기를 갱신해 주세요.".into());
        }
        let (mut job, media) = match input {
            Input::Selected(id) => {
                let job = self.begin_job(Some(id))?;
                let media = job.selected.clone().ok_or("파일을 다시 선택해 주세요.")?;
                (job, media)
            }
            Input::Reconnect(path) => (self.begin_job(None)?, Self::media_file(path)?),
        };
        started(job.id.clone())?;
        let engine = match provider {
            FileProvider::Local => Engine::selected(self, model, input_language),
            FileProvider::OpenAi
                if checkpoint
                    .as_ref()
                    .is_some_and(|info| info.next_sample == info.total_samples) =>
            {
                Engine::OpenAi(None)
            }
            FileProvider::OpenAi => {
                let (openai, settings) = self
                    .openai
                    .as_ref()
                    .zip(settings.as_ref())
                    .filter(|(_, settings)| settings.file_transcription)
                    .ok_or("OpenAI 진행 기록을 이어서 전사하려면 설정에서 OpenAI 파일 전사를 켜 주세요.")?;
                let session = tokio::select! {
                    biased;
                    _ = job.stop.changed() => return Err(CANCELLED.into()),
                    result = openai.session_for(settings, &[Feature::FileTranscription]) => {
                        result.map_err(openai::Error::message)?
                    }
                };
                Engine::OpenAi(session)
            }
        };
        let start = Instant::now();
        let (temp, duration_ms, audio_sha256) = self.prepare(&media, &mut job.stop).await?;
        let wav = temp.path().join("input.wav");
        let prefix = temp.path().join("result");
        let assets = engine.assets(job.stop.clone()).await?;
        let verify_assets = || assets.as_ref().map(provenance::Assets::verify).transpose();
        verify_assets()?;
        let chunks = match provider {
            FileProvider::Local => recovery::LOCAL_CHUNKS,
            FileProvider::OpenAi => recovery::OPENAI_CHUNKS,
        };
        let chunked = recovery.is_some() || provider == FileProvider::OpenAi;
        let (id, source_name, batch, elapsed_ms, lease) = if chunked {
            let total = hound::WavReader::open(&wav)
                .map_err(|_| "오디오 길이를 읽지 못했습니다.")?
                .duration();
            let mut retained = if let Some((store, resume)) = recovery {
                let identity = match &assets {
                    // Keep the identity of existing local checkpoints byte-for-byte.
                    Some(assets) => serde_json::to_string(&(
                        chunks.name,
                        &audio_sha256,
                        model,
                        &assets.model,
                        &assets.worker,
                        engine.version(),
                        engine.options(input_language),
                        std::env::consts::ARCH,
                        std::env::consts::OS,
                    )),
                    None => serde_json::to_string(&(
                        chunks.name,
                        &audio_sha256,
                        provider,
                        model,
                        engine.version(),
                        engine.options(input_language),
                    )),
                }
                .map_err(|_| "진행 기록을 준비하지 못했습니다.")?;
                let (lease, info) = store.open(
                    resume,
                    &media.name,
                    model,
                    &identity,
                    total,
                    recovery::JobSettings {
                        provider,
                        diarization_backend,
                        input_language,
                    },
                )?;
                progress(FileProgress::Checkpoint(info.clone()));
                Some((lease, info))
            } else {
                None
            };
            let mut first = retained.as_ref().map_or(0, |(_, info)| info.next_sample);
            let mut batch = recovery::Batch::default();
            let chunk = temp.path().join("chunk.wav");
            while first < total {
                if *job.stop.borrow() {
                    return Err(CANCELLED.into());
                }
                let tick = Instant::now();
                let source = wav.clone();
                let path = chunk.clone();
                let stop = job.stop.clone();
                let (end, silent) = tokio::task::spawn_blocking(move || {
                    recovery::write_chunk(&source, &path, first, total, chunks, &stop)
                })
                .await
                .map_err(|_| "오디오 구간 준비가 중단됐습니다.")??;
                let part = if silent {
                    recovery::Batch::default()
                } else {
                    engine
                        .decode(
                            &chunk,
                            &prefix,
                            u64::from(first) / 16,
                            u64::from(end) / 16,
                            input_language,
                            &mut job.stop,
                        )
                        .await?
                };
                verify_assets()?;
                if *job.stop.borrow() {
                    return Err(CANCELLED.into());
                }
                if let Some((lease, info)) = retained.as_mut() {
                    lease.commit(info, end, &part, tick.elapsed().as_millis() as u64)?;
                    progress(FileProgress::Checkpoint(info.clone()));
                } else {
                    batch.append(part);
                }
                first = end;
            }
            // The playback lease should retain only the normalized source.
            if chunk.is_file() {
                std::fs::remove_file(chunk).map_err(|_| "임시 구간을 정리하지 못했습니다.")?;
            }
            let (id, source_name, mut batch, elapsed, lease) = match retained {
                Some((lease, info)) => {
                    let (batch, elapsed) = lease.result()?;
                    (info.id, info.source_name, batch, elapsed, Some(lease))
                }
                None => (
                    Uuid::new_v4().to_string(),
                    media.name.clone(),
                    batch,
                    start.elapsed().as_millis() as u64,
                    None,
                ),
            };
            if batch.settings.is_empty() {
                batch.settings = format!("{} (digital silence)", engine.options(input_language));
            }
            if batch.language.is_empty() {
                batch.language = input_language.code().into();
            }
            (id, source_name, batch, elapsed, lease)
        } else {
            let batch = engine
                .decode(&wav, &prefix, 0, duration_ms, input_language, &mut job.stop)
                .await?;
            verify_assets()?;
            (
                Uuid::new_v4().to_string(),
                media.name.clone(),
                batch,
                start.elapsed().as_millis() as u64,
                None,
            )
        };
        // Speaker numbering applies to the whole meeting, including resumed ASR chunks.
        let cached = lease
            .as_ref()
            .map(|l| l.speakers(&id))
            .transpose()?
            .flatten();
        let diarization = match cached {
            Some(result) => result,
            None => {
                let (speaker_stop, mut speaker_rx) = watch::channel(false);
                {
                    let mut session = self.session.lock().unwrap();
                    if session.closing || *job.stop.borrow() {
                        return Err(CANCELLED.into());
                    }
                    session.speaker_stop = Some(speaker_stop);
                }
                progress(FileProgress::Diarizing);
                let result = diarization::analyze(
                    self,
                    &wav,
                    duration_ms,
                    &batch.segments,
                    provider,
                    &mut speaker_rx,
                    diarization_backend,
                )
                .await;
                self.session.lock().unwrap().speaker_stop = None;
                if *job.stop.borrow() {
                    return Err(CANCELLED.into());
                }
                let result = match result {
                    Ok(done) => done,
                    Err(_) if *speaker_rx.borrow() => diarization::Diarization::Skipped,
                    Err(error) => return Err(error),
                };
                if matches!(
                    result,
                    diarization::Diarization::Complete { .. } | diarization::Diarization::NoSpeech
                ) {
                    if let Some(lease) = &lease {
                        lease.finish_speakers(&id, &result)?;
                    }
                }
                result
            }
        };
        {
            let mut session = self.session.lock().unwrap();
            if session.closing || *job.stop.borrow() {
                return Err(CANCELLED.into());
            }
            allow_playback(&wav)?;
            session.selected = Some(media.clone());
            session.playback = Some(temp);
        }
        let (model_sha256, worker_sha256) = assets
            .map(|assets| (assets.model, assets.worker))
            .unwrap_or_default();
        Ok(Transcript {
            playback_path: wav,
            media_id: media.id,
            draft: TranscriptDraft {
                id,
                audio_sha256,
                source_name,
                diarization: Some(diarization),
                engine_version: engine.version().into(),
                provenance: Some(Provenance {
                    provider,
                    model_sha256,
                    worker_sha256,
                    input_language,
                    settings: if chunked {
                        format!("{}, {}", batch.settings, chunks.name)
                    } else {
                        batch.settings
                    },
                    device_policy: engine.device().into(),
                    platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
                }),
                model: model.into(),
                language: batch.language,
                duration_ms,
                elapsed_ms,
                segments: batch.segments,
            },
        })
    }
}

#[derive(Deserialize)]
struct WhisperOutput {
    settings: Option<String>,
    result: Language,
    transcription: Vec<WhisperSegment>,
}
#[derive(Deserialize)]
struct Language {
    language: String,
}
#[derive(Deserialize)]
struct WhisperSegment {
    offsets: Offsets,
    text: String,
}
#[derive(Deserialize)]
struct Offsets {
    from: u64,
    to: u64,
}

async fn run_child(
    mut command: Command,
    cancelled: &mut watch::Receiver<bool>,
    failure: &str,
) -> Result<(), String> {
    if *cancelled.borrow() {
        return Err(CANCELLED.into());
    }
    let is_cohere = Path::new(command.as_std().get_program()).ends_with("cohere/crispasr");
    let supervisor = supervisor::bundled_executable();
    let supervised = supervisor.is_some();
    if let Some(exe) = supervisor {
        let mut wrapper = Command::new(exe);
        wrapper
            .arg("--supervise-asr")
            .arg(command.as_std().get_program())
            .args(command.as_std().get_args());
        for (key, value) in command.as_std().get_envs() {
            if let Some(value) = value {
                wrapper.env(key, value);
            } else {
                wrapper.env_remove(key);
            }
        }
        command = wrapper;
    }
    if is_cohere {
        // Keep CrispASR's settings tied to the recorded arguments in both launch modes.
        for (key, _) in std::env::vars_os() {
            if key
                .to_str()
                .is_some_and(|name| name.starts_with("CRISPASR_"))
            {
                command.env_remove(key);
            }
        }
    }
    let mut child = command
        .stdin(if supervised {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(!supervised)
        .spawn()
        .map_err(|_| failure.to_owned())?;
    // Child::wait closes attached stdin; keep this pipe until cancellation or return.
    let lease = child.stdin.take();
    tokio::select! {
        biased;
        _=cancelled.changed() => {
            if supervised {
                drop(lease);
                let _ = child.wait().await;
            } else {
                let _ = child.kill().await;
            }
            Err(CANCELLED.into())
        }
        status=child.wait()=> match status {
            Ok(s) if s.success()=>Ok(()),
            _=>Err(failure.into()),
        }
    }
}
