use super::{realtime::Output, speech::RATE, AudioPacket};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{mpsc, watch},
    time::{interval, timeout, MissedTickBehavior},
};

const START_TIMEOUT: Duration = Duration::from_secs(15);
const FINISH_TIMEOUT: Duration = Duration::from_secs(8);
const SILENCE_CHUNK: usize = RATE / 10;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AppleSpeechStatus {
    Ready,
    EngineMissing,
    EngineOutdated,
    UnsupportedOs,
    ModelMissing,
    TranslationMissing,
    TranslationUnavailable,
    Unavailable,
}

impl AppleSpeechStatus {
    fn message(self) -> &'static str {
        match self {
            Self::UnsupportedOs => {
                "Apple SpeechTranscriber는 macOS 26 이상에서 사용할 수 있습니다."
            }
            Self::ModelMissing => {
                "선택한 입력 언어의 Apple 음성 인식 모델이 이 Mac에 설치되어 있지 않습니다."
            }
            Self::TranslationMissing => {
                "시스템 설정의 언어 및 지역에서 한국어와 영어 번역 팩을 다운로드해 주세요."
            }
            Self::TranslationUnavailable => "이 Mac에서 Apple 한영 번역을 준비하지 못했습니다.",
            Self::EngineMissing => {
                "이 빌드에 Apple SpeechTranscriber 실행기가 포함되어 있지 않습니다."
            }
            Self::EngineOutdated => {
                "이 언어를 사용하려면 Apple SpeechTranscriber 실행기를 업데이트해 주세요."
            }
            _ => "Apple SpeechTranscriber를 준비하지 못했습니다.",
        }
    }
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
enum Message {
    Ready {
        language: Option<String>,
        target: Option<String>,
    },
    UnsupportedOs,
    ModelMissing {
        language: Option<String>,
    },
    TranslationMissing,
    TranslationUnavailable,
    Unavailable,
    Preview {
        text: String,
        end_ms: u64,
    },
    Final {
        text: String,
        end_ms: u64,
    },
    Finished,
    Translated {
        text: String,
    },
    TranslationFailed,
    Failed,
}

fn read_status(line: &str, expected: &str, expected_target: Option<&str>) -> AppleSpeechStatus {
    match serde_json::from_str(line) {
        // Earlier helpers supported Korean exclusively and didn't identify their language.
        Ok(Message::Ready { language, target })
            if language.as_deref().unwrap_or("ko") == expected
                && target.as_deref() == expected_target =>
        {
            AppleSpeechStatus::Ready
        }
        Ok(Message::Ready { .. }) => AppleSpeechStatus::EngineOutdated,
        Ok(Message::UnsupportedOs) => AppleSpeechStatus::UnsupportedOs,
        Ok(Message::ModelMissing { language })
            if language.as_deref().unwrap_or("ko") == expected =>
        {
            AppleSpeechStatus::ModelMissing
        }
        Ok(Message::ModelMissing { .. }) => AppleSpeechStatus::EngineOutdated,
        Ok(Message::TranslationMissing) => AppleSpeechStatus::TranslationMissing,
        Ok(Message::TranslationUnavailable) => AppleSpeechStatus::TranslationUnavailable,
        _ => AppleSpeechStatus::Unavailable,
    }
}

pub(super) async fn status(path: &Path, language: &str, target: Option<&str>) -> AppleSpeechStatus {
    probe(path, "--status", language, target).await
}

pub(super) async fn probe(
    path: &Path,
    mode: &str,
    language: &str,
    target: Option<&str>,
) -> AppleSpeechStatus {
    if !path.is_file() {
        return AppleSpeechStatus::EngineMissing;
    }
    let mut command = Command::new(path);
    command
        .args([mode, language])
        .args(target)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    match timeout(START_TIMEOUT, command.output()).await {
        Ok(Ok(result)) if result.status.success() => read_status(
            String::from_utf8_lossy(&result.stdout).trim(),
            language,
            target,
        ),
        _ => AppleSpeechStatus::Unavailable,
    }
}

pub(super) struct Connection {
    child: Child,
    input: ChildStdin,
    messages: Lines<BufReader<ChildStdout>>,
}

impl Connection {
    pub(super) async fn open(path: &Path, language: &str) -> Result<Self, String> {
        Self::spawn(path, &[language], language, None).await
    }

    async fn spawn(
        path: &Path,
        args: &[&str],
        language: &str,
        target: Option<&str>,
    ) -> Result<Self, String> {
        if !path.is_file() {
            return Err(AppleSpeechStatus::EngineMissing.message().into());
        }
        let error = AppleSpeechStatus::Unavailable.message();
        let mut child = Command::new(path)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| error)?;
        let input = child.stdin.take().ok_or(error)?;
        let mut messages = BufReader::new(child.stdout.take().ok_or(error)?).lines();
        let line = timeout(START_TIMEOUT, messages.next_line())
            .await
            .map_err(|_| "Apple SpeechTranscriber 준비 시간이 초과됐습니다.")?
            .map_err(|_| error)?
            .ok_or(error)?;
        let ready = read_status(&line, language, target);
        if ready != AppleSpeechStatus::Ready {
            return Err(ready.message().into());
        }
        Ok(Self {
            child,
            input,
            messages,
        })
    }

    pub(super) async fn run(
        self,
        frames: mpsc::Receiver<AudioPacket>,
        output: Output<'_>,
    ) -> Result<(), String> {
        let Self {
            mut child,
            input,
            mut messages,
        } = self;
        let started = Instant::now();
        let (closing, closed) = watch::channel(false);
        let feed = feed_audio(input, frames, started);
        let read = read_captions(&mut messages, &output, started, closed);
        tokio::pin!(feed, read);
        tokio::select! {
            biased;
            result = &mut feed => {
                result?;
                closing.send_replace(true);
                read.await?;
            }
            result = &mut read => {
                result?;
                return Err("Apple SpeechTranscriber가 오디오 입력 중 종료됐습니다.".into());
            }
        }
        let status = timeout(FINISH_TIMEOUT, child.wait())
            .await
            .map_err(|_| "Apple SpeechTranscriber가 종료되지 않았습니다.")?
            .map_err(|_| "Apple SpeechTranscriber 종료를 확인하지 못했습니다.")?;
        if status.success() {
            Ok(())
        } else {
            Err("Apple SpeechTranscriber 실행이 실패했습니다.".into())
        }
    }
}

pub(super) struct Translator {
    worker: Option<Connection>,
    path: PathBuf,
    language: &'static str,
    target: &'static str,
}

impl Translator {
    pub(super) async fn stop(&mut self) {
        if let Some(mut worker) = self.worker.take() {
            let _ = worker.child.kill().await;
            let _ = worker.child.wait().await;
        }
    }

    pub(super) async fn open(
        path: &Path,
        language: &'static str,
        target: &'static str,
    ) -> Result<Self, String> {
        let mut translator = Self {
            worker: None,
            path: path.to_owned(),
            language,
            target,
        };
        translator.connect().await?;
        Ok(translator)
    }

    async fn connect(&mut self) -> Result<(), String> {
        self.worker = Some(
            Connection::spawn(
                &self.path,
                &["--translate", self.language, self.target],
                self.language,
                Some(self.target),
            )
            .await?,
        );
        Ok(())
    }

    pub(super) async fn translate(&mut self, source: &str) -> Result<String, &'static str> {
        let failed = "Apple 기기 내 번역에서 응답을 받지 못했습니다.";
        if self.worker.is_none() {
            self.connect().await.map_err(|_| failed)?;
        }
        let worker = self.worker.as_mut().ok_or(failed)?;
        let mut request = serde_json::to_vec(source).map_err(|_| failed)?;
        request.push(b'\n');
        let reply = async {
            worker.input.write_all(&request).await.map_err(|_| failed)?;
            let line = worker
                .messages
                .next_line()
                .await
                .map_err(|_| failed)?
                .ok_or(failed)?;
            serde_json::from_str::<Message>(&line).map_err(|_| failed)
        };
        match timeout(FINISH_TIMEOUT, reply).await {
            Ok(Ok(Message::Translated { text })) if !text.trim().is_empty() => Ok(text),
            Ok(Ok(Message::Translated { .. })) => Err(failed),
            _ => {
                // A late reply must never be mistaken for the next caption's translation.
                self.stop().await;
                Err(failed)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_legacy_korean_worker_is_not_advertised_as_ready_for_english() {
        assert_eq!(
            read_status(r#"{"kind":"ready"}"#, "ko", None),
            AppleSpeechStatus::Ready
        );
        assert_eq!(
            read_status(r#"{"kind":"ready"}"#, "en", None),
            AppleSpeechStatus::EngineOutdated
        );
        assert_eq!(
            read_status(r#"{"kind":"ready","language":"ko"}"#, "en", None),
            AppleSpeechStatus::EngineOutdated
        );
        assert_eq!(
            read_status(r#"{"kind":"ready","language":"en"}"#, "en", None),
            AppleSpeechStatus::Ready
        );
        assert_eq!(
            read_status(r#"{"kind":"model_missing"}"#, "en", None),
            AppleSpeechStatus::EngineOutdated
        );
        assert_eq!(
            read_status(r#"{"kind":"model_missing","language":"en"}"#, "en", None),
            AppleSpeechStatus::ModelMissing
        );
    }

    #[test]
    fn a_speech_only_worker_is_not_ready_for_an_apple_translation_session() {
        assert_eq!(
            read_status(r#"{"kind":"ready","language":"ko"}"#, "ko", Some("en")),
            AppleSpeechStatus::EngineOutdated
        );
        assert_eq!(
            read_status(
                r#"{"kind":"ready","language":"ko","target":"en"}"#,
                "ko",
                Some("en")
            ),
            AppleSpeechStatus::Ready
        );
        assert_eq!(
            read_status(
                r#"{"kind":"translation_missing","language":"ko","target":"en"}"#,
                "ko",
                Some("en")
            ),
            AppleSpeechStatus::TranslationMissing
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn apple_captions_recover_the_native_translator_after_a_worker_error() {
        use super::super::{
            realtime::Caption, AudioInput, CaptionWriter, LiveDirection, SendEvent, SubtitleEvent,
        };
        use crate::AppCore;
        use std::{os::unix::fs::PermissionsExt, sync::Arc};
        let temp = tempfile::tempdir().unwrap();
        let worker = temp.path().join("apple-worker");
        std::fs::write(
            &worker,
            r#"#!/bin/sh
test "$1 $2 $3" = '--translate ko en' || exit 2
printf '%s\n' '{"kind":"ready","language":"ko","target":"en"}'
IFS= read -r source || exit 3
if [ "$source" = '"이 요청에서는 번역이 실패합니다."' ]; then
    printf '%s\n' '{"kind":"translation_failed"}'
    IFS= read -r next || exit 0
    printf '%s\n' '{"kind":"translation_failed"}'
    exit 5
fi
test "$source" = '"다음 주에 만나요."' || exit 4
printf '%s\n' '{"kind":"translated","text":"See you next week."}'
"#,
        )
        .unwrap();
        std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut translator = Translator::open(&worker, "ko", "en").await.unwrap();
        assert!(translator
            .translate("이 요청에서는 번역이 실패합니다.")
            .await
            .is_err());
        let (events, mut observed) = mpsc::unbounded_channel();
        let emit: SendEvent = Arc::new(move |event| events.send(event).is_ok());
        let core = AppCore::new(None);
        let mut writer =
            CaptionWriter::new(&core, LiveDirection::KoreanToEnglish, None, None, &emit);
        writer.apple_translation = Some(&mut translator);
        assert!(writer
            .write(
                Caption {
                    input: AudioInput::System,
                    sequence: 1,
                    original: "다음 주에 만나요.".into(),
                    translation: None,
                    end: Instant::now(),
                },
                || false
            )
            .await
            .unwrap());
        assert!(
            matches!(observed.try_recv().unwrap(), SubtitleEvent::Original { sequence: 1, text, .. } if text == "다음 주에 만나요.")
        );
        assert!(
            matches!(observed.try_recv().unwrap(), SubtitleEvent::Translation { sequence: 1, text, .. } if text == "See you next week.")
        );
    }
}

async fn feed_audio(
    mut input: ChildStdin,
    mut frames: mpsc::Receiver<AudioPacket>,
    started: Instant,
) -> Result<(), String> {
    let mut sent_samples = 0;
    let mut tick = interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            frame = frames.recv() => {
                let Some(frame) = frame else { break; };
                if frame.pcm.is_empty() { continue; }
                let packet_end = (frame.received.saturating_duration_since(started).as_secs_f64() * RATE as f64) as usize;
                let packet_start = packet_end.saturating_sub(frame.pcm.len());
                // A resumed device packet anchors the stream after a period with no callbacks.
                while packet_start.saturating_sub(sent_samples) >= 3 * SILENCE_CHUNK {
                    send_pcm(&mut input, &[0; SILENCE_CHUNK]).await?;
                    sent_samples += SILENCE_CHUNK;
                }
                for block in frame.pcm.chunks(RATE) {
                    let pcm: Vec<_> = block.iter().map(|&sample| (sample * 32768.0).round() as i16).collect();
                    send_pcm(&mut input, &pcm).await?;
                    sent_samples += pcm.len();
                }
            }
            _ = tick.tick() => {
                // ScreenCaptureKit may deliver no frames while playback is paused.
                // Preserve a short cushion for capture jitter before inserting silence.
                let elapsed_samples = (started.elapsed().as_secs_f64() * RATE as f64) as usize;
                if elapsed_samples.saturating_sub(sent_samples) >= 3 * SILENCE_CHUNK {
                    send_pcm(&mut input, &[0; SILENCE_CHUNK]).await?;
                    sent_samples += SILENCE_CHUNK;
                }
            }
        }
    }
    Ok(())
}

async fn send_pcm(input: &mut ChildStdin, pcm: &[i16]) -> Result<(), String> {
    let mut frame = Vec::with_capacity(4 + 2 * pcm.len());
    frame.extend((pcm.len() as u32).to_le_bytes());
    frame.extend(pcm.iter().flat_map(|sample| sample.to_le_bytes()));
    timeout(Duration::from_secs(3), input.write_all(&frame))
        .await
        .map_err(|_| "Apple SpeechTranscriber 오디오 전송 시간이 초과됐습니다.")?
        .map_err(|_| "Apple SpeechTranscriber 오디오 입력이 끊겼습니다.".into())
}

async fn read_captions(
    messages: &mut Lines<BufReader<ChildStdout>>,
    output: &Output<'_>,
    started: Instant,
    mut closed: watch::Receiver<bool>,
) -> Result<(), String> {
    let mut draft = None;
    let mut last_text = String::new();
    let mut finalized_through = 0;
    let error = "Apple SpeechTranscriber에서 정상 자막 응답을 받지 못했습니다.";
    loop {
        let next = messages.next_line();
        tokio::pin!(next);
        // Time out waiting for the worker after EOF, independently of caption delivery.
        let line = tokio::select! {
            biased;
            line = &mut next => line,
            () = async { drop(closed.wait_for(|ended| *ended).await); } => {
                timeout(FINISH_TIMEOUT, &mut next).await
                    .map_err(|_| "Apple SpeechTranscriber에서 마지막 자막을 받지 못했습니다.")?
            }
        }
        .map_err(|_| error)?
        .ok_or(error)?;
        match serde_json::from_str(&line).map_err(|_| error)? {
            Message::Preview { text, end_ms } if end_ms > finalized_through => {
                let text = text.trim();
                if last_text == text {
                    continue;
                }
                last_text = text.to_owned();
                let sequence = *draft.get_or_insert_with(|| output.sequence());
                output.preview(sequence, text, None);
            }
            Message::Final { text, end_ms } if end_ms > finalized_through => {
                finalized_through = end_ms;
                last_text.clear();
                let sequence = draft.take().unwrap_or_else(|| output.sequence());
                let end = started
                    + Duration::from_millis(end_ms.min(started.elapsed().as_millis() as u64));
                output.caption(sequence, text, None, end).await?;
            }
            Message::Finished => return Ok(()),
            Message::Preview { .. } | Message::Final { .. } => (),
            _ => return Err(error.into()),
        }
    }
}
