use reqwest::{multipart, redirect::Policy, Client};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

pub const FILE_MODEL: &str = "gpt-transcribe";
pub const RESPONSES_RUNTIME: &str = "OpenAI Responses API";
const API_ROOT: &str = "https://api.openai.com/v1";
const ACCOUNT: &str = "openai-api-key";

#[derive(Clone, Copy)]
pub enum Feature {
    TextTranslation,
    SelectionTranslation,
    RestTranslation,
    FileTranscription,
    LiveTranscription,
    LiveTranslation,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub text_translation: bool,
    pub selection_translation: bool,
    pub rest_translation: bool,
    pub file_transcription: bool,
    pub live_transcription: bool,
    pub live_translation: bool,
    pub text_model: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            text_translation: false,
            selection_translation: false,
            rest_translation: false,
            file_transcription: false,
            live_transcription: false,
            live_translation: false,
            text_model: "gpt-6-luna".into(),
        }
    }
}

impl Settings {
    pub(crate) fn enabled(&self, feature: Feature) -> bool {
        match feature {
            Feature::TextTranslation => self.text_translation,
            Feature::SelectionTranslation => self.selection_translation,
            Feature::RestTranslation => self.rest_translation,
            Feature::FileTranscription => self.file_transcription,
            Feature::LiveTranscription => self.live_transcription,
            Feature::LiveTranslation => self.live_translation,
        }
    }
}

#[derive(Serialize)]
pub struct Status {
    pub settings: Settings,
    pub key_saved: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Error {
    Key,
    RateLimited,
    Unavailable,
    Incomplete,
    Rejected,
}

impl Error {
    pub fn message(self) -> &'static str {
        match self {
            Self::Key => "OpenAI API 키를 확인해 주세요.",
            Self::RateLimited => "OpenAI API 사용 한도 또는 결제 설정을 확인해 주세요.",
            Self::Unavailable => "OpenAI 연결에 실패했습니다. 네트워크를 확인해 주세요.",
            Self::Incomplete => "OpenAI에서 처리 결과를 끝까지 받지 못했습니다.",
            Self::Rejected => "OpenAI가 요청을 처리하지 못했습니다. 모델과 입력을 확인해 주세요.",
        }
    }
}

#[derive(Clone)]
pub struct OpenAi(Arc<Inner>);

struct Inner {
    settings: Mutex<Settings>,
    path: Option<PathBuf>,
    keychain: Option<String>,
    client: Client,
    root: String,
    #[cfg(test)]
    test_key: Option<String>,
}

impl Default for OpenAi {
    fn default() -> Self {
        Self::new(None, None)
    }
}

impl OpenAi {
    pub fn for_desktop(path: PathBuf, identifier: String) -> Self {
        Self::new(Some(path), Some(format!("{identifier}.openai")))
    }

    fn new(path: Option<PathBuf>, keychain: Option<String>) -> Self {
        let settings = path
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        let client = Client::builder()
            .redirect(Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(12))
            .timeout(Duration::from_secs(90))
            .build()
            .expect("OpenAI HTTP client configuration");
        Self(Arc::new(Inner {
            settings: Mutex::new(settings),
            path,
            keychain,
            client,
            root: API_ROOT.into(),
            #[cfg(test)]
            test_key: None,
        }))
    }

    pub fn settings(&self) -> Settings {
        self.0.settings.lock().unwrap().clone()
    }

    pub fn status(&self) -> Result<Status, String> {
        Ok(Status {
            settings: self.settings(),
            key_saved: self.key()?.is_some(),
        })
    }

    pub fn save_settings(&self, mut settings: Settings) -> Result<Status, String> {
        settings.text_model = settings.text_model.trim().to_owned();
        let name = &settings.text_model;
        if name.is_empty()
            || name.len() > 128
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._:".contains(&b))
        {
            return Err("OpenAI 모델 ID를 확인해 주세요.".into());
        }
        let mut current = self.0.settings.lock().unwrap();
        let key_saved = self.key()?.is_some();
        if !key_saved
            && [
                Feature::TextTranslation,
                Feature::SelectionTranslation,
                Feature::RestTranslation,
                Feature::FileTranscription,
                Feature::LiveTranscription,
                Feature::LiveTranslation,
            ]
            .into_iter()
            .any(|feature| settings.enabled(feature))
        {
            return Err("OpenAI 기능을 켜기 전에 API 키를 등록해 주세요.".into());
        }
        if let Some(path) = &self.0.path {
            write_settings(path, &settings).map_err(|_| "OpenAI 설정을 저장하지 못했습니다.")?;
        }
        *current = settings.clone();
        Ok(Status {
            settings,
            key_saved,
        })
    }

    pub fn save_key(&self, key: Option<String>) -> Result<Status, String> {
        let service = self
            .0
            .keychain
            .as_deref()
            .ok_or("키체인을 사용할 수 없습니다.")?;
        let mut settings = self.0.settings.lock().unwrap();
        let key_saved = key.is_some();
        if let Some(key) = key {
            let key = key.trim();
            if key.is_empty() || key.len() > 512 || !key.bytes().all(|c| c.is_ascii_graphic()) {
                return Err("OpenAI API 키 형식을 확인해 주세요.".into());
            }
            set_key(service, Some(key))?;
        } else {
            let local = Settings {
                text_model: settings.text_model.clone(),
                ..Settings::default()
            };
            if let Some(path) = &self.0.path {
                write_settings(path, &local).map_err(|_| "OpenAI 설정을 저장하지 못했습니다.")?;
            }
            *settings = local;
            set_key(service, None).map_err(|_| {
                "로컬 처리로 전환했습니다. 키체인에서 API 키를 삭제하지 못했습니다."
            })?;
        }
        Ok(Status {
            settings: settings.clone(),
            key_saved,
        })
    }

    fn key(&self) -> Result<Option<String>, String> {
        #[cfg(test)]
        if let Some(key) = &self.0.test_key {
            return Ok(Some(key.clone()));
        }
        self.0
            .keychain
            .as_deref()
            .map(read_key)
            .transpose()
            .map(Option::flatten)
    }

    pub(crate) async fn session_for(
        &self,
        settings: &Settings,
        features: &[Feature],
    ) -> Result<Option<Session>, Error> {
        if !features
            .iter()
            .copied()
            .any(|feature| settings.enabled(feature))
        {
            return Ok(None);
        }
        let owner = self.clone();
        let key = tokio::task::spawn_blocking(move || owner.key())
            .await
            .map_err(|_| Error::Key)?
            .map_err(|_| Error::Key)?
            .ok_or(Error::Key)?;
        Ok(Some(Session {
            key: Arc::from(key),
            text_model: settings.text_model.clone(),
            client: self.0.client.clone(),
            root: self.0.root.clone(),
        }))
    }

    #[cfg(test)]
    pub(crate) fn test_server(root: String, settings: Settings) -> Self {
        let mut server = Self::default();
        let state = Arc::get_mut(&mut server.0).unwrap();
        state.settings = Mutex::new(settings);
        state.root = root;
        state.test_key = Some("mock-key".into());
        server
    }
}

fn write_settings(path: &Path, settings: &Settings) -> Result<(), Box<dyn std::error::Error>> {
    let folder = path.parent().ok_or("invalid path")?;
    std::fs::create_dir_all(folder)?;
    let mut temporary = tempfile::NamedTempFile::new_in(folder)?;
    serde_json::to_writer(&mut temporary, settings)?;
    temporary.flush()?;
    temporary.persist(path)?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn read_key(service: &str) -> Result<Option<String>, String> {
    match security_framework::passwords::get_generic_password(service, ACCOUNT) {
        Ok(key) => String::from_utf8(key)
            .map(Some)
            .map_err(|_| "키체인에서 API 키를 읽지 못했습니다.".into()),
        Err(error) if error.code() == -25300 => Ok(None),
        Err(_) => Err("키체인에서 API 키를 읽지 못했습니다.".into()),
    }
}

#[cfg(target_os = "macos")]
fn set_key(service: &str, key: Option<&str>) -> Result<(), String> {
    use security_framework::passwords::{delete_generic_password, set_generic_password};
    match key {
        Some(key) => set_generic_password(service, ACCOUNT, key.as_bytes()),
        None => delete_generic_password(service, ACCOUNT).or_else(|error| {
            if error.code() == -25300 {
                Ok(())
            } else {
                Err(error)
            }
        }),
    }
    .map_err(|_| "macOS 키체인에 API 키 변경사항을 저장하지 못했습니다.".into())
}

#[cfg(not(target_os = "macos"))]
fn read_key(_: &str) -> Result<Option<String>, String> {
    Ok(None)
}
#[cfg(not(target_os = "macos"))]
fn set_key(_: &str, _: Option<&str>) -> Result<(), String> {
    Err("OpenAI 키 등록은 현재 macOS에서 지원합니다.".into())
}

#[derive(Clone)]
pub(crate) struct Session {
    key: Arc<str>,
    pub(crate) text_model: String,
    client: Client,
    root: String,
}

pub(crate) struct TextResult {
    pub(crate) text: String,
    pub(crate) model: String,
}

impl Session {
    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    pub(crate) async fn response(
        &self,
        model: &str,
        input: &Value,
        max_output: u64,
    ) -> Result<TextResult, Error> {
        let request = json!({"model": model, "input": input, "max_output_tokens": max_output, "store": false});
        let response = self
            .client
            .post(format!("{}/responses", self.root))
            .bearer_auth(self.key())
            .json(&request)
            .send()
            .await
            .map_err(|_| Error::Unavailable)?;
        let output: Value = accepted(response).await?;
        if output["status"] != "completed" {
            return Err(Error::Incomplete);
        }
        let text = output["output"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item.get("content")?.as_array())
            .flatten()
            .filter(|part| part["type"] == "output_text")
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if text.trim().is_empty() {
            return Err(Error::Incomplete);
        }
        Ok(TextResult {
            text: text.trim().to_owned(),
            model: output["model"].as_str().unwrap_or(model).to_owned(),
        })
    }

    pub(crate) async fn transcribe(
        &self,
        wav: Vec<u8>,
        language: Option<&str>,
    ) -> Result<(String, Option<String>), Error> {
        let part = multipart::Part::bytes(wav)
            .file_name("audio.wav")
            .mime_str("audio/wav")
            .map_err(|_| Error::Rejected)?;
        let mut body = multipart::Form::new()
            .text("model", FILE_MODEL)
            .part("file", part);
        if let Some(language) = language {
            body = body.text("languages[]", language.to_owned());
        }
        let response = self
            .client
            .post(format!("{}/audio/transcriptions", self.root))
            .bearer_auth(self.key())
            .multipart(body)
            .send()
            .await
            .map_err(|_| Error::Unavailable)?;
        let output: Value = accepted(response).await?;
        let text = output["text"]
            .as_str()
            .ok_or(Error::Incomplete)?
            .trim()
            .to_owned();
        let language = output["languages"]
            .as_array()
            .filter(|langs| langs.len() == 1)
            .and_then(|languages| languages[0]["code"].as_str())
            .map(str::to_owned);
        Ok((text, language))
    }
}

async fn accepted(response: reqwest::Response) -> Result<Value, Error> {
    match response.status().as_u16() {
        200..=299 => response.json().await.map_err(|_| Error::Incomplete),
        401 | 403 => Err(Error::Key),
        429 => Err(Error::RateLimited),
        400 | 404 | 413 | 422 => Err(Error::Rejected),
        _ => Err(Error::Unavailable),
    }
}

#[test]
fn old_settings_keep_translation_without_reactivating_minutes() {
    let old = json!({"text_translation":true,"text_model":"test-model",
        "minutes":true,"minutes_model":"old-model"});
    let settings: Settings = serde_json::from_value(old).unwrap();
    let saved = serde_json::to_value(settings).unwrap();
    assert_eq!(saved["text_translation"], true);
    assert_eq!(saved["text_model"], "test-model");
    assert!(saved.get("minutes").is_none());
    assert!(saved.get("minutes_model").is_none());
}
