#![cfg(target_os = "macos")]
use malimana::transcript_store::{Speakers, TranscriptStore};
use malimana::transcription::{
    diarization::{Diarization, DiarizationBackend},
    recovery::RecoveryStore,
    FileLanguage, FileOptions, FileProgress, Input, Transcriber,
};
use std::{cell::RefCell, fs, os::unix::fs::symlink, path::Path};

#[tokio::test]
#[ignore = "requires prepared Cohere and Nemotron workers and models and a public HiKE clip"]
async fn cohere_and_nemotron_resume_play_and_save_the_selected_speakers() {
    let local = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let temp = tempfile::tempdir().unwrap();
    let build = || {
        Transcriber::new(
            local.join("models/whisper"),
            local.join("engine/asr/whisper-cli"),
            temp.path().join("scratch"),
        )
    };
    let source = local.join("asr/ko-next/hike-seq-1.wav");
    let store = RecoveryStore(temp.path().join("progress.sqlite3"));
    let model = "cohere-transcribe-2-q8_0.gguf";
    let service = build();
    assert!(service
        .diarization_backends()
        .contains(&DiarizationBackend::Nemotron));
    let media = service.select(&source).unwrap();
    let job = RefCell::new(String::new());
    let stopped = service
        .run_file_with_options(
            Input::Selected(&media.id),
            FileOptions {
                model,
                recovery: Some((&store, None)),
                diarization_backend: DiarizationBackend::Nemotron,
                input_language: FileLanguage::Auto,
            },
            |id| {
                job.replace(id);
                Ok(())
            },
            |_| panic!("paused work published playback"),
            |event| {
                if matches!(event, FileProgress::Checkpoint(info) if info.next_sample > 0) {
                    service.cancel(&job.borrow());
                }
            },
        )
        .await;
    assert_eq!(stopped.err().as_deref(), Some("전사를 취소했습니다."));
    let progress = store.status().unwrap().unwrap();
    assert_eq!(progress.diarization_backend, DiarizationBackend::Nemotron);
    assert_eq!(progress.next_sample, progress.total_samples);
    drop(service);

    let service = build();
    let result = service
        .run_file_with_options(
            Input::Reconnect(&source),
            FileOptions {
                model,
                recovery: Some((&store, Some(&progress.id))),
                diarization_backend: DiarizationBackend::Sherpa,
                input_language: FileLanguage::Auto,
            },
            |_| Ok(()),
            |wav| {
                assert!(wav.is_file());
                Ok(())
            },
            |_| {},
        )
        .await
        .unwrap();
    let draft = result.draft;
    assert_eq!(draft.id, progress.id);
    let Some(Diarization::Complete {
        profile, speakers, ..
    }) = &draft.diarization
    else {
        panic!("resumed Nemotron speaker assignment was not completed")
    };
    assert!(profile.contains("NeMo-Speech.cpp v0.3.1"));
    assert_eq!(speakers.names.len(), 3);
    let mut playback = hound::WavReader::open(&result.playback_path).unwrap();
    assert_eq!(playback.spec().sample_rate, 16_000);
    for (phrase, from, to, speaker) in [
        ("404", 7750, 17_658, "화자 2"),
        ("smaller tasks", 17_658, 22_818, "화자 3"),
    ] {
        let segment = draft
            .segments
            .iter()
            .find(|s| s.text.contains(phrase))
            .unwrap();
        assert!(from <= segment.start_ms && segment.start_ms < segment.end_ms);
        assert!(segment.end_ms <= to);
        assert_eq!(speakers.names[&speakers.assignments[&segment.id]], speaker);
        playback.seek((segment.start_ms * 16) as u32).unwrap();
        assert!(playback
            .samples::<i16>()
            .take(((segment.end_ms - segment.start_ms) * 16) as usize)
            .any(|sample| sample.unwrap() != 0));
    }
    let mut renamed = speakers.clone();
    let speaker_id = renamed.assignments.values().next().unwrap();
    renamed.names.insert(speaker_id.clone(), "검증 화자".into());
    let edits = std::iter::once((draft.segments[0].id.clone(), "교정된 원문".into())).collect();
    let db = temp.path().join("transcripts.sqlite3");
    TranscriptStore::new(db.clone())
        .save_with_speakers(&draft, &edits, Some(&renamed), None)
        .unwrap();
    let opened = TranscriptStore::new(db).open(&draft.id).unwrap();
    assert_eq!(opened.draft, draft);
    assert_eq!(opened.speakers, renamed);
    assert_eq!(opened.edits, edits);
    let linked = service
        .link(&source, &draft.audio_sha256, |_| Ok(()), |_| Ok(()))
        .await
        .unwrap();
    assert!(linked.playback_path.is_file());
    service.shutdown().await;
    assert!(!linked.playback_path.exists());
}

#[tokio::test]
#[ignore = "requires the prepared Mac ASR and diarization workers and a public Korean clip"]
async fn silence_padding_keeps_the_short_recording_cluster_threshold() {
    let local = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let tmp = tempfile::tempdir().unwrap();
    let padded = tmp.path().join("padded.wav");
    let mut clip = hound::WavReader::open(local.join("asr/ko-next/ko-00002_003-high.wav")).unwrap();
    let spec = clip.spec();
    let samples = clip.duration();
    assert_eq!(spec.channels, 1);
    assert_eq!(spec.sample_rate, 16000);
    assert!(samples < spec.sample_rate * 120);
    let mut output = hound::WavWriter::create(&padded, spec).unwrap();
    for sample in clip.samples::<i16>() {
        output.write_sample(sample.unwrap()).unwrap();
    }
    for _ in samples..spec.sample_rate * 600 {
        output.write_sample(0i16).unwrap();
    }
    output.finalize().unwrap();

    let service = Transcriber::new(
        local.join("models/whisper"),
        local.join("engine/asr/whisper-cli"),
        tmp.path().join("scratch"),
    );
    let media = service.select(&padded).unwrap();
    let result = service
        .run(&media.id, "ggml-small-q5_1.bin", |_| Ok(()), |_| Ok(()))
        .await
        .unwrap();
    let Some(Diarization::Complete {
        profile, speakers, ..
    }) = result.draft.diarization
    else {
        panic!("speaker assignment did not complete");
    };
    assert_eq!(result.draft.duration_ms, 600_000);
    assert!(profile.contains("cluster threshold 0.65"));
    assert_eq!(speakers.names.len(), 2);
}

#[tokio::test]
#[ignore = "requires prepared macOS Small, diarization pack and public Korean conversation clip"]
async fn resumed_asr_labels_the_entire_meeting_once_and_preserves_the_automatic_baseline() {
    let local = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let tmp = tempfile::tempdir().unwrap();
    let models = tmp.path().join("models");
    fs::create_dir(&models).unwrap();
    symlink(
        local.join("models/whisper").canonicalize().unwrap(),
        models.join("whisper"),
    )
    .unwrap();
    let pack = models.join("diarization");
    symlink(
        local.join("models/diarization").canonicalize().unwrap(),
        &pack,
    )
    .unwrap();
    let service = Transcriber::new(
        models.join("whisper"),
        local.join("engine/asr/whisper-cli"),
        tmp.path().join("scratch"),
    );
    let progress = RecoveryStore(tmp.path().join("progress.db"));
    let sound = local.join("asr/ko-next/ko-00005_002-low.wav");
    let media = service.select(&sound).unwrap();
    let job = RefCell::new(String::new());
    let model = "ggml-small-q5_1.bin";
    let stopped = service
        .run_file(
            Input::Selected(&media.id),
            model,
            Some((&progress, None)),
            |id| {
                job.replace(id);
                Ok(())
            },
            |_| panic!("cancelled job published audio"),
            |event| {
                if matches!(event, FileProgress::Diarizing) {
                    service.cancel(&job.borrow())
                }
            },
        )
        .await;
    assert!(stopped.is_err());
    let info = progress.status().unwrap().unwrap();
    assert_eq!(info.total_samples, info.next_sample);
    let resume = || {
        service.run_file(
            Input::Reconnect(&sound),
            model,
            Some((&progress, Some(&info.id))),
            |_| Ok(()),
            |_| Ok(()),
            |_| {},
        )
    };
    let skipped = service
        .run_file(
            Input::Reconnect(&sound),
            model,
            Some((&progress, Some(&info.id))),
            |id| {
                job.replace(id);
                Ok(())
            },
            |_| Ok(()),
            |event| {
                if matches!(event, FileProgress::Diarizing) {
                    service.skip_diarization(&job.borrow())
                }
            },
        )
        .await
        .unwrap()
        .draft;
    assert_eq!(skipped.diarization, Some(Diarization::Skipped));
    assert!(!skipped.segments.is_empty());
    fs::remove_file(&pack).unwrap();
    assert_eq!(
        resume().await.unwrap().draft.diarization,
        Some(Diarization::Unavailable)
    );
    fs::create_dir(&pack).unwrap();
    for name in ["segmentation.onnx", "embedding.onnx"] {
        fs::write(pack.join(name), b"corrupt").unwrap();
    }
    assert!(matches!(
        resume().await.unwrap().draft.diarization,
        Some(Diarization::Failed { .. })
    ));
    fs::remove_dir_all(&pack).unwrap();
    symlink(
        local.join("models/diarization").canonicalize().unwrap(),
        &pack,
    )
    .unwrap();
    let draft = resume().await.unwrap().draft;
    assert_eq!(skipped.segments, draft.segments);
    let Some(Diarization::Complete { speakers, .. }) = &draft.diarization else {
        panic!("missing speaker result")
    };
    assert!(speakers.names.len() >= 2 && !speakers.assignments.is_empty());
    // Only remove this test's symlink. A completed checkpoint must retain its speaker IDs without models.
    fs::remove_file(&pack).unwrap();
    assert_eq!(resume().await.unwrap().draft, draft);
    let store = TranscriptStore::new(tmp.path().join("saved.db"));
    let saved = store.save(&draft, &Default::default(), None).unwrap();
    assert_eq!(&saved.speakers, speakers);
    let cleared = store
        .save_with_speakers(
            &draft,
            &Default::default(),
            Some(&Speakers::default()),
            Some(1),
        )
        .unwrap();
    assert!(cleared.speakers.assignments.is_empty());
    assert_eq!(&store.revision(&draft.id, 1).unwrap().speakers, speakers);
    assert_eq!(cleared.draft.diarization, draft.diarization);
    progress.discard(&info.id).unwrap();
    store.delete(&draft.id, 2).unwrap();
}
