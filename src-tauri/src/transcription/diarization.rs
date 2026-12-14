use super::{audio, provenance, run_child, FileProvider, Segment, Transcriber, CANCELLED};
use crate::transcript_store::Speakers;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    time::Instant,
};
use tokio::{process::Command, sync::watch};
use uuid::Uuid;

mod nemotron;

const PACK_HASH: &str = "9ecc07629b904dd74031fbccf890608ee3d37cef772ba3fa80e5e1bea6348b96";
const BACKEND_PROFILE: &str =
    "sherpa-onnx 2.0.3 · pyannote segmentation-3.0 + 3D-Speaker CAM++ advanced · CPU 2 threads";
const LONG_AUDIO_MS: u64 = 10 * 60 * 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiarizationBackend {
    #[default]
    Sherpa,
    Nemotron,
}

impl DiarizationBackend {
    pub(super) fn tag(self) -> &'static str {
        match self {
            Self::Sherpa => "sherpa",
            Self::Nemotron => "nemotron",
        }
    }

    pub(super) fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "sherpa" => Some(Self::Sherpa),
            "nemotron" => Some(Self::Nemotron),
            _ => None,
        }
    }
}

fn cluster_threshold(audio_ms: u64) -> &'static str {
    if audio_ms >= LONG_AUDIO_MS {
        "0.94"
    } else {
        "0.65"
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Diarization {
    Complete {
        speakers: Speakers,
        profile: String,
        model_sha256: String,
        worker_sha256: String,
        elapsed_ms: u64,
    },
    Unavailable,
    Skipped,
    Failed {
        reason: String,
    },
    NoSpeech,
}
impl Diarization {
    pub fn speakers(&self) -> Option<&Speakers> {
        if let Self::Complete { speakers, .. } = self {
            Some(speakers)
        } else {
            None
        }
    }
}

#[derive(Deserialize)]
struct Turn(u64, u64, u32);

struct Inference {
    turns: Vec<Turn>,
    profile: String,
    assets: provenance::Assets,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum WorkerOutput {
    Profile { threshold: f64, turns: Vec<Turn> },
    Legacy(Vec<Turn>),
}

// Form non-overlapping speech intervals. Repeated spans for the same speaker count once.
// None denotes simultaneous distinct speakers; silence contributes no evidence.
fn speech_regions(turns: &[Turn]) -> Vec<(u64, u64, Option<u32>)> {
    let mut events = Vec::with_capacity(2 * turns.len());
    for &Turn(start, end, speaker) in turns {
        if start < end {
            events.push((start, true, speaker));
            events.push((end, false, speaker));
        }
    }
    events.sort_unstable();
    let mut active = BTreeMap::<u32, usize>::new();
    let mut previous = 0;
    let mut regions = Vec::new();
    for (at, begin, speaker) in events {
        if previous < at && !active.is_empty() {
            let single = (active.len() == 1).then(|| *active.first_key_value().unwrap().0);
            regions.push((previous, at, single));
        }
        if begin {
            *active.entry(speaker).or_default() += 1;
        } else if let Some(count) = active.get_mut(&speaker) {
            *count -= 1;
            if *count == 0 {
                active.remove(&speaker);
            }
        }
        previous = at;
    }
    regions
}

fn assign(segments: &[Segment], turns: &[Turn], provider: FileProvider) -> Speakers {
    let regions = speech_regions(turns);
    let mut speakers = Speakers::default();
    let mut people = HashMap::new();
    for s in segments {
        let first = regions.partition_point(|r| r.1 <= s.start_ms);
        let mut voiced = 0;
        let mut exclusive = HashMap::<u32, u64>::new();
        for &(start, end, speaker) in regions[first..].iter().take_while(|r| r.0 < s.end_ms) {
            let length = end.min(s.end_ms) - start.max(s.start_ms);
            voiced += length;
            if let Some(id) = speaker {
                *exclusive.entry(id).or_default() += length;
            }
        }
        let Some((speaker, length)) = exclusive.into_iter().max_by_key(|x| x.1) else {
            continue;
        };
        // Cloud text has chunk timestamps. Any competing voice makes attribution ambiguous.
        if (provider == FileProvider::OpenAi && length != voiced)
            || length * 3 < voiced * 2
            || length * 4 < s.end_ms - s.start_ms
        {
            continue;
        }
        let id = people.entry(speaker).or_insert_with(|| {
            let id = Uuid::new_v4().to_string();
            speakers
                .names
                .insert(id.clone(), format!("화자 {}", speakers.names.len() + 1));
            id
        });
        speakers.assignments.insert(s.id.clone(), id.clone());
    }
    speakers
}

pub(super) async fn analyze(
    service: &Transcriber,
    wav: &Path,
    duration_ms: u64,
    segments: &[Segment],
    provider: FileProvider,
    stop: &mut watch::Receiver<bool>,
    backend: DiarizationBackend,
) -> Result<Diarization, String> {
    if *stop.borrow() {
        return Err(CANCELLED.into());
    }
    if segments.is_empty() {
        return Ok(Diarization::NoSpeech);
    }
    let start = Instant::now();
    let result = match backend {
        DiarizationBackend::Sherpa => infer_sherpa(service, wav, duration_ms, stop).await,
        DiarizationBackend::Nemotron => nemotron::infer(service, wav, duration_ms, stop).await,
    };
    match result {
        Ok(Some(done)) => Ok(Diarization::Complete {
            speakers: assign(segments, &done.turns, provider),
            profile: done.profile,
            model_sha256: done.assets.model,
            worker_sha256: done.assets.worker,
            elapsed_ms: start.elapsed().as_millis() as u64,
        }),
        Ok(None) => Ok(Diarization::Unavailable),
        Err(_) if *stop.borrow() => Err(CANCELLED.into()),
        Err(reason) => Ok(Diarization::Failed { reason }),
    }
}

pub(super) fn available_backends(service: &Transcriber) -> Vec<DiarizationBackend> {
    let mut backends = vec![DiarizationBackend::Sherpa];
    if nemotron::available(service) {
        backends.push(DiarizationBackend::Nemotron);
    }
    backends
}

async fn infer_sherpa(
    service: &Transcriber,
    wav: &Path,
    duration_ms: u64,
    stop: &mut watch::Receiver<bool>,
) -> Result<Option<Inference>, String> {
    let pack = service.models_dir.with_file_name("diarization");
    let dir = service.sherpa_dir();
    let worker = dir.join("diarize");
    let models = provenance::members(&pack, &["segmentation.onnx", "embedding.onnx"]);
    if !worker.is_file() || !models.iter().all(|(_, p)| p.is_file()) {
        return Ok(None);
    }
    let audio_ms = if duration_ms >= LONG_AUDIO_MS {
        let input = wav.to_owned();
        let cancel = stop.clone();
        let (_, ranges) =
            tokio::task::spawn_blocking(move || audio::whisper_ranges(&input, &cancel))
                .await
                .map_err(|_| "화자 구분용 오디오 길이를 확인하지 못했습니다.")??;
        ranges.iter().map(|range| range.len() as u64).sum::<u64>() / 16
    } else {
        duration_ms
    };
    let assets = provenance::Assets::read(
        models,
        provenance::members(
            &dir,
            &[
                "diarize",
                "libonnxruntime.dylib",
                "libsherpa-onnx-c-api.dylib",
            ],
        ),
        stop.clone(),
    )
    .await?;
    if assets.model != PACK_HASH {
        return Err("화자 구분 모델의 파일 지문이 일치하지 않습니다.".into());
    }
    let output = tempfile::NamedTempFile::new_in(wav.parent().unwrap())
        .map_err(|_| "화자 구분 임시 파일을 만들지 못했습니다.")?;
    let mut command = Command::new(worker);
    command
        .arg(pack.join("segmentation.onnx"))
        .arg(pack.join("embedding.onnx"))
        .arg(wav)
        .arg(output.path())
        .env(
            "MALIMANA_DIARIZATION_THRESHOLD",
            cluster_threshold(audio_ms),
        );
    assets.verify()?;
    run_child(command, stop, "로컬 화자 구분 워커를 실행하지 못했습니다.").await?;
    assets.verify()?;
    let worker_output: WorkerOutput = serde_json::from_reader(output.as_file())
        .map_err(|_| "화자 구분 결과를 읽지 못했습니다.")?;
    let (threshold, turns) = match worker_output {
        WorkerOutput::Profile { threshold, turns } => (threshold, turns),
        WorkerOutput::Legacy(turns) => (0.65, turns),
    };
    Ok(Some(Inference {
        turns,
        profile: format!(
            "{BACKEND_PROFILE} · cluster threshold {threshold:.2} · exclusive-two-thirds-v1"
        ),
        assets,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stronger_clustering_starts_at_ten_minutes_of_audio() {
        assert_eq!(cluster_threshold(599_999), "0.65");
        assert_eq!(cluster_threshold(600_000), "0.94");
    }

    #[test]
    fn assigns_dominant_speech_and_leaves_ties_overlap_and_sparse_evidence_unknown() {
        let segments = (0..8)
            .map(|i| Segment {
                id: i.to_string(),
                start_ms: i * 1000,
                end_ms: (i + 1) * 1000,
                text: "말".into(),
            })
            .collect::<Vec<_>>();
        let turns = vec![
            Turn(0, 800, 9),
            Turn(300, 900, 9),
            Turn(1000, 2000, 4),
            Turn(2000, 2500, 4),
            Turn(2500, 3000, 9),
            Turn(3000, 4000, 4),
            Turn(3000, 4000, 9),
            Turn(4000, 4050, 9),
            Turn(5000, 6000, 9),
            Turn(6000, 6600, 4),
            Turn(6600, 7000, 9),
            Turn(7000, 7700, 4),
            Turn(7700, 8000, 9),
        ];
        let labels = assign(&segments, &turns, FileProvider::Local);
        assert_eq!(labels.names.len(), 2);
        for (id, name) in [
            ("0", "화자 1"),
            ("1", "화자 2"),
            ("5", "화자 1"),
            ("7", "화자 2"),
        ] {
            assert_eq!(labels.names[&labels.assignments[id]], name);
        }
        for id in ["2", "3", "4", "6"] {
            assert!(!labels.assignments.contains_key(id));
        }
    }

    #[test]
    fn cloud_chunks_only_attribute_text_when_all_voiced_audio_has_one_speaker() {
        let segments = [Segment {
            id: "chunk".into(),
            start_ms: 0,
            end_ms: 12_000,
            text: "말".into(),
        }];
        assert!(assign(&segments, &[Turn(0, 9000, 1)], FileProvider::OpenAi)
            .assignments
            .contains_key("chunk"));
        for other in [Turn(9000, 12_000, 2), Turn(6000, 7000, 2)] {
            assert!(
                !assign(&segments, &[Turn(0, 9000, 1), other], FileProvider::OpenAi)
                    .assignments
                    .contains_key("chunk")
            );
        }
    }
}
