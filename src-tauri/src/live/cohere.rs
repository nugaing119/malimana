use super::continuity::{WordTime, EDGE_WORDS, TIME_TOLERANCE_MS};
use super::speech::{RATE, SHARED_END_MS};

#[derive(Default)]
pub(super) struct EdgeTimes {
    pub(super) head: Vec<WordTime>,
    pub(super) tail: Vec<WordTime>,
}
use super::worker::VAD_MODEL;
use crate::transcription::cohere::WORKER_FILES;
use reqwest::{multipart, Client, StatusCode};
use serde::Deserialize;
use std::{io::Cursor, net::TcpListener, path::Path, process::Stdio, time::Duration};
use tokio::process::{Child, Command};

pub(super) struct CohereRecognizer {
    child: Child,
    _scratch: tempfile::TempDir,
    client: Client,
    url: String,
    key: String,
}

#[derive(Deserialize)]
struct Transcript {
    text: String,
    #[serde(default)]
    segments: Vec<Segment>,
}

#[derive(Deserialize)]
struct Segment {
    #[serde(default)]
    words: Vec<Word>,
}

#[derive(Deserialize)]
struct Word {
    word: String,
    start: f64,
    end: f64,
}

impl CohereRecognizer {
    pub(super) fn runtime_available(engine_dir: &Path) -> bool {
        engine_dir.with_file_name(VAD_MODEL).is_file()
            && WORKER_FILES
                .iter()
                .all(|file| engine_dir.join(file).is_file())
    }

    pub(super) async fn start(
        engine_dir: &Path,
        weights: &Path,
        language: &str,
    ) -> Result<Self, String> {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| "Cohere 자막 연결을 초기화하지 못했습니다.")?;
        let key = uuid::Uuid::new_v4().to_string();
        // CrispASR decodes HTTP inputs through temporary files, removed after reading.
        let scratch = tempfile::Builder::new()
            .prefix("malimana-cohere-")
            .tempdir()
            .map_err(|_| "Cohere 자막의 임시 폴더를 만들지 못했습니다.")?;
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .map_err(|_| "Cohere 자막의 로컬 포트를 열지 못했습니다.")?;
        let address = listener
            .local_addr()
            .map_err(|_| "Cohere 자막의 로컬 포트를 읽지 못했습니다.")?;
        let mut command = Command::new(engine_dir.join("crispasr"));
        command
            .env_clear()
            .env("CRISPASR_API_KEYS", &key)
            .env("CRISPASR_SCRATCH_DIR", scratch.path())
            .args(["--server", "--host", "127.0.0.1", "--port"])
            .arg(address.port().to_string())
            .args([
                "--server-workers",
                "1",
                "--backend",
                "cohere_v2",
                "--lid-backend",
                "off",
            ])
            .args([
                "--transcript-mode",
                "verbatim",
                "-l",
                language,
                "-t",
                "4",
                "-m",
            ])
            .arg(weights)
            .args(["--vad", "--vad-model"])
            .arg(engine_dir.with_file_name(VAD_MODEL))
            .args(["--vad-min-speech-duration-ms", "128", "--strict-pipeline"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        drop(listener);
        let child = command
            .spawn()
            .map_err(|_| "Cohere 자막 실행기를 열지 못했습니다.")?;
        let mut worker = Self {
            child,
            _scratch: scratch,
            client,
            url: format!("http://{address}"),
            key,
        };
        tokio::time::timeout(Duration::from_secs(25), worker.wait_until_ready())
            .await
            .map_err(|_| "Cohere 자막 모델 준비 시간이 초과됐습니다.")??;
        Ok(worker)
    }

    async fn wait_until_ready(&mut self) -> Result<(), String> {
        let models = format!("{}/v1/models", self.url);
        loop {
            // Confirm the worker's private key before sending it any audio.
            if self
                .child
                .try_wait()
                .map_err(|_| "Cohere 실행 상태를 확인하지 못했습니다.")?
                .is_some()
            {
                return Err("Cohere 자막 실행기와 모델 설치 상태를 확인해 주세요.".into());
            }
            let unauthenticated = self.client.get(&models).send().await;
            if unauthenticated.is_ok_and(|response| response.status() == StatusCode::UNAUTHORIZED)
                && self
                    .client
                    .get(&models)
                    .bearer_auth(&self.key)
                    .send()
                    .await
                    .is_ok_and(|response| response.status() == StatusCode::OK)
            {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub(super) async fn recognize(
        &mut self,
        pcm: &[i16],
        from_ms: u32,
        until_ms: Option<u32>,
    ) -> Result<super::LocalRecognition, String> {
        if self
            .child
            .try_wait()
            .map_err(|_| "Cohere 실행 상태를 확인하지 못했습니다.")?
            .is_some()
        {
            return Err("Cohere 자막 실행기가 종료됐습니다.".into());
        }
        let has_context = from_ms != 0 || until_ms.is_some();
        let audio = multipart::Part::bytes(pcm_wave(pcm)?)
            .file_name("clip.wav")
            .mime_str("audio/wav")
            .map_err(|_| "Cohere 자막 오디오 형식을 설정하지 못했습니다.")?;
        let form = multipart::Form::new().part("file", audio);
        let form = if has_context {
            form.text("response_format", "verbose_json")
                .text("timestamp_granularities[]", "word")
        } else {
            form.text("response_format", "json")
        };
        let response = self
            .client
            .post(format!("{}/v1/audio/transcriptions", self.url))
            .bearer_auth(&self.key)
            .multipart(form)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| "Cohere 자막 응답을 받지 못했습니다.")?;
        let transcript: Transcript = response
            .json()
            .await
            .map_err(|_| "Cohere 자막 응답을 읽지 못했습니다.")?;
        if !has_context {
            return Ok(super::LocalRecognition {
                text: transcript.text.trim().to_owned(),
                times: Default::default(),
            });
        }
        Ok(timed_caption(transcript, from_ms, until_ms))
    }

    pub(super) async fn stop(&mut self) {
        let _ = self.child.kill().await;
    }
}

fn timed_caption(
    transcript: Transcript,
    from_ms: u32,
    until_ms: Option<u32>,
) -> super::LocalRecognition {
    let mut text = String::new();
    let mut times = EdgeTimes::default();
    let shift = until_ms.and_then(|end| end.checked_sub(SHARED_END_MS));
    let mut in_head = from_ms > 0;
    for word in transcript.segments.into_iter().flat_map(|s| s.words) {
        let midpoint_ms = (word.start + word.end) * 500.0;
        if midpoint_ms < f64::from(from_ms)
            || until_ms.is_some_and(|end| midpoint_ms >= f64::from(end))
        {
            continue;
        }
        in_head &= midpoint_ms < f64::from(SHARED_END_MS + TIME_TOLERANCE_MS);
        let part = word.word.trim();
        if part.is_empty() {
            continue;
        }
        // Do not invent sub-word timestamps when the decoder groups words.
        let start = (word.start * 1000.).round() as u32;
        let end = (word.end * 1000.).round() as u32;
        for _ in part.split_whitespace() {
            if in_head && times.head.len() < EDGE_WORDS {
                times.head.push((start, end));
            }
            if let Some(offset) = shift {
                if end > offset {
                    if times.tail.len() == EDGE_WORDS {
                        times.tail.remove(0);
                    }
                    times
                        .tail
                        .push((start.saturating_sub(offset), end - offset));
                }
            }
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(part);
    }
    super::LocalRecognition { text, times }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cohere_korean_bounds_the_shared_prefix_by_word_time() {
        let response = serde_json::json!({"text":"", "segments":[{"words":[
            {"word":"이전", "start":0.1, "end":0.2},
            {"word":"오고", "start":0.4, "end":0.6},
            {"word":" 이 코드를", "start":1.0, "end":1.5},
            {"word":"검증하고", "start":1.9, "end":2.1},
            {"word":"확정합니다.", "start":2.1, "end":2.5},
            {"word":"다음", "start":7.6, "end":7.9}
        ]}]});
        let result = timed_caption(serde_json::from_value(response).unwrap(), 400, Some(7500));
        assert_eq!(result.times.head.len(), 4);
        assert_eq!(result.text, "오고 이 코드를 검증하고 확정합니다.");
        let mut boundary = crate::live::continuity::Boundary::default();
        boundary.finish("먼저 코드를 가져오고 이 코드를".to_owned(), true);
        boundary.remember_tail(vec![(250, 600), (1000, 1500), (1000, 1500)]);
        assert_eq!(
            boundary
                .timed_join(&result.text, true, &result.times.head)
                .0,
            "검증하고 확정합니다."
        );
    }
}

fn pcm_wave(pcm: &[i16]) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(44 + pcm.len() * 2);
    let format = hound::WavSpec {
        channels: 1,
        sample_rate: RATE as u32,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut encode = || -> hound::Result<()> {
        let mut wave = hound::WavWriter::new(Cursor::new(&mut bytes), format)?;
        for &sample in pcm {
            wave.write_sample(sample)?;
        }
        wave.finalize()
    };
    encode().map_err(|_| "Cohere 자막 오디오를 인코딩하지 못했습니다.")?;
    Ok(bytes)
}
