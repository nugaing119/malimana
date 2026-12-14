use super::{provenance, recovery::Batch, *};

const WHISPER_OPTIONS: &[&str] = &["-t", "4", "-bo", "1", "-bs", "1", "-nf", "-np", "-oj"];

fn whisper_arguments(language: FileLanguage) -> impl Iterator<Item = &'static str> {
    ["-l", language.code()]
        .into_iter()
        .chain(WHISPER_OPTIONS.iter().copied())
}

pub(super) enum Engine {
    OpenAi(Option<openai::Session>),
    Qwen {
        executable: PathBuf,
        pack: PathBuf,
    },
    Whisper {
        executable: PathBuf,
        weights: PathBuf,
    },
    Cohere {
        executable: PathBuf,
        weights: PathBuf,
    },
}

impl Engine {
    pub(super) fn selected(service: &Transcriber, model: &str, language: FileLanguage) -> Self {
        if model == cohere::MODEL {
            return Self::Cohere {
                executable: service.cohere_dir().join("crispasr"),
                weights: service.cohere_model(),
            };
        }
        match QWEN_MODELS.iter().find(|(id, _)| *id == model) {
            Some((_, size)) => Self::Qwen {
                executable: if language == FileLanguage::Auto {
                    service.qwen_worker()
                } else {
                    service.qwen_language_worker()
                },
                pack: service.qwen_pack(size),
            },
            None => Self::Whisper {
                executable: service.executable.clone(),
                weights: service.models_dir.join(model),
            },
        }
    }

    pub(super) fn version(&self) -> &str {
        match self {
            Self::OpenAi(_) => "OpenAI Audio API",
            Self::Qwen { .. } => "sherpa-onnx 2.0.3",
            Self::Whisper { .. } => "whisper.cpp v1.9.6",
            Self::Cohere { .. } => "CrispASR v0.8.57",
        }
    }
    pub(super) fn device(&self) -> &str {
        match self {
            Self::OpenAi(_) => "OpenAI",
            Self::Qwen { .. } => "CPU",
            Self::Whisper { .. } => "자동 (whisper.cpp)",
            Self::Cohere { .. } => "자동 (CrispASR Metal)",
        }
    }
    pub(super) fn options(&self, language: FileLanguage) -> String {
        match self {
            Self::OpenAi(_) => format!("WAV PCM16 16 kHz mono; language={}", language.code()),
            Self::Qwen { .. } if language == FileLanguage::Auto => "native-batch".into(),
            Self::Qwen { .. } => format!("native-batch; language={}", language.code()),
            Self::Whisper { .. } => format!(
                "{}; pcm16-zero-gaps-v1",
                whisper_arguments(language).collect::<Vec<_>>().join(" ")
            ),
            Self::Cohere { .. } => cohere::settings(language),
        }
    }

    pub(super) async fn assets(
        &self,
        stop: watch::Receiver<bool>,
    ) -> Result<Option<provenance::Assets>, String> {
        let (model, worker) = match self {
            Self::OpenAi(_) => return Ok(None),
            Self::Qwen { executable, pack } => (
                provenance::members(pack, QWEN_FILES),
                provenance::members(
                    executable.parent().unwrap(),
                    &[
                        executable.file_name().unwrap().to_str().unwrap(),
                        "libonnxruntime.dylib",
                        "libsherpa-onnx-c-api.dylib",
                    ],
                ),
            ),
            Self::Whisper {
                executable,
                weights,
            } => (
                vec![("weights".into(), weights.clone())],
                vec![("whisper-cli".into(), executable.clone())],
            ),
            Self::Cohere {
                executable,
                weights,
            } => (
                vec![("weights".into(), weights.clone())],
                provenance::members(executable.parent().unwrap(), cohere::WORKER_FILES),
            ),
        };
        provenance::Assets::read(model, worker, stop)
            .await
            .map(Some)
    }

    pub(super) async fn decode(
        &self,
        wav: &Path,
        prefix: &Path,
        start_ms: u64,
        end_ms: u64,
        language: FileLanguage,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<Batch, String> {
        if let Self::Whisper { .. } = self {
            let input = wav.to_owned();
            let cancel = stop.clone();
            let (total, ranges) =
                tokio::task::spawn_blocking(move || audio::whisper_ranges(&input, &cancel))
                    .await
                    .map_err(|_| "오디오 검사가 중단됐습니다.")??;
            if ranges.len() != 1 || ranges[0] != (0..total) {
                let mut out = Batch {
                    settings: self.options(language),
                    language: String::new(),
                    segments: vec![],
                };
                for range in ranges {
                    let from = start_ms + u64::from(range.start) / 16;
                    let to = (start_ms + u64::from(range.end) / 16).min(end_ms);
                    let path = prefix.with_extension("speech.wav");
                    let src = wav.to_owned();
                    let dest = path.clone();
                    let cancel = stop.clone();
                    tokio::task::spawn_blocking(move || {
                        audio::copy_range(&src, &dest, range, &cancel)
                    })
                    .await
                    .map_err(|_| "발언 구간 준비가 중단됐습니다.")??;
                    let part = self
                        .decode_one(&path, prefix, from, to, language, stop)
                        .await?;
                    if out.language.is_empty() {
                        out.language = part.language;
                    } else if out.language != part.language {
                        out.language = "auto".into();
                    }
                    out.segments.extend(part.segments);
                    std::fs::remove_file(path)
                        .map_err(|_| "발언 임시 파일을 정리하지 못했습니다.")?;
                }
                if out.language.is_empty() {
                    out.language = language.code().into();
                }
                return Ok(out);
            }
        }
        self.decode_one(wav, prefix, start_ms, end_ms, language, stop)
            .await
    }

    async fn decode_one(
        &self,
        wav: &Path,
        prefix: &Path,
        start_ms: u64,
        end_ms: u64,
        language: FileLanguage,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<Batch, String> {
        let json = prefix.with_extension("json");
        let command = match self {
            Self::OpenAi(session) => {
                let session = session
                    .as_ref()
                    .ok_or("OpenAI 파일 전사 연결이 없습니다.")?;
                if *stop.borrow() {
                    return Err(CANCELLED.into());
                }
                let data =
                    std::fs::read(wav).map_err(|_| "전송할 오디오 구간을 읽지 못했습니다.")?;
                let hint = (language != FileLanguage::Auto).then_some(language.code());
                let (text, detected) = tokio::select! {
                    biased;
                    _ = stop.changed() => return Err(CANCELLED.into()),
                    result = session.transcribe(data, hint) => result.map_err(openai::Error::message)?,
                };
                return Ok(Batch {
                    segments: if text.is_empty() || start_ms >= end_ms {
                        vec![]
                    } else {
                        vec![Segment {
                            id: Uuid::new_v4().to_string(),
                            start_ms,
                            end_ms,
                            text,
                        }]
                    },
                    language: detected.unwrap_or_else(|| language.code().into()),
                    settings: self.options(language),
                });
            }
            Self::Qwen { executable, pack } => {
                let mut c = Command::new(executable);
                c.arg(pack).arg(wav).arg(&json);
                if language != FileLanguage::Auto {
                    c.arg(language.code());
                }
                c
            }
            Self::Whisper {
                executable,
                weights,
            } => {
                let mut c = Command::new(executable);
                c.arg("-m")
                    .arg(weights)
                    .arg("-f")
                    .arg(wav)
                    .args(whisper_arguments(language))
                    .arg("-of")
                    .arg(prefix);
                c
            }
            Self::Cohere {
                executable,
                weights,
            } => {
                let mut c = Command::new(executable);
                c.arg("-m")
                    .arg(weights)
                    .arg("-f")
                    .arg(wav)
                    .args(cohere::arguments(language))
                    .arg("-of")
                    .arg(prefix);
                c
            }
        };
        run_child(
            command,
            stop,
            "로컬 전사 엔진을 실행하지 못했습니다. 모델 파일과 엔진 설치를 확인해 주세요.",
        )
        .await?;
        let bytes = std::fs::read(&json).map_err(|_| "전사 결과 파일이 없습니다.")?;
        let raw = self.parse_output(&bytes)?;
        let settings = match self {
            Self::Qwen { .. } => raw
                .settings
                .ok_or("전사 워커의 설정 정보가 없습니다. 워커를 갱신해 주세요.")?,
            _ => self.options(language),
        };
        let mut segments = Vec::new();
        for s in raw.transcription {
            let from = start_ms.saturating_add(s.offsets.from).min(end_ms);
            let to = start_ms.saturating_add(s.offsets.to).min(end_ms);
            if !s.text.trim().is_empty() && from < to {
                segments.push(Segment {
                    id: Uuid::new_v4().to_string(),
                    start_ms: from,
                    end_ms: to,
                    text: s.text.trim().into(),
                });
            }
        }
        std::fs::remove_file(json).map_err(|_| "임시 전사 결과를 정리하지 못했습니다.")?;
        Ok(Batch {
            segments,
            settings,
            language: raw.result.language,
        })
    }

    fn parse_output(&self, bytes: &[u8]) -> Result<WhisperOutput, String> {
        let output = match self {
            // whisper.cpp can end a segment in the middle of a UTF-8 character.
            // Preserve the other text and timestamps, with U+FFFD at the damaged byte sequence.
            Self::Whisper { .. } => serde_json::from_str(&String::from_utf8_lossy(bytes)),
            Self::Qwen { .. } => serde_json::from_slice(bytes),
            Self::Cohere { .. } => cohere::parse_output(bytes),
            Self::OpenAi(_) => return Err("OpenAI 전사 응답 형식을 읽을 수 없습니다.".into()),
        };
        output.map_err(|_| "전사 결과 형식을 읽을 수 없습니다.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whisper_keeps_other_segments_when_a_character_is_incomplete() {
        let engine = Engine::Whisper {
            executable: PathBuf::new(),
            weights: PathBuf::new(),
        };
        let bytes = [
            br#"{"result":{"language":"ko"},"transcription":[{"offsets":{"from":0,"to":300},"text":""#.as_slice(),
            b"\xeb\xb6",
            br#""},{"offsets":{"from":300,"to":600},"text":""#,
            "안".as_bytes(),
            br#""}]}"#,
        ]
        .concat();
        let result = engine.parse_output(&bytes).unwrap();
        assert_eq!(result.transcription[0].text, "�");
        assert_eq!(result.transcription[1].text, "안");
        assert_eq!(result.transcription[1].offsets.from, 300);
        assert!(engine.parse_output(&bytes[..bytes.len() - 1]).is_err());
    }
}
