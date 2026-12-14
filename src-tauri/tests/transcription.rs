use malimana::transcription::Transcriber;
use std::fs;

#[test]
fn prefers_cohere_when_its_model_and_complete_worker_are_installed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let whisper = root.join("models/whisper");
    let cohere = root.join("models/cohere-asr");
    let engine = root.join("engine/asr/cohere");
    for dir in [&whisper, &cohere, &engine] {
        fs::create_dir_all(dir).unwrap();
    }
    let small = "ggml-small-q5_1.bin";
    let model = "cohere-transcribe-2-q8_0.gguf";
    fs::write(whisper.join(small), b"model").unwrap();
    let service = Transcriber::new(
        whisper,
        root.join("engine/asr/whisper-cli"),
        root.join("scratch"),
    );

    fs::write(cohere.join(model), b"model").unwrap();
    assert_eq!(service.models(), [small]);
    fs::write(engine.join("crispasr"), b"worker").unwrap();
    assert_eq!(service.models(), [small]);
    fs::write(engine.join("libc2pa_c.dylib"), b"runtime").unwrap();
    assert_eq!(service.models(), [model, small]);
}

#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "requires the prepared Cohere/diarization workers and the public AMI full meeting"]
async fn cohere_resumes_a_meeting_and_preserves_playback_speakers_and_edits() {
    use malimana::transcript_store::{Edits, TranscriptStore};
    use malimana::transcription::{
        diarization::Diarization, recovery::RecoveryStore, FileProgress, Input,
    };
    use std::{cell::RefCell, path::Path};

    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let tmp = tempfile::tempdir().unwrap();
    let build = || {
        Transcriber::new(
            base.join("models/whisper"),
            base.join("engine/asr/whisper-cli"),
            tmp.path().join("scratch"),
        )
    };
    let model = "cohere-transcribe-2-q8_0.gguf";
    let source = base.join("asr/ami/IS1009a.Array1-01.wav");
    let store = RecoveryStore(tmp.path().join("progress.sqlite3"));
    let service = build();
    let media = service.select(&source).unwrap();
    let job = RefCell::new(String::new());
    let paused = service
        .run_file(
            Input::Selected(&media.id),
            model,
            Some((&store, None)),
            |id| {
                job.replace(id);
                Ok(())
            },
            |_| panic!("pausing must not publish a playback file"),
            |event| {
                if matches!(event, FileProgress::Checkpoint(info) if info.next_sample > 0) {
                    service.cancel(&job.borrow());
                }
            },
        )
        .await;
    assert_eq!(paused.err().as_deref(), Some("전사를 취소했습니다."));
    let progress = store.status().unwrap().unwrap();
    assert!(progress.next_sample > 0 && progress.next_sample < progress.total_samples);
    drop(service);

    let service = build();
    let result = service
        .run_file(
            Input::Reconnect(&source),
            model,
            Some((&store, Some(&progress.id))),
            |_| Ok(()),
            |path| {
                assert!(path.is_file());
                Ok(())
            },
            |_| {},
        )
        .await
        .unwrap();
    let draft = &result.draft;
    assert_eq!(draft.id, progress.id);
    assert_eq!(draft.model, model);
    assert_eq!(draft.engine_version, "CrispASR v0.8.57");
    assert!(draft.segments.len() > 20);
    assert!(draft
        .segments
        .iter()
        .any(|s| s.start_ms > u64::from(progress.next_sample) / 16));
    assert!(draft
        .segments
        .iter()
        .all(|s| s.start_ms < s.end_ms && s.end_ms <= draft.duration_ms));
    let Some(Diarization::Complete { speakers, .. }) = &draft.diarization else {
        panic!("Cohere transcript did not get a completed speaker result");
    };
    assert_eq!(
        speakers.names.len(),
        4,
        "AMI IS1009a has four annotated speakers"
    );
    assert!(!speakers.assignments.is_empty());
    eprintln!(
        "{} timed segments, {} speakers, {} assignments",
        draft.segments.len(),
        speakers.names.len(),
        speakers.assignments.len()
    );

    let database = tmp.path().join("transcripts.sqlite3");
    let library = TranscriptStore::new(database.clone());
    let edits = Edits::from([(draft.segments[0].id.clone(), "Reviewed opening.".into())]);
    library.save(draft, &edits, None).unwrap();
    drop(library);
    let reopened = TranscriptStore::new(database).open(&draft.id).unwrap();
    assert_eq!(reopened.draft.segments, draft.segments);
    assert_eq!(reopened.edits, edits);
    assert_eq!(reopened.speakers, *speakers);

    let fingerprint = draft.audio_sha256.clone();
    service.clear().unwrap();
    let linked = service
        .link(&source, &fingerprint, |_| Ok(()), |_| Ok(()))
        .await
        .unwrap();
    assert!(linked.playback_path.is_file());
    service.shutdown().await;
    assert!(!linked.playback_path.exists());
}

#[tokio::test]
#[ignore = "requires prepared Qwen3-ASR native workers, models and bilingual QA clips"]
async fn qwen_models_emit_bounded_playable_spans_and_match_only_the_original_audio() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let scratch = tempfile::tempdir().unwrap();
    let service = Transcriber::new(
        base.join("models/whisper"),
        base.join("engine/asr/whisper-cli"),
        scratch.path().into(),
    );
    let path = base.join("asr/cases/mix-02.wav");
    let original = service.select(&path).unwrap();
    let mut fingerprint = None;
    for name in ["qwen3-asr-0.6b-int8", "qwen3-asr-1.7b-int8"] {
        assert!(service.models().iter().any(|m| m == name));
        let result = service
            .run(&original.id, name, |_| Ok(()), |_| Ok(()))
            .await
            .unwrap();
        let provenance = result
            .draft
            .provenance
            .as_ref()
            .expect("new ASR draft has provenance");
        assert_eq!(provenance.model_sha256.len(), 64);
        assert_eq!(provenance.worker_sha256.len(), 64);
        assert!(provenance.settings.contains("local-rms-v3"));
        assert_eq!(result.draft.model, name);
        assert_eq!(result.draft.engine_version, "sherpa-onnx 2.0.3");
        assert!(result
            .draft
            .segments
            .iter()
            .all(|s| s.start_ms < s.end_ms && s.end_ms <= result.draft.duration_ms));
        let english = result
            .draft
            .segments
            .iter()
            .find(|s| s.text.to_lowercase().contains("backup"))
            .expect("English span");
        assert!((1400..2100).contains(&english.start_ms) && (3400..4000).contains(&english.end_ms));
        eprintln!(
            "{name}: {} segments, English {}..{} ms, {} ms elapsed",
            result.draft.segments.len(),
            english.start_ms,
            english.end_ms,
            result.draft.elapsed_ms
        );
        if let Some(hash) = &fingerprint {
            assert_eq!(hash, &result.draft.audio_sha256);
        }
        fingerprint = Some(result.draft.audio_sha256);
    }
    service.clear().unwrap();
    let hash = fingerprint.unwrap();
    assert!(service
        .link(
            &base.join("asr/cases/mix-01.wav"),
            &hash,
            |_| Ok(()),
            |_| panic!("wrong file")
        )
        .await
        .is_err());
    assert!(service.selected().is_none());
    let link = service
        .link(
            &path,
            &hash,
            |_| Ok(()),
            |p| {
                assert!(p.exists());
                Ok(())
            },
        )
        .await
        .unwrap();
    assert!(link.playback_path.exists());
    service.shutdown().await;
    assert!(!link.playback_path.exists());
}

#[tokio::test]
async fn only_selected_audio_and_installed_whisper_models_can_start_a_job() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("ggml-small-q5_1.bin"), b"test model").unwrap();
    fs::write(
        root.join("ggml-large-v3-turbo-q5_0.bin.part"),
        b"incomplete",
    )
    .unwrap();
    let media = root.join("meeting.wav");
    fs::write(&media, b"input").unwrap();
    let service = Transcriber::new(
        root.to_owned(),
        root.join("missing-worker"),
        root.join("scratch"),
    );
    assert_eq!(service.models(), ["ggml-small-q5_1.bin"]);
    let old = service.select(&media).unwrap();
    let new = service.select(&media).unwrap();
    assert!(service
        .run(&old.id, "ggml-small-q5_1.bin", |_| Ok(()), |_| Ok(()))
        .await
        .is_err());
    assert!(service
        .run(&new.id, "../ggml-small-q5_1.bin", |_| Ok(()), |_| Ok(()))
        .await
        .is_err());
    assert!(service
        .run(&new.id, "ggml-small-q5_1.bin", |_| Ok(()), |_| Ok(()))
        .await
        .is_err());
    assert!(service.select(&root.join("missing.wav")).is_err());
    assert_eq!(service.selected().unwrap().id, new.id);
}

#[test]
fn prefers_small_over_other_whisper_models() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let turbo = "ggml-large-v3-turbo-q5_0.bin";
    let small = "ggml-small-q5_1.bin";
    fs::write(root.join(turbo), b"turbo").unwrap();
    let service = Transcriber::new(root.into(), root.join("whisper-cli"), root.join("scratch"));
    assert_eq!(service.models(), [turbo]);
    fs::write(root.join(small), b"small").unwrap();
    assert_eq!(service.models(), [small, turbo]);
}

#[tokio::test]
async fn cancellation_acknowledges_an_active_job_and_frees_the_slot() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let model = "ggml-small-q5_1.bin";
    fs::write(root.join(model), b"fixture").unwrap();
    fs::write(root.join("input.wav"), b"fixture").unwrap();
    let service = Transcriber::new(root.into(), root.join("unused"), root.join("scratch"));
    let media = service.select(&root.join("input.wav")).unwrap();
    for _ in 0..2 {
        let outcome = service
            .run(
                &media.id,
                model,
                |job_id| {
                    assert!(service.select(&root.join("input.wav")).is_err());
                    service.cancel(&job_id);
                    Ok(())
                },
                |_| panic!("cancelled job must not publish audio"),
            )
            .await;
        assert_eq!(outcome.err().as_deref(), Some("전사를 취소했습니다."));
        assert_eq!(fs::read_dir(root.join("scratch")).unwrap().count(), 0);
    }
}

#[tokio::test]
#[ignore = "requires prepared Whisper models, native worker and the public FLEURS QA clip"]
async fn all_three_real_models_produce_playable_timestamped_speech() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let scratch = tempfile::tempdir().unwrap();
    let service = Transcriber::new(
        base.join("models/whisper"),
        base.join("engine/asr/whisper-cli"),
        scratch.path().into(),
    );
    let fixture = std::env::var_os("MALIMANA_QA_AUDIO")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| base.join("asr/cases/en_us-12741024238657315067.wav"));
    let media = service.select(&fixture).unwrap();
    let models = service.models();
    let models: Vec<_> = models
        .into_iter()
        .filter(|m| m.starts_with("ggml-"))
        .collect();
    assert_eq!(models.len(), 3);
    let mut previous: Option<std::path::PathBuf> = None;
    for model in models {
        let out = service
            .run(
                &media.id,
                &model,
                |_| Ok(()),
                |p| {
                    assert!(p.is_file());
                    Ok(())
                },
            )
            .await
            .unwrap();
        assert_eq!(
            out.draft.provenance.as_ref().unwrap().model_sha256.len(),
            64
        );
        assert_eq!(out.draft.model, model);
        assert_eq!(out.media_id, media.id);
        assert_eq!(out.draft.language, "en");
        assert_eq!(
            out.draft.segments.len(),
            out.draft
                .segments
                .iter()
                .map(|s| &s.id)
                .collect::<std::collections::HashSet<_>>()
                .len()
        );
        let text = out
            .draft
            .segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        assert!(text.contains("traffic"), "{model}: {text}");
        assert!(out
            .draft
            .segments
            .iter()
            .all(|s| s.start_ms < s.end_ms && s.end_ms <= out.draft.duration_ms));
        let wav = hound::WavReader::open(&out.playback_path).unwrap();
        assert_eq!((wav.spec().sample_rate, wav.spec().channels), (16000, 1));
        assert_eq!(
            u64::from(wav.duration()) * 1000 / 16000,
            out.draft.duration_ms
        );
        if let Some(path) = previous {
            assert!(!path.exists());
        }
        eprintln!(
            "{model}: {} ms audio, {} segments, {} ms elapsed",
            out.draft.duration_ms,
            out.draft.segments.len(),
            out.draft.elapsed_ms
        );
        previous = Some(out.playback_path);
    }
    service.shutdown().await;
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn cancelling_a_running_worker_reaps_it_and_allows_an_immediate_retry() {
    use std::os::unix::fs::PermissionsExt;
    use tokio::time::{sleep, timeout, Duration};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let name = "ggml-small-q5_1.bin";
    fs::write(root.join(name), b"first weights").unwrap();
    let input = root.join("input.wav");
    let mut audio = hound::WavWriter::create(
        &input,
        hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for i in 0..16000 {
        audio
            .write_sample(if i == 0 { 1_i16 } else { 0_i16 })
            .unwrap();
    }
    audio.finalize().unwrap();
    let script = root.join("whisper-cli");
    fs::write(
        &script,
        r#"#!/bin/sh
set -eu
if [ ! -e "$0.pid" ]; then
    echo "$$" > "$0.pid"
    exec /bin/sleep 30
fi
for prefix do :; done
echo '{"result":{"language":"en"},"transcription":[]}' > "$prefix.json"
"#,
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let scratch = root.join("scratch");
    let service = Transcriber::new(root.into(), script, scratch.clone());
    let media = service.select(&input).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let running = service.run(
        &media.id,
        name,
        |id| {
            tx.send(id).unwrap();
            Ok(())
        },
        |_| panic!("cancelled worker published a result"),
    );
    let cancel = async {
        let id = rx.await.unwrap();
        let marker = root.join("whisper-cli.pid");
        let pid = loop {
            if let Ok(pid) = fs::read_to_string(&marker) {
                if !pid.trim().is_empty() {
                    break pid;
                }
            }
            sleep(Duration::from_millis(10)).await;
        };
        assert!(std::process::Command::new("/bin/kill")
            .args(["-0", pid.trim()])
            .status()
            .unwrap()
            .success());
        service.cancel(&id);
        pid
    };
    let (result, pid) = timeout(Duration::from_secs(8), async {
        tokio::join!(running, cancel)
    })
    .await
    .unwrap();
    assert_eq!(result.err().as_deref(), Some("전사를 취소했습니다."));
    let probe = std::process::Command::new("/bin/kill")
        .env("LC_ALL", "C")
        .args(["-0", pid.trim()])
        .output()
        .unwrap();
    assert!(
        !probe.status.success()
            && String::from_utf8_lossy(&probe.stderr).contains("No such process")
    );
    assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
    let first = service
        .run(&media.id, name, |_| Ok(()), |_| Ok(()))
        .await
        .unwrap();
    fs::write(root.join(name), b"other weights").unwrap();
    let second = service
        .run(&media.id, name, |_| Ok(()), |_| Ok(()))
        .await
        .unwrap();
    let first = first.draft.provenance.unwrap();
    let second = second.draft.provenance.unwrap();
    assert_ne!(first.model_sha256, second.model_sha256);
    assert_eq!(first.worker_sha256, second.worker_sha256);
}
