use super::*;
use crate::openai::{OpenAi, Settings, FILE_MODEL};
use axum::{body::to_bytes, extract::Request, routing::post, Json, Router};
use serde_json::json;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{net::TcpListener, sync::Notify, time::timeout};

#[tokio::test]
async fn openai_resumes_only_uncommitted_audio_and_keeps_source_timestamps() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let path = root.join("public.wav");
    let mut wav = hound::WavWriter::create(
        &path,
        hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for _ in 0..18 * 16000 {
        wav.write_sample(100_i16).unwrap();
    }
    wav.finalize().unwrap();

    let requests = Arc::new(AtomicUsize::new(0));
    let uploading = Arc::new(Notify::new());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().route(
        "/audio/transcriptions",
        post({
            let requests = requests.clone();
            let uploading = uploading.clone();
            move |request: Request| async move {
                assert_eq!(request.headers()["authorization"], "Bearer mock-key");
                let body = to_bytes(request.into_body(), 512_000).await.unwrap();
                let multipart = String::from_utf8_lossy(&body);
                assert!(multipart.contains(FILE_MODEL));
                assert!(multipart.contains("name=\"languages[]\"\r\n\r\nko"));
                assert!(multipart.contains("filename=\"audio.wav\""));
                assert!(body.windows(4).any(|bytes| bytes == b"RIFF"));
                let request = requests.fetch_add(1, Ordering::SeqCst);
                if request == 1 {
                    uploading.notify_one();
                    std::future::pending::<()>().await;
                }
                Json(json!({
                    "text": if request == 0 { "first" } else { "last" },
                    "languages": [{ "code": "ko" }]
                }))
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let service = |enabled| {
        Transcriber::new(
            root.join("whisper"),
            root.join("whisper-cli"),
            root.join("scratch"),
        )
        .with_openai(OpenAi::test_server(
            url.clone(),
            Settings {
                file_transcription: enabled,
                ..Settings::default()
            },
        ))
    };
    let active = service(true);
    let selected = active.select(&path).unwrap();
    let store = RecoveryStore(root.join("progress.sqlite3"));
    let (started, job) = tokio::sync::oneshot::channel();
    let running = active.run_file_with_options(
        Input::Selected(&selected.id),
        FileOptions {
            model: FILE_MODEL,
            recovery: Some((&store, None)),
            diarization_backend: DiarizationBackend::Sherpa,
            input_language: FileLanguage::Korean,
        },
        |id| {
            started.send(id).unwrap();
            Ok(())
        },
        |_| panic!("a canceled upload published playback"),
        |_| {},
    );
    let cancel = async {
        let id = job.await.unwrap();
        uploading.notified().await;
        active.cancel(&id);
    };
    let (stopped, ()) = timeout(Duration::from_secs(10), async {
        tokio::join!(running, cancel)
    })
    .await
    .unwrap();
    assert_eq!(stopped.err().as_deref(), Some(CANCELLED));

    let checkpoint = store.status().unwrap().unwrap();
    assert_eq!(checkpoint.provider, FileProvider::OpenAi);
    assert_eq!(checkpoint.model, FILE_MODEL);
    assert!(checkpoint.next_sample > 0 && checkpoint.next_sample < checkpoint.total_samples);
    assert_eq!(requests.load(Ordering::SeqCst), 2);

    let inactive = service(false);
    assert!(reopen(&inactive, &path, &store, &checkpoint.id)
        .await
        .err()
        .unwrap()
        .contains("OpenAI"));
    let finished = reopen(&active, &path, &store, &checkpoint.id)
        .await
        .unwrap();
    assert_eq!(finished.draft.id, checkpoint.id);
    assert_eq!(finished.draft.model, FILE_MODEL);
    assert_eq!(finished.draft.language, "ko");
    let [first, last] = finished.draft.segments.as_slice() else {
        panic!("expected one transcript segment per audio slice");
    };
    assert_eq!((first.start_ms, first.text.as_str()), (0, "first"));
    assert_eq!((last.end_ms, last.text.as_str()), (18_000, "last"));
    assert_eq!(first.end_ms, u64::from(checkpoint.next_sample) / 16);
    assert_eq!(first.end_ms, last.start_ms);
    let reopened = reopen(&inactive, &path, &store, &checkpoint.id)
        .await
        .unwrap();
    assert_eq!(reopened.draft, finished.draft);
    assert_eq!(requests.load(Ordering::SeqCst), 3);
    server.abort();
}

async fn reopen(
    service: &Transcriber,
    path: &Path,
    store: &RecoveryStore,
    checkpoint: &str,
) -> Result<Transcript, String> {
    service
        .run_file(
            Input::Reconnect(path),
            "ggml-small-q5_1.bin",
            Some((store, Some(checkpoint))),
            |_| Ok(()),
            |wav| {
                assert_eq!(hound::WavReader::open(wav).unwrap().duration(), 288_000);
                Ok(())
            },
            |_| {},
        )
        .await
}
