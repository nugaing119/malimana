use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin, ChildStdout, Command},
    time::timeout,
};

pub(super) const VAD_MODEL: &str = "ggml-silero-v6.2.0.bin";
const SHORT_REPLY_FLAG: u32 = 1 << 31;

pub(super) struct Recognizer {
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
    supports_short_replies: bool,
}

impl Recognizer {
    pub(super) async fn start(
        executable: &Path,
        weights: &Path,
        language: &str,
        prompt: Option<&str>,
    ) -> Result<Self, String> {
        let vad = executable.with_file_name(VAD_MODEL);
        if !vad.is_file() {
            return Err("실시간 자막 음성 감지 모델을 설치해 주세요.".into());
        }
        let mut command = Command::new(executable);
        command.arg(weights).arg(language).arg(vad);
        if prompt.is_some() {
            command.arg("--glossary");
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| "실시간 전사 엔진을 실행하지 못했습니다.")?;
        let mut input = child
            .stdin
            .take()
            .ok_or("전사 엔진 입력을 열지 못했습니다.")?;
        let mut output = child
            .stdout
            .take()
            .ok_or("전사 엔진 출력을 열지 못했습니다.")?;
        let mut version = [0; 4];
        timeout(Duration::from_secs(25), output.read_exact(&mut version))
            .await
            .map_err(|_| "실시간 전사 모델을 준비하는 데 시간이 너무 오래 걸렸습니다.")?
            .map_err(|_| match prompt {
                Some(_) => "용어집을 지원하는 실시간 Whisper 실행기와 모델을 확인해 주세요.",
                None => "Whisper 또는 음성 감지 모델을 준비하지 못했습니다.",
            })?;
        if let Some(prompt) = prompt {
            if !matches!(&version, b"MLW4" | b"MLW6") {
                return Err("용어집을 지원하는 실시간 Whisper 실행기가 필요합니다.".into());
            }
            let mut message = Vec::with_capacity(4 + prompt.len());
            message.extend((prompt.len() as u32).to_le_bytes());
            message.extend(prompt.as_bytes());
            let mut acknowledgment = [0; 4];
            timeout(Duration::from_secs(5), async {
                input.write_all(&message).await?;
                output.read_exact(&mut acknowledgment).await
            })
            .await
            .map_err(|_| "용어집 전달 시간이 초과됐습니다.")?
            .map_err(|_| "Whisper에 용어집을 전달하지 못했습니다.")?;
            match &acknowledgment {
                b"GLS1" => {}
                b"GLEN" => {
                    return Err("Whisper가 한 번에 참고할 수 있도록 용어집을 줄여 주세요.".into())
                }
                _ => return Err("Whisper가 용어집을 확인하지 못했습니다.".into()),
            }
        } else if !matches!(&version, b"MLW3" | b"MLW5") {
            return Err("실시간 전사 엔진 버전이 맞지 않습니다.".into());
        }
        Ok(Self {
            child,
            input,
            output,
            supports_short_replies: matches!(&version, b"MLW5" | b"MLW6"),
        })
    }

    pub(super) async fn recognize(
        &mut self,
        pcm: &[i16],
        from_ms: u32,
        until_ms: Option<u32>,
    ) -> Result<String, String> {
        self.decode(pcm, from_ms, until_ms, 0).await
    }

    // The MLW5/6 short-reply flag requests a one-second decode budget and
    // returns an empty result on expiry, keeping the worker stream aligned.
    pub(super) async fn recognize_budgeted(&mut self, pcm: &[i16]) -> Result<String, String> {
        if !self.supports_short_replies {
            return Ok(String::new());
        }
        self.decode(pcm, 0, None, SHORT_REPLY_FLAG).await
    }

    async fn decode(
        &mut self,
        pcm: &[i16],
        from_ms: u32,
        until_ms: Option<u32>,
        flags: u32,
    ) -> Result<String, String> {
        let message = audio_request(pcm, from_ms, until_ms, flags);
        timeout(Duration::from_secs(15), async {
            let error = |_| "실시간 전사 엔진의 연결이 끊겼습니다.";
            self.input.write_all(&message).await.map_err(error)?;
            let size = self.output.read_u32_le().await.map_err(error)? as usize;
            if size > 16 * 1024 {
                return Err("실시간 전사 응답이 너무 큽니다.");
            }
            let mut bytes = vec![0; size];
            self.output.read_exact(&mut bytes).await.map_err(error)?;
            Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
        })
        .await
        .map_err(|_| "실시간 전사 응답 시간이 초과됐습니다.".to_owned())?
        .map_err(str::to_owned)
    }

    pub(super) async fn stop(&mut self) {
        let _ = self.child.kill().await;
    }
}

// Preserve the worker's little-endian header and send one contiguous payload.
// On Apple Silicon i16 is already in the wire format.
fn audio_request(pcm: &[i16], from_ms: u32, until_ms: Option<u32>, flags: u32) -> Vec<u8> {
    let mut message = Vec::with_capacity(12 + std::mem::size_of_val(pcm));
    message.extend((pcm.len() as u32 | flags).to_le_bytes());
    message.extend(from_ms.to_le_bytes());
    message.extend(until_ms.unwrap_or(0).to_le_bytes());
    #[cfg(target_endian = "little")]
    message.extend_from_slice(bytemuck::cast_slice(pcm));
    #[cfg(target_endian = "big")]
    for sample in pcm {
        message.extend(sample.to_le_bytes());
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn worker_request_preserves_flags_bounds_and_pcm_bytes() {
        let frames = [i16::MIN, -1, 0, 1, i16::MAX];
        let packet = audio_request(&frames, 400, Some(7500), 0);
        assert_eq!(
            packet,
            [5, 0, 0, 0, 144, 1, 0, 0, 76, 29, 0, 0, 0, 128, 255, 255, 0, 0, 1, 0, 255, 127]
        );
        let short = audio_request(&frames, 0, None, SHORT_REPLY_FLAG);
        assert_eq!(short[..12], [5, 0, 0, 128, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(packet[12..], short[12..]);
    }
}
