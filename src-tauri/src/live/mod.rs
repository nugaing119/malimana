//! Subtitles from an explicitly started audio session.
mod apple;
mod archive;
mod audio_file;
mod autosave;
pub use autosave::AutoArchive;
mod capture;
mod cohere;
mod cohere_korean;
mod continuity;
mod device;
mod en_ko;
pub(crate) mod glossary;
mod language;
mod polarity;
mod realtime;
mod schedule;
mod speech;
mod translation_check;
pub(crate) use translation_check::mentions_money;
mod translation_meaning;
mod worker;

use crate::{
    model_install::{AvailableModel, LiveModelId, ModelId, TranslationModelId},
    openai::{Feature, Session, Settings},
    translation::{Direction, LiveContext, LiveRepair, LiveWorkerLease},
    AppCore, TranslationRequest,
};
pub use apple::AppleSpeechStatus;
pub(crate) use archive::quality::RepeatWindow;
pub use archive::quality::{FinishedSummary, TranslationGap};
use archive::Recording;
pub use archive::{
    GlossaryCandidateEvidence, LiveHistory, SavedCaption, SavedSession, SessionSummary,
};
use capture::{capture_error, Capture};
use cohere::CohereRecognizer;
use continuity::{Boundary, KoreanWindow, Preview};
use glossary::LiveGlossary;
use language::has_unexpected_script;
use realtime::{Caption, Connections, Mode};
use serde::{Deserialize, Serialize};
use speech::{Speech, Utterance};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit};
use translation_check::Verification;
use worker::Recognizer;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum LiveDirection {
    #[serde(rename = "ko-en")]
    KoreanToEnglish,
    #[serde(rename = "en-ko")]
    EnglishToKorean,
    #[serde(rename = "ko-ko")]
    KoreanOnly,
    #[serde(rename = "en-en")]
    EnglishOnly,
}

impl LiveDirection {
    pub(crate) fn source_language(self) -> &'static str {
        match self {
            Self::KoreanToEnglish | Self::KoreanOnly => "ko",
            Self::EnglishToKorean | Self::EnglishOnly => "en",
        }
    }

    pub(crate) fn translation(self) -> Option<Direction> {
        match self {
            Self::KoreanToEnglish => Some(Direction::KoreanToEnglish),
            Self::EnglishToKorean => Some(Direction::EnglishToKorean),
            Self::KoreanOnly | Self::EnglishOnly => None,
        }
    }

    fn target_language(self) -> Option<&'static str> {
        match self.translation() {
            Some(Direction::KoreanToEnglish) => Some("en"),
            Some(Direction::EnglishToKorean) => Some("ko"),
            None => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LiveEngine {
    WhisperSmall,
    WhisperMedium,
    WhisperTurboFp16,
    WhisperTurboQ5,
    #[serde(rename = "cohere_transcribe_2")]
    CohereTranscribe2,
    AppleSpeech,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSetupStatus {
    whisper_hint_bytes: usize,
    device: &'static device::Device,
    recommended_engine: LiveEngine,
    automatic_engine: LiveEngine,
    supported: bool,
    microphone_blocked: bool,
    whisper_runtime: bool,
    whisper_small: bool,
    whisper_medium: bool,
    whisper_turbo_fp16: bool,
    whisper_turbo_q5: bool,
    cohere_transcribe_2: bool,
}

#[derive(Clone, Copy)]
enum WhisperModel {
    Small,
    Medium,
    TurboFp16,
    TurboQ5,
}

impl WhisperModel {
    fn engine(self) -> LiveEngine {
        match self {
            Self::Small => LiveEngine::WhisperSmall,
            Self::Medium => LiveEngine::WhisperMedium,
            Self::TurboFp16 => LiveEngine::WhisperTurboFp16,
            Self::TurboQ5 => LiveEngine::WhisperTurboQ5,
        }
    }

    fn path(self, small: &Path) -> PathBuf {
        match self {
            Self::Small => small.to_owned(),
            Self::Medium | Self::TurboFp16 | Self::TurboQ5 => {
                small.with_file_name(self.model_id().name())
            }
        }
    }

    fn model_id(self) -> LiveModelId {
        match self {
            Self::Small => LiveModelId::WhisperSmall,
            Self::Medium => LiveModelId::Medium,
            Self::TurboFp16 => LiveModelId::WhisperTurboFp16,
            Self::TurboQ5 => LiveModelId::WhisperTurboQ5,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WhisperTranslator {
    #[default]
    Apple,
    #[serde(rename = "qwen_2b")]
    Qwen2B,
    #[serde(rename = "qwen_4b")]
    Qwen4B,
    Common,
}

#[derive(Clone, Copy)]
enum WhisperText {
    OnDevice(WhisperTranslator),
    OpenAi,
    None,
}

#[derive(Clone, Copy)]
enum Route {
    Local {
        model: WhisperModel,
        text: WhisperText,
    },
    Cohere {
        openai_text: bool,
    },
    AppleSpeech {
        language: &'static str,
        target: Option<&'static str>,
    },
    OpenAiTranscription(&'static str),
    OpenAiTranslation(&'static str),
}

impl Route {
    fn select(
        settings: &Settings,
        direction: LiveDirection,
        engine: LiveEngine,
        translator: WhisperTranslator,
    ) -> Result<Self, String> {
        let openai_text = direction.translation().is_some() && settings.live_translation;
        if engine == LiveEngine::CohereTranscribe2 {
            return if settings.live_transcription {
                Err("Cohere Transcribe 2를 사용하려면 OpenAI 실시간 전사를 꺼 주세요.".into())
            } else {
                Ok(Self::Cohere { openai_text })
            };
        }
        if engine == LiveEngine::AppleSpeech {
            return if settings.live_transcription {
                Err("Apple SpeechTranscriber를 사용하려면 OpenAI 실시간 전사를 꺼 주세요.".into())
            } else {
                Ok(Self::AppleSpeech {
                    language: direction.source_language(),
                    target: direction.target_language(),
                })
            };
        }
        let model = match engine {
            LiveEngine::WhisperMedium if settings.live_transcription => {
                return Err("Whisper Medium을 사용하려면 OpenAI 실시간 전사를 꺼 주세요.".into());
            }
            LiveEngine::WhisperTurboFp16 if settings.live_transcription => {
                return Err(
                    "Whisper Turbo FP16을 사용하려면 OpenAI 실시간 전사를 꺼 주세요.".into(),
                );
            }
            LiveEngine::WhisperMedium => WhisperModel::Medium,
            LiveEngine::WhisperTurboFp16 => WhisperModel::TurboFp16,
            LiveEngine::WhisperTurboQ5 if settings.live_transcription => {
                return Err("Whisper Turbo Q5를 사용하려면 OpenAI 실시간 전사를 꺼 주세요.".into());
            }
            LiveEngine::WhisperTurboQ5 => WhisperModel::TurboQ5,
            _ => WhisperModel::Small,
        };
        Ok(match (settings.live_transcription, openai_text) {
            (true, true) => Self::OpenAiTranslation(match direction {
                LiveDirection::KoreanToEnglish => "en",
                _ => "ko",
            }),
            (true, false) => Self::OpenAiTranscription(direction.source_language()),
            (false, _) => Self::Local {
                model,
                text: if direction.translation().is_none() {
                    WhisperText::None
                } else if openai_text {
                    WhisperText::OpenAi
                } else {
                    WhisperText::OnDevice(translator)
                },
            },
        })
    }

    fn features(self) -> &'static [Feature] {
        if self.uses_openai_text() {
            return &[Feature::LiveTranslation];
        }
        match self {
            Self::Local { .. } | Self::Cohere { .. } | Self::AppleSpeech { .. } => &[],
            Self::OpenAiTranscription(_) => &[Feature::LiveTranscription],
            Self::OpenAiTranslation(_) => &[Feature::LiveTranscription, Feature::LiveTranslation],
        }
    }

    fn mode(self) -> Option<Mode> {
        match self {
            Self::Local { .. } | Self::Cohere { .. } | Self::AppleSpeech { .. } => None,
            Self::OpenAiTranscription(language) => Some(Mode::Transcription(language)),
            Self::OpenAiTranslation(language) => Some(Mode::Translation(language)),
        }
    }

    fn uses_local_text(self) -> bool {
        matches!(
            self,
            Self::Local {
                text: WhisperText::OnDevice(
                    WhisperTranslator::Qwen2B
                        | WhisperTranslator::Qwen4B
                        | WhisperTranslator::Common
                ),
                ..
            } | Self::Cohere { openai_text: false }
                | Self::OpenAiTranscription(_)
        )
    }

    fn uses_openai_text(self) -> bool {
        matches!(
            self,
            Self::Local {
                text: WhisperText::OpenAi,
                ..
            } | Self::Cohere { openai_text: true }
        )
    }

    fn local_engine(self) -> Option<LiveEngine> {
        match self {
            Self::Local { model, .. } => Some(model.engine()),
            Self::Cohere { .. } => Some(LiveEngine::CohereTranscribe2),
            Self::AppleSpeech { .. } => Some(LiveEngine::AppleSpeech),
            _ => None,
        }
    }

    fn whisper_translator(self) -> Option<WhisperTranslator> {
        match self {
            Self::Local {
                text: WhisperText::OnDevice(provider),
                ..
            } => Some(provider),
            _ => None,
        }
    }

    fn explicit_translation_model(self) -> Option<TranslationModelId> {
        match self.whisper_translator() {
            Some(WhisperTranslator::Qwen2B) => Some(TranslationModelId::Qwen2B),
            Some(WhisperTranslator::Qwen4B) => Some(TranslationModelId::Qwen4B),
            _ => None,
        }
    }

    fn uses_apple_translation(self) -> bool {
        matches!(
            self,
            Self::AppleSpeech {
                target: Some(_),
                ..
            }
        ) || self.whisper_translator() == Some(WhisperTranslator::Apple)
    }

    async fn prepare_text(
        self,
        core: &AppCore,
        direction: LiveDirection,
        apple_worker: &Path,
    ) -> Result<(Option<LiveWorkerLease>, Option<apple::Translator>), String> {
        let Some(target) = direction.target_language() else {
            return Ok((None, None));
        };
        if self.uses_apple_translation() {
            let apple =
                apple::Translator::open(apple_worker, direction.source_language(), target).await?;
            return Ok((None, Some(apple)));
        }
        if self.uses_local_text() {
            let model = self.explicit_translation_model();
            let lease = core
                .prepare_live_translation(model)
                .await
                .map_err(|error| error.message())?;
            return Ok((Some(lease), None));
        }
        Ok((None, None))
    }

    fn parse_glossary(self, text: &str) -> Result<LiveGlossary, String> {
        let glossary = LiveGlossary::parse(text)?;
        if !matches!(self, Self::Local { .. } | Self::Cohere { .. }) && !glossary.is_empty() {
            return Err("용어집은 실시간 Whisper 또는 Cohere 자막에서 사용할 수 있습니다.".into());
        }
        Ok(glossary)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(i32)]
pub enum CaptureSource {
    Microphone = 1,
    System = 2,
    Both = 3,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(i32)]
pub enum AudioInput {
    Microphone = 1,
    System = 2,
}

impl AudioInput {
    const ALL: [Self; 2] = [Self::Microphone, Self::System];

    const fn index(self) -> usize {
        match self {
            Self::Microphone => 0,
            Self::System => 1,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SubtitleEvent {
    Preparing,
    AudioSavePending,
    AudioSaved {
        path: PathBuf,
        partial: bool,
    },
    AudioSaveFailed {
        message: String,
    },
    LibrarySaved {
        receipt: crate::transcript_store::CaptionSaveReceipt,
    },
    LibrarySaveFailed {
        message: String,
    },
    EngineSelected {
        engine: LiveEngine,
    },
    SessionStarted {
        id: String,
    },
    Capturing,
    InputLevel {
        input: AudioInput,
        level: u8,
    },
    Paused {
        automatic: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    Finishing,
    Preview {
        input: AudioInput,
        sequence: u64,
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        translation: Option<String>,
    },
    Discarded {
        input: AudioInput,
        sequence: u64,
    },
    Original {
        input: AudioInput,
        sequence: u64,
        text: String,
        end_ms: u64,
        after_speech_ms: u64,
    },
    Translation {
        sequence: u64,
        text: String,
        after_speech_ms: u64,
    },
    Skipped,
    TranslationUnavailable {
        sequence: u64,
        message: String,
    },
    PermissionRequired {
        input: AudioInput,
    },
    Failed {
        message: String,
    },
    Stopped,
}

struct AudioPacket {
    input: AudioInput,
    pcm: Vec<f32>,
    received: Instant,
}

type SendEvent = Arc<dyn Fn(SubtitleEvent) -> bool + Send + Sync>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SessionControl {
    Running,
    PauseRequested,
    SleepRequested,
    Paused,
    SleepPaused,
    Stopped,
}

pub struct LiveTranslation {
    recognizer: PathBuf,
    weights: PathBuf,
    install_directory: Option<PathBuf>,
    bundled_model_directory: Option<PathBuf>,
    history: LiveHistory,
    audio_slot: Arc<tokio::sync::Semaphore>,
    next_token: AtomicU64,
    active: Mutex<Option<(u64, watch::Sender<SessionControl>)>>,
}

impl LiveTranslation {
    pub fn preview_glossary(
        text: &str,
        original: &str,
        direction: LiveDirection,
        heard: &str,
    ) -> Result<String, String> {
        let glossary = LiveGlossary::parse(text)?;
        if !glossary.attests(original, direction.source_language(), &[heard.to_owned()]) {
            return Err("원문에 있는 단어나 표현을 선택해 주세요.".into());
        }
        Ok(glossary
            .apply(original, direction.source_language(), None)
            .0)
    }

    pub fn validate_glossary(text: &str) -> Result<(), String> {
        LiveGlossary::parse(text).map(|_| ())
    }

    pub fn new(recognizer: PathBuf, weights: PathBuf, history: LiveHistory) -> Self {
        Self {
            recognizer,
            weights,
            install_directory: None,
            bundled_model_directory: None,
            history,
            audio_slot: Arc::new(tokio::sync::Semaphore::new(1)),
            next_token: AtomicU64::new(1),
            active: Mutex::new(None),
        }
    }

    pub fn with_model_install_directory(mut self, directory: PathBuf) -> Self {
        self.install_directory = Some(directory);
        self
    }

    pub fn with_bundled_model_directory(mut self, directory: PathBuf) -> Self {
        self.bundled_model_directory = Some(directory);
        self
    }

    fn model_weights(&self, model: LiveModelId) -> PathBuf {
        if let Some(path) = self.install_directory.as_ref().map(|dir| model.path(dir)) {
            if model.matches_size(&path) {
                return path;
            }
        }
        let sidecar = match model {
            LiveModelId::WhisperSmall => WhisperModel::Small.path(&self.weights),
            LiveModelId::Medium => WhisperModel::Medium.path(&self.weights),
            LiveModelId::WhisperTurboFp16 => WhisperModel::TurboFp16.path(&self.weights),
            LiveModelId::WhisperTurboQ5 => WhisperModel::TurboQ5.path(&self.weights),
            LiveModelId::CohereTranscribe2 => self.cohere_models().join(model.name()),
        };
        // Prefer valid models the user already installed. Only the standard
        // Whisper model is supplied by the signed distribution.
        if model == LiveModelId::WhisperTurboFp16 && !model.matches_size(&sidecar) {
            if let Some(bundled) = self
                .bundled_model_directory
                .as_ref()
                .map(|dir| model.path(dir))
            {
                if model.matches_size(&bundled) {
                    return bundled;
                }
            }
        }
        sidecar
    }

    fn installed_model_bytes(&self, model: LiveModelId) -> Option<u64> {
        let weights = self.model_weights(model);
        let file = weights.metadata().ok().filter(|file| file.is_file())?;
        // Manually provided Small weights can have a different quantization.
        let legacy_small = model == LiveModelId::WhisperSmall && weights == self.weights;
        (legacy_small || file.len() == model.bytes()).then_some(file.len())
    }

    fn model_installed(&self, model: LiveModelId) -> bool {
        self.installed_model_bytes(model).is_some()
    }

    fn model_runtime_available(&self, model: LiveModelId) -> bool {
        cfg!(all(target_os = "macos", target_arch = "aarch64"))
            && match model {
                LiveModelId::CohereTranscribe2 => {
                    CohereRecognizer::runtime_available(&self.cohere_runtime())
                }
                _ => self.whisper_runtime_available(),
            }
    }

    pub fn model_availability(&self, model: LiveModelId) -> AvailableModel {
        let installed_bytes = self.installed_model_bytes(model);
        AvailableModel {
            model: ModelId::Caption(model),
            installed: installed_bytes.is_some(),
            installed_bytes,
            runtime_ready: self.model_runtime_available(model),
        }
    }

    pub fn caption_model_availability(&self) -> [AvailableModel; LiveModelId::ALL.len()] {
        LiveModelId::ALL.map(|model| self.model_availability(model))
    }

    fn apple_worker(&self) -> PathBuf {
        self.recognizer.with_file_name("apple-speech-live")
    }

    pub async fn apple_speech_status(&self, direction: LiveDirection) -> AppleSpeechStatus {
        apple::status(
            &self.apple_worker(),
            direction.source_language(),
            direction.target_language(),
        )
        .await
    }

    pub async fn apple_translation_status(&self, direction: LiveDirection) -> AppleSpeechStatus {
        let Some(target) = direction.target_language() else {
            return AppleSpeechStatus::Unavailable;
        };
        apple::probe(
            &self.apple_worker(),
            "--translate",
            direction.source_language(),
            Some(target),
        )
        .await
    }

    pub fn turbo_fp16_available(&self) -> bool {
        self.whisper_runtime_available() && self.model_installed(LiveModelId::WhisperTurboFp16)
    }

    fn whisper_runtime_available(&self) -> bool {
        self.recognizer.is_file() && self.recognizer.with_file_name(worker::VAD_MODEL).is_file()
    }

    fn cohere_runtime(&self) -> PathBuf {
        self.recognizer.with_file_name("cohere")
    }

    fn cohere_models(&self) -> PathBuf {
        self.weights
            .parent()
            .unwrap_or(Path::new(""))
            .with_file_name("cohere-asr")
    }

    fn cohere_available(&self) -> bool {
        CohereRecognizer::runtime_available(&self.cohere_runtime())
            && self.model_installed(LiveModelId::CohereTranscribe2)
    }

    pub fn setup_status(&self) -> LiveSetupStatus {
        let device = device::current();
        let runtime = self.whisper_runtime_available();
        let small = self.model_installed(LiveModelId::WhisperSmall);
        let fp16 = runtime && self.model_installed(LiveModelId::WhisperTurboFp16);
        let q5 = runtime && self.model_installed(LiveModelId::WhisperTurboQ5);
        LiveSetupStatus {
            whisper_hint_bytes: glossary::MAX_PROMPT_BYTES,
            device,
            recommended_engine: device.recommended(),
            automatic_engine: device.automatic(fp16, q5, small),
            supported: cfg!(target_os = "macos"),
            microphone_blocked: capture::microphone_blocked(),
            whisper_runtime: runtime,
            whisper_small: small,
            whisper_medium: self.model_installed(LiveModelId::Medium),
            whisper_turbo_fp16: fp16,
            whisper_turbo_q5: q5,
            cohere_transcribe_2: self.cohere_available(),
        }
    }

    fn default_engine(&self, settings: &Settings) -> LiveEngine {
        if settings.live_transcription {
            LiveEngine::WhisperSmall
        } else {
            self.setup_status().automatic_engine
        }
    }

    pub fn start(
        self: &Arc<Self>,
        core: Arc<AppCore>,
        source: CaptureSource,
        direction: LiveDirection,
        engine: Option<LiveEngine>,
        whisper_translator: WhisperTranslator,
        glossary_text: Option<&str>,
        asr_permit: OwnedSemaphorePermit,
        emit: impl Fn(SubtitleEvent) -> bool + Send + Sync + 'static,
    ) -> Result<u64, String> {
        self.start_archiving(
            core,
            source,
            direction,
            engine,
            whisper_translator,
            glossary_text,
            true,
            asr_permit,
            None,
            None,
            emit,
        )
    }

    pub fn start_archiving(
        self: &Arc<Self>,
        core: Arc<AppCore>,
        source: CaptureSource,
        direction: LiveDirection,
        engine: Option<LiveEngine>,
        whisper_translator: WhisperTranslator,
        glossary_text: Option<&str>,
        glossary_hints: bool,
        asr_permit: OwnedSemaphorePermit,
        archive: Option<AutoArchive>,
        audio_folder: Option<PathBuf>,
        emit: impl Fn(SubtitleEvent) -> bool + Send + Sync + 'static,
    ) -> Result<u64, String> {
        if !cfg!(target_os = "macos") {
            return Err("현재 실시간 번역은 macOS에서 지원합니다.".into());
        }
        let settings = core.openai().settings();
        let automatic = engine.is_none();
        let engine = engine.unwrap_or_else(|| self.default_engine(&settings));
        let allow_small_fallback = automatic && engine == LiveEngine::WhisperTurboFp16;
        let route = Route::select(&settings, direction, engine, whisper_translator)?;
        let mut glossary = route.parse_glossary(glossary_text.unwrap_or_default())?;
        glossary.suppress_prompt = !glossary_hints;
        if let Route::Local { model, .. } = route {
            if !self.recognizer.is_file() {
                return Err("실시간 Whisper 실행기를 설치해 주세요.".into());
            }
            if !allow_small_fallback && !self.model_installed(model.model_id()) {
                return Err(match model {
                    WhisperModel::Small => "실시간 자막에 사용할 Whisper Small을 설치해 주세요.",
                    WhisperModel::Medium => "실시간 자막에 사용할 Whisper Medium을 설치해 주세요.",
                    WhisperModel::TurboFp16 => {
                        "실시간 자막에 사용할 Whisper Turbo FP16 모델을 설치해 주세요."
                    }
                    WhisperModel::TurboQ5 => {
                        "실시간 자막에 사용할 Whisper Turbo Q5 모델을 설치해 주세요."
                    }
                }
                .into());
            }
        }
        if matches!(route, Route::Cohere { .. }) && !self.cohere_available() {
            return Err("Cohere 실행기, 2B Q8 모델과 음성 감지 모델을 준비해 주세요.".into());
        }
        let audio_slot = audio_folder
            .as_ref()
            .map(|_| self.audio_slot.clone().try_acquire_owned())
            .transpose()
            .map_err(|_| {
                "이전 녹음이 저장 중입니다. 녹음을 끄면 자막을 바로 시작할 수 있습니다."
            })?;
        let (control, receiver) = watch::channel(SessionControl::Running);
        let mut active = self.active.lock().unwrap();
        if active.is_some() {
            return Err("실시간 번역 세션이 이미 실행 중입니다.".into());
        }
        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        *active = Some((token, control.clone()));
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let emit: SendEvent = Arc::new(emit);
            let audio =
                audio_folder.map(|folder| audio_file::Recorder::start(folder, source, &emit));
            let outcome = service
                .run(
                    &core,
                    source,
                    direction,
                    route,
                    allow_small_fallback,
                    &glossary,
                    &settings,
                    &control,
                    receiver,
                    archive,
                    audio.as_ref().map(|file| file.tap.clone()),
                    emit.clone(),
                )
                .await;
            drop(asr_permit);
            let interrupted = outcome.is_err();
            if let Err(message) = outcome {
                emit(SubtitleEvent::Failed { message });
            }
            let stopped = || {
                service.active.lock().unwrap().take();
                emit(SubtitleEvent::Stopped);
            };
            if let Some(file) = audio {
                // Caption history, autosave and model release have already completed.
                // Keep the original channel and quit guard alive for slow volumes.
                let finish = file.finish(&emit, interrupted);
                tokio::pin!(finish);
                if tokio::time::timeout(Duration::from_secs(1), &mut finish)
                    .await
                    .is_err()
                {
                    emit(SubtitleEvent::AudioSavePending);
                    stopped();
                    finish.await;
                    drop(audio_slot);
                    return;
                }
            }
            drop(audio_slot);
            stopped();
        });
        Ok(token)
    }

    pub fn stop(&self, token: u64) {
        if let Some((_, stop)) = self
            .active
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(id, _)| *id == token)
        {
            stop.send_replace(SessionControl::Stopped);
        }
    }

    pub fn set_paused(&self, token: u64, paused: bool) -> Result<(), String> {
        let active = self.active.lock().unwrap();
        let (_, control) = active
            .as_ref()
            .filter(|(id, _)| *id == token)
            .ok_or("실시간 자막 세션이 끝났습니다.")?;
        request_pause(control, paused)
    }

    /// Called synchronously by macOS on a lid-close edge or system sleep.
    pub fn pause_for_sleep(&self) {
        if let Some((_, control)) = self.active.lock().unwrap().as_ref() {
            control.send_if_modified(|state| match state {
                SessionControl::Running
                | SessionControl::PauseRequested
                | SessionControl::Paused => {
                    *state = SessionControl::SleepRequested;
                    true
                }
                _ => false,
            });
        }
    }

    pub async fn shutdown(&self) {
        let cancel = self
            .active
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, stop)| stop.clone());
        if let Some(stop) = cancel {
            stop.send_replace(SessionControl::Stopped);
            stop.closed().await;
        }
        // A final M4A may still be flushing after the caption session stopped.
        let _audio_finished = self.audio_slot.acquire().await;
    }

    async fn prepare_whisper(
        &self,
        model: WhisperModel,
        language: &str,
        prompt: Option<&str>,
        allow_small_fallback: bool,
    ) -> Result<(Recognizer, WhisperModel), String> {
        let weights = self.model_weights(model.model_id());
        match Recognizer::start(&self.recognizer, &weights, language, prompt).await {
            Ok(recognizer) => Ok((recognizer, model)),
            Err(_)
                if allow_small_fallback
                    && matches!(model, WhisperModel::TurboFp16)
                    && self.model_installed(LiveModelId::WhisperSmall) =>
            {
                let small = self.model_weights(LiveModelId::WhisperSmall);
                let recognizer =
                    Recognizer::start(&self.recognizer, &small, language, prompt).await?;
                Ok((recognizer, WhisperModel::Small))
            }
            Err(error) => Err(error),
        }
    }

    async fn run(
        &self,
        core: &AppCore,
        source: CaptureSource,
        direction: LiveDirection,
        route: Route,
        allow_small_fallback: bool,
        glossary: &LiveGlossary,
        settings: &Settings,
        control: &watch::Sender<SessionControl>,
        mut receiver: watch::Receiver<SessionControl>,
        archive: Option<AutoArchive>,
        tap: Option<audio_file::Tap>,
        emit: SendEvent,
    ) -> Result<(), String> {
        if !emit(SubtitleEvent::Preparing) {
            return Ok(());
        }
        let next_sequence = AtomicU64::new(0);
        let incomplete = Arc::new(AtomicBool::new(false));
        let status = incomplete.clone();
        let emit: SendEvent = Arc::new(move |event| {
            if matches!(event, SubtitleEvent::Skipped) {
                status.store(true, Ordering::Relaxed);
            }
            let delivered = emit(event);
            if !delivered {
                status.store(true, Ordering::Relaxed);
            }
            delivered
        });
        let mut live_worker = None;
        let mut recording: Option<Recording> = None;
        let mut engines: Option<CaptionEngines> = None;
        let mut route = route;
        let mut initial_fallback = allow_small_fallback;
        let mut resuming_after_sleep = false;
        let mut resume_error = None;
        let outcome = async {
            loop {
                let state = *receiver.borrow_and_update();
                match state {
                    SessionControl::Stopped => return Ok(()),
                    SessionControl::PauseRequested | SessionControl::SleepRequested => {
                        let automatic = state == SessionControl::SleepRequested;
                        if automatic {
                            resuming_after_sleep = true;
                            // Reopen decoder pipes on explicit resume. A pre-sleep reply may be stale.
                            if let Some(mut old) = engines.take() {
                                old.stop().await;
                            }
                            if let Some(lease) = live_worker.take() {
                                core.release_live_translation(lease).await;
                            }
                        }
                        let changed = control.send_if_modified(|value| {
                            if *value != state {
                                return false;
                            }
                            *value = if automatic {
                                SessionControl::SleepPaused
                            } else {
                                SessionControl::Paused
                            };
                            true
                        });
                        if changed
                            && !emit(SubtitleEvent::Paused {
                                automatic,
                                message: resume_error.take(),
                            })
                        {
                            return Ok(());
                        }
                        continue;
                    }
                    SessionControl::Paused | SessionControl::SleepPaused => {
                        receiver
                            .changed()
                            .await
                            .map_err(|_| "실시간 자막 세션이 끝났습니다.")?;
                        continue;
                    }
                    SessionControl::Running => {}
                }

                let open = async {
                    if engines.is_none() {
                        let prepared = self
                            .prepare_engines(
                                core,
                                route,
                                direction,
                                glossary,
                                initial_fallback,
                                settings,
                                &mut live_worker,
                            )
                            .await?;
                        route = prepared.route;
                        initial_fallback = false;
                        if let Some(engine) = route.local_engine() {
                            if !emit(SubtitleEvent::EngineSelected { engine }) {
                                control.send_replace(SessionControl::Stopped);
                                return Ok(None);
                            }
                        }
                        engines = Some(prepared);
                    }
                    let session = engines.as_ref().and_then(|ready| ready.session.as_ref());
                    self.open_segment(source, route, session, &mut receiver, &emit, tap.clone())
                        .await
                };
                let mut opening_control = control.subscribe();
                let opened = tokio::select! {
                    biased;
                    _ = opening_control.wait_for(|v| *v != SessionControl::Running) => continue,
                    result = open => result,
                };
                let (mut capture, connections) = match opened {
                    Ok(Some(segment)) => segment,
                    Ok(None) => continue,
                    Err(_) if *receiver.borrow() != SessionControl::Running => continue,
                    Err(message) if resuming_after_sleep => {
                        // An audio device may still be reconnecting. Keep Save and Resume available.
                        resume_error = Some(message);
                        control.send_if_modified(|state| {
                            if *state != SessionControl::Running {
                                return false;
                            }
                            *state = SessionControl::SleepRequested;
                            true
                        });
                        continue;
                    }
                    Err(message) => return Err(message),
                };
                let ready = engines.as_mut().expect("open segment has prepared engines");
                if recording.is_none() {
                    let new = Recording::begin(
                        &self.history,
                        source,
                        direction,
                        route.local_engine(),
                        route.whisper_translator(),
                    )
                    .await?;
                    let id = new.id().to_owned();
                    recording = Some(new);
                    if !emit(SubtitleEvent::SessionStarted { id }) {
                        return Ok(());
                    }
                }
                if *receiver.borrow() != SessionControl::Running {
                    continue;
                }
                if !emit(SubtitleEvent::Capturing) {
                    return Ok(());
                }
                resuming_after_sleep = false;
                let result = self
                    .capture_text(
                        &mut capture,
                        source,
                        core,
                        direction,
                        glossary,
                        ready.recognizer.as_mut(),
                        connections,
                        ready.session.as_ref().filter(|_| route.uses_openai_text()),
                        ready.translator.as_mut(),
                        &mut receiver,
                        recording.as_ref().unwrap(),
                        &next_sequence,
                        &emit,
                    )
                    .await;
                if result.is_err() && *receiver.borrow() == SessionControl::SleepRequested {
                    // A device can disappear or a pending decode can time out across sleep.
                    // Keep committed rows and make a possibly missing tail visible.
                    if !emit(SubtitleEvent::Skipped) {
                        return Ok(());
                    }
                    continue;
                }
                if result? {
                    resume_error = Some("오디오 장치가 변경되어 일시정지했습니다. 입력 장치를 확인하고 재개해 주세요.".into());
                    self.pause_for_sleep();
                    continue;
                }
                if *receiver.borrow() == SessionControl::Running {
                    return Ok(());
                }
            }
        }
        .await;
        if let Some(ready) = engines.as_mut() {
            ready.stop().await;
        }
        if let Some(lease) = live_worker.take() {
            core.release_live_translation(lease).await;
        }
        if let Some(recording) = recording {
            let finished = recording
                .finish_session(
                    outcome.is_err() || incomplete.load(Ordering::Relaxed),
                    archive.is_some(),
                )
                .await;
            match finished {
                Ok(Some(id)) => {
                    if let Some(archive) = archive {
                        archive.save(&self.history, &id, &emit).await;
                    }
                }
                Ok(None) => {}
                Err(message) => return outcome.and(Err(message)),
            }
        }
        outcome
    }

    async fn prepare_engines(
        &self,
        core: &AppCore,
        route: Route,
        direction: LiveDirection,
        glossary: &LiveGlossary,
        allow_small_fallback: bool,
        settings: &Settings,
        live_worker: &mut Option<LiveWorkerLease>,
    ) -> Result<CaptionEngines, String> {
        let session = core
            .openai()
            .session_for(settings, route.features())
            .await
            .map_err(|e| e.message())?;
        let (recognizer, route) = match route {
            Route::Local { model, text } => {
                let prompt = glossary.prompt(direction.source_language());
                let (recognizer, model) = self
                    .prepare_whisper(
                        model,
                        direction.source_language(),
                        prompt.as_deref(),
                        allow_small_fallback,
                    )
                    .await?;
                (
                    Some(LocalRecognizer::Whisper(recognizer)),
                    Route::Local { model, text },
                )
            }
            Route::Cohere { .. } => {
                let recognizer = CohereRecognizer::start(
                    &self.cohere_runtime(),
                    &self.model_weights(LiveModelId::CohereTranscribe2),
                    direction.source_language(),
                )
                .await?;
                (Some(LocalRecognizer::Cohere(recognizer)), route)
            }
            _ => (None, route),
        };
        let (lease, translator) = route
            .prepare_text(core, direction, &self.apple_worker())
            .await?;
        *live_worker = lease;
        Ok(CaptionEngines {
            route,
            recognizer,
            session,
            translator,
        })
    }

    async fn open_segment(
        &self,
        source: CaptureSource,
        route: Route,
        session: Option<&Session>,
        receiver: &mut watch::Receiver<SessionControl>,
        emit: &SendEvent,
        tap: Option<audio_file::Tap>,
    ) -> Result<Option<(Capture, Option<Connections>)>, String> {
        let connections = if let Route::AppleSpeech { language, .. } = route {
            Some(Connections::open_apple(source, &self.apple_worker(), language).await?)
        } else if let Some(mode) = route.mode() {
            let session = session.ok_or(crate::openai::Error::Key.message())?;
            Some(Connections::open(source, mode, session.key()).await?)
        } else {
            None
        };
        if *receiver.borrow() != SessionControl::Running {
            return Ok(None);
        }
        // The caller cancels this future if sleep, pause or stop arrives while opening.
        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        let mut capture = Capture::start(token, source, receiver.clone(), tap)?;
        let status = capture.status.recv().await;
        if status != Some(0) {
            return Err(capture_error(status, emit));
        }
        Ok(Some((capture, connections)))
    }

    async fn capture_text(
        &self,
        capture: &mut Capture,
        source: CaptureSource,
        core: &AppCore,
        direction: LiveDirection,
        glossary: &LiveGlossary,
        recognizer: Option<&mut LocalRecognizer>,
        connections: Option<Connections>,
        text_session: Option<&Session>,
        apple_translation: Option<&mut apple::Translator>,
        control: &mut watch::Receiver<SessionControl>,
        recording: &Recording,
        next_sequence: &AtomicU64,
        emit: &SendEvent,
    ) -> Result<bool, String> {
        let token = capture.token();
        let draining = AtomicBool::new(false);
        let caption_control = control.clone();
        let pipeline = async {
            let mut writer =
                CaptionWriter::new(core, direction, text_session, Some(recording), emit);
            writer.control = Some(caption_control);
            writer.apple_translation = apple_translation;
            writer.glossary = Some(glossary).filter(|glossary| !glossary.is_empty());
            if let Some(connections) = connections {
                return realtime_subtitles(
                    connections,
                    &mut capture.audio,
                    &capture.overflow,
                    &draining,
                    next_sequence,
                    writer,
                )
                .await;
            }
            let recognizer = recognizer.ok_or("실시간 전사 엔진을 준비하지 못했습니다.")?;
            let (utterance_tx, utterance_rx) =
                mpsc::channel(if matches!(source, CaptureSource::Both) {
                    4
                } else {
                    2
                });
            let (preview_tx, preview_rx) = mpsc::channel(2);
            let input = collect(
                recognizer.capture_mode(direction, source, writer.apple_translation.is_some()),
                &mut capture.audio,
                &capture.overflow,
                &draining,
                next_sequence,
                utterance_tx,
                preview_tx,
                emit,
            );
            let captions = subtitles(
                recognizer,
                direction,
                utterance_rx,
                preview_rx,
                &draining,
                writer,
            );
            tokio::pin!(input, captions);
            tokio::select! {
                biased;
                result = &mut captions => result,
                () = &mut input => captions.await,
            }
        };
        tokio::pin!(pipeline);
        let mut completed = None;
        let mut device_changed = false;
        let capture_error = tokio::select! {
            biased;
            _ = control.wait_for(|value| *value != SessionControl::Running) => None,
            status = capture.status.recv() => match status {
                Some(5) => {device_changed = true; None},
                status => Some(capture_error(status, emit)),
            },
            _ = capture.levels.report(emit) => unreachable!(),
            result = &mut pipeline => {
                completed = Some(result);
                None
            },
        };
        // Closing the input sender lets the collector flush the last utterances
        // and all queued caption results before the session is marked finished.
        draining.store(true, Ordering::Relaxed);
        let stopped = Capture::stop_input(token);
        if !device_changed
            && !matches!(
                *control.borrow(),
                SessionControl::PauseRequested | SessionControl::SleepRequested
            )
        {
            emit(SubtitleEvent::Finishing);
        }
        let drain = async {
            match completed {
                Some(result) => result,
                None => pipeline.await,
            }
        };
        let native_stop = async {
            let ack = stopped.ok_or("오디오 입력을 닫지 못했습니다.")?;
            match tokio::time::timeout(Duration::from_secs(8), ack).await {
                Ok(Ok(0)) => Ok(()),
                _ => Err("macOS에서 오디오 입력 종료를 확인하지 못했습니다.".to_owned()),
            }
        };
        let (captions, stopped) = tokio::join!(drain, native_stop);
        captions?;
        capture_error.map_or(stopped, Err)?;
        Ok(device_changed)
    }
}

fn request_pause(control: &watch::Sender<SessionControl>, paused: bool) -> Result<(), String> {
    let changed = control.send_if_modified(|value| match (*value, paused) {
        (SessionControl::Running, true) => {
            *value = SessionControl::PauseRequested;
            true
        }
        (SessionControl::Paused | SessionControl::SleepPaused, false) => {
            *value = SessionControl::Running;
            true
        }
        _ => false,
    });
    changed
        .then_some(())
        .ok_or_else(|| "자막 상태가 바뀌었습니다. 잠시 후 다시 시도해 주세요.".into())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClipKind {
    Preview,
    SilentEnd { observed: usize },
    Final,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptureMode {
    Standard,
    KoreanCohere,
    EnglishSystem,
}

struct CapturedUtterance {
    input: AudioInput,
    sequence: u64,
    continued_from: Option<u64>,
    clip: Utterance,
    kind: ClipKind,
}

const INPUT_IDLE: Duration = Duration::from_millis(620);
const PREVIEW_DEADLINE: Duration = Duration::from_millis(800);
const KOREAN_SHORT_REPLIES: &[&str] = &["네", "예", "응"];

#[derive(Default)]
struct CaptionSpan {
    sequence: Option<u64>,
    predecessor: Option<u64>,
}

#[derive(Default)]
struct InputBuffer {
    speech: Speech,
    last_packet: Option<Instant>,
    span: CaptionSpan,
}

impl InputBuffer {
    fn finish_if_idle(&mut self, now: Instant) -> bool {
        if self
            .last_packet
            .is_some_and(|at| now.saturating_duration_since(at) >= INPUT_IDLE)
        {
            self.last_packet = None;
            return true;
        }
        false
    }
}

struct CaptionQueue<'a> {
    sender: &'a mpsc::Sender<CapturedUtterance>,
    previews: &'a mpsc::Sender<CapturedUtterance>,
    emit: &'a SendEvent,
    next_sequence: &'a AtomicU64,
    missed: bool,
}

impl CaptionQueue<'_> {
    fn prepare(
        &mut self,
        input: AudioInput,
        span: &mut CaptionSpan,
        clip: Utterance,
        kind: ClipKind,
    ) -> CapturedUtterance {
        let sequence = *span
            .sequence
            .get_or_insert_with(|| self.next_sequence.fetch_add(1, Ordering::Relaxed) + 1);
        let continued_from = (clip.from_ms > 0).then_some(span.predecessor).flatten();
        if kind == ClipKind::Final {
            span.sequence = None;
            span.predecessor = clip.until_ms.map(|_| sequence);
        }
        CapturedUtterance {
            input,
            sequence,
            continued_from,
            clip,
            kind,
        }
    }

    fn send(&mut self, input: AudioInput, span: &mut CaptionSpan, clip: Utterance, kind: ClipKind) {
        let work = self.prepare(input, span, clip, kind);
        self.try_send(work);
    }

    fn try_send(&mut self, work: CapturedUtterance) {
        if work.kind != ClipKind::Final {
            let _ = self.previews.try_send(work);
        } else if let Err(error) = self.sender.try_send(work) {
            self.missed = true;
            let clip = error.into_inner();
            (self.emit)(SubtitleEvent::Discarded {
                input: clip.input,
                sequence: clip.sequence,
            });
        }
    }

    async fn send_final(&mut self, work: CapturedUtterance, draining: bool) {
        if draining {
            let _ = self.sender.send(work).await;
        } else {
            self.try_send(work);
        }
    }

    async fn finish(&mut self, source: AudioInput, input: &mut InputBuffer, draining: bool) {
        if let Some(clip) = input.speech.finish() {
            let work = self.prepare(source, &mut input.span, clip, ClipKind::Final);
            self.send_final(work, draining).await;
        } else {
            self.discard(source, input);
        }
    }

    fn discard(&self, source: AudioInput, input: &mut InputBuffer) {
        if let Some(sequence) = input.span.sequence.take() {
            (self.emit)(SubtitleEvent::Discarded {
                input: source,
                sequence,
            });
        }
    }
}

async fn collect(
    mode: CaptureMode,
    audio: &mut mpsc::Receiver<AudioPacket>,
    overflow: &AtomicBool,
    draining: &AtomicBool,
    next_sequence: &AtomicU64,
    utterances: mpsc::Sender<CapturedUtterance>,
    previews: mpsc::Sender<CapturedUtterance>,
    emit: &SendEvent,
) {
    let mut inputs = [InputBuffer::default(), InputBuffer::default()];
    let mut timer = tokio::time::interval(Duration::from_millis(40));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut queue = CaptionQueue {
        sender: &utterances,
        previews: &previews,
        emit,
        next_sequence,
        missed: false,
    };
    let mut reported = false;
    loop {
        queue.missed = false;
        tokio::select! {
            biased;
            packet = audio.recv() => {
                let Some(packet) = packet else { break };
                let closing = draining.load(Ordering::Relaxed) || audio.is_closed();
                if overflow.swap(false, Ordering::Relaxed) {
                    // Frames on either side of a dropped buffer do not form a clip.
                    for source in AudioInput::ALL {
                        queue.discard(source, &mut inputs[source.index()]);
                    }
                    inputs = Default::default();
                    while audio.try_recv().is_ok() {}
                    queue.missed = true;
                } else {
                    let source = packet.input;
                    let input = &mut inputs[source.index()];
                    if input.finish_if_idle(packet.received) {
                        queue.finish(source, input, closing).await;
                    }
                    input.last_packet = Some(packet.received);
                    let pending = &mut input.span;
                    let mut completed = Vec::new();
                    let emit_clip = |clip| completed.push(clip);
                    if mode == CaptureMode::KoreanCohere {
                        input.speech.feed_cohere(&packet.pcm, packet.received, emit_clip);
                    } else {
                        input.speech.feed(&packet.pcm, packet.received, emit_clip);
                    }
                    for clip in completed {
                        let work = queue.prepare(source, pending, clip, ClipKind::Final);
                        queue.send_final(work, closing).await;
                    }
                    // Drafts never take a slot away from a waiting final.
                    if !closing && utterances.capacity() == utterances.max_capacity() && previews.capacity() > 0 {
                        if let Some(clip) = input.speech.preview() {
                            queue.send(source, pending, clip, ClipKind::Preview);
                        } else if mode == CaptureMode::EnglishSystem && source == AudioInput::System
                            && previews.capacity() == previews.max_capacity() {
                            if let Some((clip, observed)) = input.speech.silent_end() {
                                queue.send(source, pending, clip, ClipKind::SilentEnd { observed });
                            }
                        }
                    }
                }
            }
            _ = timer.tick(), if inputs.iter().any(|input| input.last_packet.is_some()) => {
                let now = Instant::now();
                let closing = draining.load(Ordering::Relaxed) || audio.is_closed();
                for source in AudioInput::ALL {
                    let input = &mut inputs[source.index()];
                    if input.finish_if_idle(now) {
                        queue.finish(source, input, closing).await;
                    }
                }
            }
        }
        if queue.missed && !reported && !emit(SubtitleEvent::Skipped) {
            return;
        }
        reported = queue.missed || reported && utterances.capacity() == 0;
    }
    if overflow.swap(false, Ordering::Relaxed) {
        emit(SubtitleEvent::Skipped);
        for source in AudioInput::ALL {
            queue.discard(source, &mut inputs[source.index()]);
        }
        return;
    }
    for source in AudioInput::ALL {
        let input = &mut inputs[source.index()];
        queue.finish(source, input, true).await;
    }
}

impl CaptionEngines {
    async fn stop(&mut self) {
        if let Some(asr) = self.recognizer.as_mut() {
            asr.stop().await;
        }
        if let Some(translator) = self.translator.as_mut() {
            translator.stop().await;
        }
    }
}

struct CaptionEngines {
    route: Route,
    recognizer: Option<LocalRecognizer>,
    session: Option<Session>,
    translator: Option<apple::Translator>,
}

struct LocalRecognition {
    text: String,
    times: cohere::EdgeTimes,
}

// The observed prefix is append-only once Speech has locked onto a normal
// voice. A sequence belongs to one utterance. Keep only its result, not PCM.
struct EarlyResult {
    sequence: u64,
    observed: usize,
    expected: usize,
    last_voice: Instant,
    recognition: LocalRecognition,
}

impl EarlyResult {
    fn new(
        sequence: u64,
        clip: &Utterance,
        observed: usize,
        recognition: LocalRecognition,
    ) -> Self {
        Self {
            sequence,
            observed,
            expected: clip.pcm.len(),
            last_voice: clip.last_voice,
            recognition,
        }
    }

    fn matches(&self, input: AudioInput, sequence: u64, clip: &Utterance) -> bool {
        input == AudioInput::System
            && self.sequence == sequence
            && clip.from_ms == 0
            && clip.until_ms.is_none()
            && self.last_voice == clip.last_voice
            && self.expected == clip.pcm.len()
            && clip
                .pcm
                .get(self.observed..)
                .is_some_and(|tail| !tail.is_empty() && tail.iter().all(|&sample| sample == 0))
    }
}

enum LocalRecognizer {
    Whisper(Recognizer),
    Cohere(CohereRecognizer),
}

impl LocalRecognizer {
    fn capture_mode(
        &self,
        direction: LiveDirection,
        source: CaptureSource,
        uses_apple_translation: bool,
    ) -> CaptureMode {
        if self.is_korean_cohere(direction) {
            CaptureMode::KoreanCohere
        } else if uses_apple_translation
            && matches!(
                (self, direction, source),
                (
                    Self::Whisper(_),
                    LiveDirection::EnglishToKorean,
                    CaptureSource::System
                )
            )
        {
            CaptureMode::EnglishSystem
        } else {
            CaptureMode::Standard
        }
    }

    fn is_korean_cohere(&self, direction: LiveDirection) -> bool {
        matches!(direction, LiveDirection::KoreanOnly) && matches!(self, Self::Cohere(_))
    }

    async fn recognize(&mut self, clip: &Utterance) -> Result<LocalRecognition, String> {
        match self {
            Self::Whisper(worker) => worker
                .recognize(&clip.pcm, clip.from_ms, clip.until_ms)
                .await
                .map(|text| LocalRecognition {
                    text,
                    times: Default::default(),
                }),
            Self::Cohere(worker) => {
                worker
                    .recognize(&clip.pcm, clip.from_ms, clip.until_ms)
                    .await
            }
        }
    }

    async fn stop(&mut self) {
        match self {
            Self::Whisper(worker) => worker.stop().await,
            Self::Cohere(worker) => worker.stop().await,
        }
    }
}

async fn subtitles(
    recognizer: &mut LocalRecognizer,
    direction: LiveDirection,
    mut utterances: mpsc::Receiver<CapturedUtterance>,
    mut drafts: mpsc::Receiver<CapturedUtterance>,
    draining: &AtomicBool,
    mut writer: CaptionWriter<'_>,
) -> Result<(), String> {
    let emit = writer.emit;
    let mut previews = [Preview::default(), Preview::default()];
    let mut windows = [KoreanWindow::default(), KoreanWindow::default()];
    let recover_window = matches!(direction, LiveDirection::KoreanOnly)
        && matches!(recognizer, LocalRecognizer::Whisper(_));
    writer.cohere_korean = recognizer.is_korean_cohere(direction);
    let cohere_korean = writer.cohere_korean;
    let source_is_korean = direction.source_language() == "ko";
    let glossary = writer.glossary.filter(|_| source_is_korean);
    let mut boundaries = [Boundary::new(glossary), Boundary::new(glossary)];
    let mut last_final = [None, None];
    let mut early: Option<EarlyResult> = None;
    loop {
        let next = tokio::select! {
            biased;
            final_clip = utterances.recv() => final_clip,
            preview = drafts.recv() => preview,
        };
        let Some(CapturedUtterance {
            input,
            sequence,
            continued_from,
            clip,
            kind,
        }) = next
        else {
            break;
        };
        let index = input.index();
        if kind != ClipKind::Final
            && (draining.load(Ordering::Relaxed)
                || clip.last_voice.elapsed() > PREVIEW_DEADLINE
                || last_final[index].is_some_and(|last| sequence <= last))
        {
            continue;
        }
        let boundary = &mut boundaries[index];
        let continued = continued_from.is_some() && continued_from == last_final[index];
        // This draft must not be emitted, translated or saved. A real final
        // can reuse it only if the predicted silence arrived unchanged.
        if let ClipKind::SilentEnd { observed } = kind {
            let result = recognizer.recognize(&clip).await?;
            early = Some(EarlyResult::new(sequence, &clip, observed, result));
            continue;
        }
        let cached = if kind == ClipKind::Final && input == AudioInput::System {
            early.take().filter(|c| c.matches(input, sequence, &clip))
        } else {
            None
        };
        let LocalRecognition {
            text: mut raw,
            times,
        } = match cached {
            Some(value) => value.recognition,
            None => recognizer.recognize(&clip).await?,
        };
        let join = |boundary: &Boundary<'_>, line: &str| {
            if cohere_korean {
                boundary.timed_join(line, continued, &times.head)
            } else {
                (boundary.join(line, continued), false)
            }
        };
        if has_unexpected_script(&raw, source_is_korean) {
            raw.clear();
        }
        if kind == ClipKind::Preview {
            if recover_window && clip.from_ms == 0 && clip.pcm.len() >= 5 * speech::RATE {
                windows[index].observe(sequence, &raw);
            }
            let draft = if raw.trim().is_empty() {
                String::new()
            } else {
                join(boundary, &raw).0
            };
            let draft = if cohere_korean {
                cohere_korean::display(&draft, glossary)
            } else {
                draft
            };
            if let Some(text) = previews[index].advance(sequence, &draft) {
                previews[index].first_seen_samples = clip.pcm.len();
                if !emit(SubtitleEvent::Preview {
                    input,
                    sequence,
                    text,
                    translation: None,
                }) {
                    return Ok(());
                }
            }
            continue;
        }
        let mut reply_error = None;
        let mut recovered = None;
        let window = std::mem::take(&mut windows[index]);
        if recover_window
            && !draining.load(Ordering::Relaxed)
            && utterances.is_empty()
            && window.collapsed(sequence, &raw)
        {
            if let (LocalRecognizer::Whisper(worker), Some(audio)) =
                (&mut *recognizer, clip.owned_first_window())
            {
                match worker.recognize_budgeted(audio).await {
                    Ok(retry) => {
                        if let Some(prefix) = window
                            .confirmed_prefix(&retry)
                            .filter(|s| !has_unexpected_script(s, true))
                        {
                            recovered = Some(boundary.finish_recovered(prefix, &retry));
                        }
                    }
                    Err(error) => reply_error = Some(error),
                }
            }
        }
        let idle = || !draining.load(Ordering::Relaxed) && utterances.is_empty();
        if cohere_korean && idle() {
            if let (LocalRecognizer::Cohere(worker), Some(end)) = (
                &mut *recognizer,
                cohere_korean::overlap_start(&previews[index], sequence, &raw, glossary, &clip),
            ) {
                if let Some(extra) =
                    cohere_korean::recover_overlap(&clip.pcm, end, &raw, idle, worker)
                        .await
                        .filter(|extra| cohere_korean::adds_new_words(&raw, extra, glossary))
                {
                    raw.push(' ');
                    raw.push_str(&extra);
                }
            }
        }
        if source_is_korean && !cohere_korean && idle() && can_recover_short_reply(&raw) {
            // An isolated reply after a pause retains its original one-read path.
            let short = clip.short_reply_tail();
            let late = if recover_window && short.is_none() {
                previews[index]
                    .stable_sentence(sequence, &raw)
                    .and_then(|end| clip.sustained_tail(end))
            } else {
                None
            };
            if let (LocalRecognizer::Whisper(worker), Some((a, b))) = (&mut *recognizer, late) {
                // Never infer a second statement from a preview. Both bounded
                // reads must finish and agree exactly. Yield to queued finals.
                let result = async {
                    let first = worker.recognize_budgeted(a).await?;
                    if first.is_empty()
                        || draining.load(Ordering::Relaxed)
                        || !utterances.is_empty()
                    {
                        return Ok(None);
                    }
                    let second = worker.recognize_budgeted(b).await?;
                    Ok(confirmed_tail(&raw, &first, &second).map(str::to_owned))
                }
                .await;
                match result {
                    Ok(Some(extra)) => {
                        raw.push(' ');
                        raw.push_str(&extra);
                    }
                    Ok(None) => {}
                    Err(error) => reply_error = Some(error),
                }
            } else if let (LocalRecognizer::Whisper(recognizer), Some(tail)) =
                (&mut *recognizer, short)
            {
                match recognizer.recognize_budgeted(tail).await {
                    Ok(reply) => {
                        if let Some(reply) = recognized_short_reply(&reply) {
                            raw.push(' ');
                            raw.push_str(reply);
                        }
                    }
                    Err(error) => reply_error = Some(error),
                }
            }
        }
        previews[index] = Preview::default();
        last_final[index] = Some(sequence);
        writer.check_previous = None;
        let text = recovered.unwrap_or_else(|| {
            let (joined, check) = join(boundary, &raw);
            if check {
                writer.check_previous = continued_from;
            }
            let result = boundary.finish(joined, clip.until_ms.is_some());
            if cohere_korean && !raw.is_empty() {
                boundary.remember_tail(times.tail);
            }
            result
        });
        if !writer
            .write(
                Caption {
                    input,
                    sequence,
                    original: text,
                    translation: None,
                    end: clip.last_voice,
                },
                || !draining.load(Ordering::Relaxed) && utterances.is_empty(),
            )
            .await?
        {
            return Ok(());
        }
        if let Some(error) = reply_error {
            return Err(error);
        }
    }
    Ok(())
}

fn confirmed_tail<'a>(original: &str, first: &'a str, second: &str) -> Option<&'a str> {
    if first != second
        || !first.ends_with("니다.")
        || first.len() > 220
        || has_unexpected_script(first, true)
        || first.split_whitespace().count() < 2
        || first[..first.len() - 1].contains(['?', '!', '。'])
        || ["감사합니다", "시청", "구독", "좋아요", "자막 제공"]
            .iter()
            .any(|v| first.contains(v))
    {
        return None;
    }
    let previous = continuity::comparison_key(original);
    let candidate = continuity::comparison_key(first);
    if previous.contains(&candidate) || candidate.contains(&previous) {
        return None;
    }
    // A tail starting mid-sentence can repeat the final words of the
    // original. Require one sentence, allowing dotted version numbers.
    for (i, _) in first[..first.len() - 1].match_indices('.') {
        if !first[..i].ends_with(|ch: char| ch.is_ascii_digit())
            || !first[i + 1..].starts_with(|ch: char| ch.is_ascii_digit())
        {
            return None;
        }
    }
    if original
        .split_whitespace()
        .rev()
        .take(2)
        .eq(first.split_whitespace().rev().take(2))
    {
        return None;
    }
    Some(first)
}

fn can_recover_short_reply(text: &str) -> bool {
    let ending = text.trim_end_matches(|ch: char| !ch.is_alphanumeric());
    let last_word = ending
        .rsplit(|ch: char| !ch.is_alphanumeric())
        .next()
        .unwrap_or_default();
    let last_sentence = ending
        .rsplit(sentence_end)
        .find(|part| part.chars().any(char::is_alphanumeric))
        .unwrap_or_default();
    last_sentence.split_whitespace().nth(1).is_some() && !KOREAN_SHORT_REPLIES.contains(&last_word)
}

fn recognized_short_reply(text: &str) -> Option<&str> {
    let word = text.trim_end_matches(sentence_end);
    KOREAN_SHORT_REPLIES.contains(&word).then_some(text)
}

fn sentence_end(ch: char) -> bool {
    matches!(ch, '.' | '!' | '?' | '。' | '！' | '？' | '…')
}

async fn realtime_subtitles(
    connections: Connections,
    audio: &mut mpsc::Receiver<AudioPacket>,
    overflow: &AtomicBool,
    draining: &AtomicBool,
    next_sequence: &AtomicU64,
    mut writer: CaptionWriter<'_>,
) -> Result<(), String> {
    let (finals, mut captions) = mpsc::channel(8);
    let emit = writer.emit;
    let input = connections.run(audio, overflow, next_sequence, finals, emit);
    let publish = async {
        while let Some(caption) = captions.recv().await {
            if !writer
                .write(caption, || {
                    !draining.load(Ordering::Relaxed) && captions.is_empty()
                })
                .await?
            {
                break;
            }
        }
        Ok(())
    };
    tokio::pin!(input, publish);
    tokio::select! {
        result = &mut publish => result,
        result = &mut input => {
            let remaining = publish.await;
            result.and(remaining)
        }
    }
}

struct CaptionWriter<'a> {
    cohere_korean: bool,
    check_previous: Option<u64>,
    core: &'a AppCore,
    direction: LiveDirection,
    text_session: Option<&'a Session>,
    apple_translation: Option<&'a mut apple::Translator>,
    glossary: Option<&'a LiveGlossary>,
    control: Option<watch::Receiver<SessionControl>>,
    recording: Option<&'a Recording>,
    emit: &'a SendEvent,
    context: [Vec<(String, String)>; 2],
}

impl<'a> CaptionWriter<'a> {
    fn new(
        core: &'a AppCore,
        direction: LiveDirection,
        text_session: Option<&'a Session>,
        recording: Option<&'a Recording>,
        emit: &'a SendEvent,
    ) -> Self {
        Self {
            core,
            direction,
            text_session,
            apple_translation: None,
            cohere_korean: false,
            check_previous: None,
            glossary: None,
            control: None,
            recording,
            emit,
            context: Default::default(),
        }
    }

    async fn write(
        &mut self,
        caption: Caption,
        may_revise: impl FnOnce() -> bool,
    ) -> Result<bool, String> {
        let Caption {
            input,
            sequence,
            original,
            translation,
            end,
        } = caption;
        let original = original.trim();
        let translation = translation.map(|text| text.trim().to_owned());
        let source_is_korean = self.direction.source_language() == "ko";
        if has_unexpected_script(&original, source_is_korean) {
            return Ok((self.emit)(SubtitleEvent::Discarded { input, sequence }));
        }
        let translation_has_wrong_script = translation
            .as_ref()
            .is_some_and(|text| has_unexpected_script(text, !source_is_korean));
        if !original.chars().any(char::is_alphanumeric)
            && !translation.as_ref().is_some_and(|text| {
                !translation_has_wrong_script && text.chars().any(char::is_alphanumeric)
            })
        {
            return Ok((self.emit)(SubtitleEvent::Discarded { input, sequence }));
        }
        let (original, matched_terms, recognized) = if self.cohere_korean {
            let display = cohere_korean::display(original, self.glossary);
            let recognized = (display != original).then(|| original.to_owned());
            (display, Vec::new(), recognized)
        } else if let Some(glossary) = self.glossary {
            let (display, terms) = glossary.apply(original, self.direction.source_language(), None);
            (display, terms, None)
        } else {
            (original.to_owned(), Vec::new(), None)
        };
        let event = SubtitleEvent::Original {
            input,
            sequence,
            text: original.clone(),
            end_ms: self.recording.map_or(0, |recording| recording.end_ms(end)),
            after_speech_ms: end.elapsed().as_millis() as u64,
        };
        if let Some(recording) = self.recording.filter(|_| self.cohere_korean) {
            let changed = recording
                .caption_with_review(event, recognized, self.check_previous.take())
                .await?;
            return Ok(changed.is_none_or(|event| (self.emit)(event)));
        }
        if !publish_caption(self.recording, event, self.emit).await? {
            return Ok(false);
        }
        let Some(direction) = self.direction.translation() else {
            return Ok(true);
        };
        let event = match translation {
            Some(_) if translation_has_wrong_script => SubtitleEvent::TranslationUnavailable {
                sequence,
                message: "선택한 번역 언어와 맞지 않아 원문만 표시합니다.".into(),
            },
            Some(text) if text.is_empty() => SubtitleEvent::TranslationUnavailable {
                sequence,
                message: "OpenAI에서 이 구간의 번역문을 받지 못했습니다.".into(),
            },
            Some(text) => checked_translation(&original, text, self.direction, sequence, end),
            None => {
                return self
                    .translate(
                        input,
                        sequence,
                        original,
                        end,
                        direction,
                        &matched_terms,
                        may_revise,
                    )
                    .await;
            }
        };
        publish_caption(self.recording, event, self.emit).await
    }

    async fn translate(
        &mut self,
        input: AudioInput,
        sequence: u64,
        original: String,
        end: Instant,
        direction: Direction,
        matched_terms: &[&glossary::Term],
        may_revise: impl FnOnce() -> bool,
    ) -> Result<bool, String> {
        let source_language = self.direction.source_language();
        let target_language = self.direction.target_language().unwrap_or(source_language);
        let target_is_korean = target_language == "ko";
        let unavailable = |message: &str| SubtitleEvent::TranslationUnavailable {
            sequence,
            message: message.into(),
        };
        let wrong_language = "선택한 번역 언어와 맞지 않아 원문만 표시합니다.";
        let glossary = self.glossary;
        let normal_form = |text: String| match glossary {
            Some(glossary) if !matched_terms.is_empty() => {
                glossary
                    .apply(&text, target_language, Some(matched_terms))
                    .0
            }
            _ => text,
        };
        if let Some(translator) = &mut self.apple_translation {
            let event = match translator.translate(&original).await.map(normal_form) {
                Ok(text) if !has_unexpected_script(&text, target_is_korean) => {
                    let text = if matches!(self.direction, LiveDirection::EnglishToKorean)
                        && matched_terms.is_empty()
                    {
                        en_ko::refine(&original, text)
                    } else {
                        text
                    };
                    checked_translation(&original, text, self.direction, sequence, end)
                }
                Ok(_) => unavailable(wrong_language),
                Err(message) => unavailable(message),
            };
            return publish_caption(self.recording, event, self.emit).await;
        }

        let recent = &mut self.context[input.index()];
        let glossary_pairs: Vec<_> = matched_terms
            .iter()
            .map(|term| (term.form(source_language), term.form(target_language)))
            .collect();
        let context = LiveContext {
            previous: recent,
            glossary: &glossary_pairs,
            repair: None,
        };
        let request = self.core.translate_live(
            TranslationRequest {
                text: original.clone(),
                direction,
            },
            context,
            self.text_session,
        );
        let mut cloud_control = self.control.clone().filter(|_| self.text_session.is_some());
        let stopped = "오디오 입력을 닫아 이 구간은 원문만 저장했습니다.";
        let result = if let Some(control) = cloud_control.as_mut() {
            if *control.borrow() != SessionControl::Running {
                return publish_caption(self.recording, unavailable(stopped), self.emit).await;
            }
            let deadline = tokio::time::timeout(Duration::from_secs(15), request);
            tokio::pin!(deadline);
            let result = tokio::select! {
                result = &mut deadline => result,
                () = async { drop(control.wait_for(|value| *value != SessionControl::Running).await); } => {
                    match tokio::time::timeout(Duration::from_secs(3), &mut deadline).await {
                        Ok(result) => result,
                        Err(_) => return publish_caption(self.recording, unavailable(stopped), self.emit).await,
                    }
                }
            };
            match result {
                Ok(result) => result,
                Err(_) => {
                    return publish_caption(
                        self.recording,
                        unavailable("OpenAI 번역 응답 시간이 초과되어 원문만 저장했습니다."),
                        self.emit,
                    )
                    .await
                }
            }
        } else {
            request.await
        };
        let mut text = match result {
            Ok(translated) if !has_unexpected_script(&translated.translation, target_is_korean) => {
                normal_form(translated.translation)
            }
            Ok(_) => {
                return publish_caption(self.recording, unavailable(wrong_language), self.emit)
                    .await
            }
            Err(error) => {
                return publish_caption(self.recording, unavailable(error.message()), self.emit)
                    .await
            }
        };
        let check = Verification::for_route(
            &original,
            source_language,
            target_language,
            glossary,
            matched_terms,
            self.text_session.is_none(),
        );
        let review = check.review(&text);
        let repair_meaning = self
            .text_session
            .is_none()
            .then(|| check.meaning_repair(&review))
            .flatten();
        let mut usable_translation = repair_meaning.is_none();
        if usable_translation {
            let event = checked_translation(&original, text.clone(), self.direction, sequence, end);
            if matches!(event, SubtitleEvent::TranslationUnavailable { .. }) {
                return publish_caption(self.recording, event, self.emit).await;
            }
            if !publish_caption(self.recording, event, self.emit).await? {
                return Ok(false);
            }
        }
        if end.elapsed() < Duration::from_secs(3)
            && (repair_meaning.is_some() || check.needs_revision(&review))
            && may_revise()
        {
            let quantities = check.required_quantities(&review);
            let retry = self.core.translate_live(
                TranslationRequest {
                    text: original.clone(),
                    direction,
                },
                LiveContext {
                    previous: if repair_meaning.is_some() {
                        &[]
                    } else {
                        context.previous
                    },
                    repair: Some(LiveRepair {
                        draft: &text,
                        quantities: &quantities,
                        meaning: repair_meaning,
                    }),
                    ..context
                },
                self.text_session,
            );
            let bounded = tokio::time::timeout(Duration::from_secs(2), retry);
            let revised = if let Some(control) = self.control.as_mut() {
                tokio::select! {
                    biased;
                    _ = control.wait_for(|value| *value != SessionControl::Running) => None,
                    candidate = bounded => candidate.ok().and_then(Result::ok),
                }
            } else {
                bounded.await.ok().and_then(Result::ok)
            };
            if let Some(revised) = revised {
                let revised = normal_form(revised.translation);
                let accepted = if repair_meaning.is_some() {
                    check.accepts_meaning(&review, &check.review(&revised))
                } else {
                    check.accepts(&review, &check.review(&revised))
                };
                let event =
                    checked_translation(&original, revised.clone(), self.direction, sequence, end);
                if !revised.trim().is_empty()
                    && !has_unexpected_script(&revised, target_is_korean)
                    && accepted
                    && matches!(event, SubtitleEvent::Translation { .. })
                {
                    match publish_caption(self.recording, event, self.emit).await {
                        Ok(true) => {
                            text = revised;
                            usable_translation = true;
                        }
                        Ok(false) => return Ok(false),
                        Err(error) if !usable_translation => return Err(error),
                        Err(_) => {}
                    }
                }
            }
        }
        if !usable_translation {
            return publish_caption(
                self.recording,
                unavailable("번역에서 원문의 의미를 확인하지 못했습니다."),
                self.emit,
            )
            .await;
        }
        recent.push((original, text));
        if recent.len() > 2 {
            recent.remove(0);
        }
        Ok(true)
    }
}

fn checked_translation(
    original: &str,
    text: String,
    direction: LiveDirection,
    sequence: u64,
    end: Instant,
) -> SubtitleEvent {
    if let Some(reason) = polarity::conflict(original, &text, direction.source_language()) {
        return SubtitleEvent::TranslationUnavailable {
            sequence,
            message: format!(
                "{reason}가 원문과 달라 번역을 보류했습니다. 종료 후 자막 점검에서 재번역하세요."
            ),
        };
    }
    SubtitleEvent::Translation {
        sequence,
        text,
        after_speech_ms: end.elapsed().as_millis() as u64,
    }
}

async fn publish_caption(
    recording: Option<&Recording>,
    event: SubtitleEvent,
    emit: &SendEvent,
) -> Result<bool, String> {
    if let Some(recording) = recording {
        return Ok(recording
            .caption(event)
            .await?
            .is_none_or(|changed| emit(changed)));
    }
    Ok(emit(event))
}

#[cfg(test)]
mod tests;
