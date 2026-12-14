use super::{provenance, run_child, Inference, Transcriber, Turn};
use serde::Deserialize;
use std::{
    fs::File,
    path::{Path, PathBuf},
};
use tokio::{process::Command, sync::watch};

const MODEL: &str = "Nemotron-3-Diarization.q8_0.gguf";
const MODEL_SHA256: &str = "08456d9e22cd9a323c0364d98375f3746d6e68507ebb705cd46438c534c7a3a1";
const WORKER_FILES: &str = include_str!("../../../../scripts/nemotron-runtime-files.txt");
const PROFILE: &str =
    "NeMo-Speech.cpp v0.3.1 · Nemotron 3 Diarization Q8_0 · Metal · v3-offline · exclusive-two-thirds-v1";

fn worker_dir(service: &Transcriber) -> PathBuf {
    service.executable.with_file_name("nemotron")
}

fn model(service: &Transcriber) -> PathBuf {
    service
        .models_dir
        .with_file_name("diarization")
        .join("nemotron")
        .join(MODEL)
}

pub(super) fn available(service: &Transcriber) -> bool {
    let dir = worker_dir(service);
    model(service).is_file() && WORKER_FILES.lines().all(|name| dir.join(name).is_file())
}

#[derive(Deserialize)]
struct Output {
    segments: Vec<SpeakerSpan>,
}

#[derive(Deserialize)]
struct SpeakerSpan {
    start: f64,
    end: f64,
    speaker: u32,
}

fn turns(output: Output, duration_ms: u64) -> Result<Vec<Turn>, String> {
    const INVALID: &str = "Nemotron 화자 구간 형식이 올바르지 않습니다.";
    let mut turns = Vec::with_capacity(output.segments.len());
    for span in output.segments {
        if !span.start.is_finite()
            || !span.end.is_finite()
            || span.start < 0.0
            || span.end <= span.start
            || !(1..=8).contains(&span.speaker)
        {
            return Err(INVALID.into());
        }
        let from = ((span.start * 1000.0).round() as u64).min(duration_ms);
        let to = ((span.end * 1000.0).round() as u64).min(duration_ms);
        if from < to {
            turns.push(Turn(from, to, span.speaker));
        }
    }
    Ok(turns)
}

pub(super) async fn infer(
    service: &Transcriber,
    wav: &Path,
    duration_ms: u64,
    stop: &mut watch::Receiver<bool>,
) -> Result<Option<Inference>, String> {
    if !available(service) {
        return Err("Nemotron 3 모델 또는 실행기 파일이 없습니다.".into());
    }
    let dir = worker_dir(service);
    let model = model(service);
    let files: Vec<_> = WORKER_FILES.lines().collect();
    let assets = provenance::Assets::read(
        vec![(MODEL.into(), model.clone())],
        provenance::members(&dir, &files),
        stop.clone(),
    )
    .await?;
    if assets.model != MODEL_SHA256 {
        return Err("Nemotron 화자 모델의 파일 지문이 일치하지 않습니다.".into());
    }
    let output = tempfile::NamedTempFile::new_in(wav.parent().unwrap())
        .map_err(|_| "화자 구분 임시 파일을 만들지 못했습니다.")?;
    let mut command = Command::new(dir.join("bin/nemo-speech"));
    command
        .arg("diarize")
        .arg(wav)
        .arg("--model")
        .arg(model)
        .args([
            "--device",
            "metal",
            "--preset",
            "v3-offline",
            "--format",
            "json",
            "--force",
            "--output",
        ])
        .arg(output.path());
    assets.verify()?;
    run_child(command, stop, "로컬 Nemotron 3 화자 구분에 실패했습니다.").await?;
    assets.verify()?;
    let file = File::open(output.path()).map_err(|_| "Nemotron 화자 결과를 열 수 없습니다.")?;
    let output =
        serde_json::from_reader(file).map_err(|_| "Nemotron 화자 결과를 읽지 못했습니다.")?;
    Ok(Some(Inference {
        turns: turns(output, duration_ms)?,
        profile: PROFILE.into(),
        assets,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_seconds_to_bounded_milliseconds_and_keeps_overlap() {
        let output = serde_json::from_str(
            r#"{"file":"input.wav","segments":[
            {"start":0.211,"end":2.399,"speaker":1},
            {"start":1.771,"end":3.009,"speaker":4}
        ]}"#,
        )
        .unwrap();
        let actual: Vec<_> = turns(output, 3000)
            .unwrap()
            .into_iter()
            .map(|Turn(a, b, c)| (a, b, c))
            .collect();
        assert_eq!(actual, [(211, 2399, 1), (1771, 3000, 4)]);
    }
}
