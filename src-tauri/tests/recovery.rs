#![cfg(target_os = "macos")]
use malimana::transcription::{
    diarization::DiarizationBackend, recovery::RecoveryStore, FileLanguage, FileOptions, Input,
    Transcriber,
};
use std::{cell::RefCell, fs, os::unix::fs::PermissionsExt, path::Path};

fn source(path: &Path, seconds: usize) {
    let mut writer = hound::WavWriter::create(
        path,
        hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for i in 0..seconds * 16000 {
        writer
            .write_sample(if i % 16000 == 0 { 100_i16 } else { 0_i16 })
            .unwrap();
    }
    writer.finalize().unwrap();
}

#[tokio::test]
async fn pause_and_reopen_reject_changed_assets_and_decode_only_uncommitted_audio() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let model = "ggml-small-q5_1.bin";
    fs::write(root.join(model), b"first").unwrap();
    let path = root.join("source.wav");
    source(&path, 320);
    let other = root.join("other.wav");
    source(&other, 1);
    let worker = root.join("whisper-cli");
    fs::write(&worker,r#"#!/bin/sh
set -eu
language=""
while [ "$#" -gt 0 ]; do
    option=$1
    shift
    case "$option" in
        -l) language=$1; shift ;;
        -of) prefix=$1; shift ;;
    esac
done
printf '%s\n' "$language" >> "$0.calls"
printf '{"result":{"language":"%s"},"transcription":[{"offsets":{"from":0,"to":500},"text":"test"}]}' "$language" > "$prefix.json"
"#).unwrap();
    fs::set_permissions(&worker, fs::Permissions::from_mode(0o700)).unwrap();
    let store = RecoveryStore(root.join("progress.sqlite3"));
    let build = || Transcriber::new(root.into(), worker.clone(), root.join("scratch"));
    let service = build();
    let selected = service.select(&path).unwrap();
    let job = RefCell::new(String::new());
    let result = service
        .run_file_with_options(
            Input::Selected(&selected.id),
            FileOptions {
                model,
                recovery: Some((&store, None)),
                diarization_backend: DiarizationBackend::Sherpa,
                input_language: FileLanguage::Korean,
            },
            |id| {
                job.replace(id);
                Ok(())
            },
            |_| panic!("paused result published"),
            |event| {
                if matches!(event, malimana::transcription::FileProgress::Checkpoint(info) if info.next_sample > 0) {
                    service.cancel(&job.borrow());
                }
            },
        )
        .await;
    assert_eq!(result.err().as_deref(), Some("전사를 취소했습니다."));
    let paused = store.status().unwrap().unwrap();
    assert!(paused.next_sample > 0 && paused.next_sample < paused.total_samples);
    assert_eq!(paused.input_language, FileLanguage::Korean);
    drop(service);
    let service = build();
    let renamed = root.join("renamed.wav");
    fs::rename(&path, &renamed).unwrap();
    let resume = |p| {
        service.run_file(
            Input::Reconnect(p),
            model,
            Some((&store, Some(&paused.id))),
            |_| Ok(()),
            |_| Ok(()),
            |_| {},
        )
    };
    assert!(resume(&other).await.is_err());
    fs::write(root.join(model), b"other").unwrap();
    assert!(resume(&renamed).await.is_err());
    fs::write(root.join(model), b"first").unwrap();
    let original_worker = fs::read(&worker).unwrap();
    let mut changed_worker = original_worker.clone();
    changed_worker.extend_from_slice(b"\n# changed worker build\n");
    fs::write(&worker, changed_worker).unwrap();
    assert!(resume(&renamed).await.is_err());
    assert_eq!(
        store.status().unwrap().unwrap().next_sample,
        paused.next_sample
    );
    fs::write(&worker, original_worker).unwrap();
    // Exercise the UI's phase-specific controls even on CI without model weights.
    let control = &service;
    let job_id = &job;
    let at_speakers = |skip| {
        service.run_file(
            Input::Reconnect(&renamed),
            model,
            Some((&store, Some(&paused.id))),
            |id| {
                job.replace(id);
                Ok(())
            },
            |_| Ok(()),
            move |event| {
                if matches!(event, malimana::transcription::FileProgress::Diarizing) {
                    if skip {
                        control.skip_diarization(&job_id.borrow());
                    } else {
                        control.cancel(&job_id.borrow());
                    }
                }
            },
        )
    };
    assert!(at_speakers(false).await.is_err());
    let text_only = at_speakers(true).await.unwrap();
    assert!(matches!(
        text_only.draft.diarization,
        Some(malimana::transcription::diarization::Diarization::Skipped)
    ));
    let output = resume(&renamed).await.unwrap();
    assert!(matches!(
        output.draft.diarization,
        Some(malimana::transcription::diarization::Diarization::Unavailable)
    ));
    assert_eq!(output.draft.segments, text_only.draft.segments);
    assert_eq!(output.draft.id, paused.id);
    assert_eq!(output.draft.source_name, "source.wav");
    assert_eq!(output.draft.language, "ko");
    let provenance = output.draft.provenance.as_ref().unwrap();
    assert_eq!(provenance.input_language, FileLanguage::Korean);
    assert!(provenance.settings.starts_with("-l ko "));
    assert_eq!(output.draft.segments.len(), 2);
    assert_eq!(
        output.draft.segments[1].start_ms,
        u64::from(paused.next_sample) / 16
    );
    let reopened = resume(&renamed).await.unwrap();
    assert_eq!(reopened.draft, output.draft);
    assert_eq!(
        fs::read_to_string(worker.with_extension("calls")).unwrap(),
        "ko\nko\n"
    );
    store.discard(&paused.id).unwrap();
    assert!(store.status().unwrap().is_none());
}
