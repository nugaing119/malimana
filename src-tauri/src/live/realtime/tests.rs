use super::*;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_tungstenite::{accept_hdr_async, tungstenite::handshake::server};

#[cfg(unix)]
#[tokio::test]
async fn apple_finish_keeps_finals_queued_behind_a_slow_consumer() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let worker = dir.path().join("apple-speech-live");
    std::fs::write(
        &worker,
        r#"#!/bin/sh
printf '%s\n' '{"kind":"ready","language":"en"}'
cat >/dev/null
printf '%s\n' '{"kind":"final","text":"First.","endMs":200}'
printf '%s\n' '{"kind":"final","text":"Second.","endMs":400}'
printf '%s\n' '{"kind":"finished"}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o700)).unwrap();
    let connection = super::super::apple::Connection::open(&worker, "en")
        .await
        .unwrap();
    let (input, frames) = mpsc::channel(1);
    drop(input);
    let (finals, mut captions) = mpsc::channel::<Caption>(1);
    let emit: SendEvent = Arc::new(|_| true);
    let sequence = AtomicU64::new(0);
    let delivery = async {
        tokio::time::sleep(Duration::from_secs(9)).await;
        assert_eq!(captions.recv().await.unwrap().original, "First.");
        assert_eq!(captions.recv().await.unwrap().original, "Second.");
    };
    let (written, ()) = timeout(Duration::from_secs(12), async {
        tokio::join!(
            connection.run(
                frames,
                Output {
                    input: AudioInput::System,
                    next_sequence: &sequence,
                    finals,
                    emit: &emit,
                    source_is_korean: false,
                }
            ),
            delivery
        )
    })
    .await
    .unwrap();
    written.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn apple_revises_one_open_caption_and_saves_only_the_final_sentence() {
    use super::super::{
        realtime_subtitles, CaptionWriter, LiveDirection, LiveEngine, LiveHistory, Recording,
    };
    use crate::AppCore;
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let helper = dir.path().join("apple-speech-live");
    std::fs::write(
        &helper,
        r#"#!/bin/sh
test "$1" = ko || exit 31
printf '%s\n' '{"kind":"ready"}'
printf '%s\n' '{"kind":"preview","text":"다음 주 금요일에","endMs":200}'
printf '%s\n' '{"kind":"preview","text":"다음 주 목요일에","endMs":400}'
cat >/dev/null
printf '%s\n' '{"kind":"final","text":"다음 주 목요일에 만나요.","endMs":600}'
printf '%s\n' '{"kind":"preview","text":"오래된 초안","endMs":400}'
printf '%s\n' '{"kind":"finished"}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
    let history = LiveHistory::new(dir.path().join("captions.sqlite3"));
    let direction = LiveDirection::KoreanOnly;
    let recording = Recording::begin(
        &history,
        CaptureSource::System,
        direction,
        Some(LiveEngine::AppleSpeech),
        None,
    )
    .await
    .unwrap();
    let (audio, mut incoming) = mpsc::channel(4);
    let (events, mut seen) = mpsc::unbounded_channel();
    let emit: SendEvent = Arc::new(move |event| events.send(event).is_ok());
    let connection = Connections::open_apple(CaptureSource::System, &helper, "ko")
        .await
        .unwrap();
    let core = AppCore::new(None);
    let sequence = AtomicU64::new(0);
    let overflow = AtomicBool::new(false);
    let draining = AtomicBool::new(false);
    let app = realtime_subtitles(
        connection,
        &mut incoming,
        &overflow,
        &draining,
        &sequence,
        CaptionWriter::new(&core, direction, None, Some(&recording), &emit),
    );
    let playback = async {
        audio
            .send(AudioPacket {
                input: AudioInput::System,
                pcm: vec![0.1; 320],
                received: Instant::now(),
            })
            .await
            .unwrap();
        for expected in ["다음 주 금요일에", "다음 주 목요일에"] {
            assert!(
                matches!(seen.recv().await.unwrap(), SubtitleEvent::Preview {
                input: AudioInput::System, sequence: 1, text, ..
            } if text == expected)
            );
        }
        drop(audio);
        assert!(
            matches!(seen.recv().await.unwrap(), SubtitleEvent::Original {
            input: AudioInput::System, sequence: 1, text, ..
        } if text == "다음 주 목요일에 만나요.")
        );
    };
    let (result, ()) = timeout(Duration::from_secs(5), async {
        tokio::join!(app, playback)
    })
    .await
    .unwrap();
    result.unwrap();
    assert!(seen.try_recv().is_err());
    recording.finish(false).await.unwrap();
    let summary = serde_json::to_value(&history.list(None).unwrap()[0]).unwrap();
    assert_eq!(summary["engine"], "apple_speech");
    let saved =
        serde_json::to_value(history.open(summary["id"].as_str().unwrap()).unwrap()).unwrap();
    let rows = saved["captions"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["original"], "다음 주 목요일에 만나요.");
}

#[tokio::test]
async fn delayed_delta_keeps_its_original_row_and_wrong_script_has_no_preview() {
    let started = Instant::now() - Duration::from_secs(4);
    let mut interpretation = Interpretation {
        started: Some(started),
        ..Default::default()
    };
    let (sender, mut events) = mpsc::unbounded_channel();
    let emit: SendEvent = Arc::new(move |event| sender.send(event).is_ok());
    let (finals, mut captions) = mpsc::channel(4);
    let output = Output {
        input: AudioInput::System,
        next_sequence: &AtomicU64::new(0),
        finals,
        emit: &emit,
        source_is_korean: false,
    };
    interpretation.receive(
        ServerEvent::Source {
            delta: "First.".into(),
            elapsed_ms: Some(200),
        },
        &output,
    );
    interpretation.span.as_mut().unwrap().last_delta = started;
    interpretation.advance(&output).await.unwrap();
    interpretation.receive(
        ServerEvent::Source {
            delta: "Second.".into(),
            elapsed_ms: Some(2400),
        },
        &output,
    );
    interpretation.receive(
        ServerEvent::Translation {
            delta: "첫 번째.".into(),
            elapsed_ms: Some(200),
        },
        &output,
    );
    interpretation.receive(
        ServerEvent::Translation {
            delta: "今日は".into(),
            elapsed_ms: Some(2400),
        },
        &output,
    );
    interpretation.publish(&output).await.unwrap();
    assert!(matches!(
        events.try_recv().unwrap(),
        SubtitleEvent::Preview { sequence: 1, .. }
    ));
    assert!(matches!(
        events.try_recv().unwrap(),
        SubtitleEvent::Preview { sequence: 2, .. }
    ));
    assert!(
        matches!(events.try_recv().unwrap(), SubtitleEvent::Preview { sequence: 1, translation: Some(text), .. } if text == "첫 번째.")
    );
    assert!(matches!(
        events.try_recv().unwrap(),
        SubtitleEvent::Preview {
            sequence: 2,
            translation: None,
            ..
        }
    ));
    let first = captions.try_recv().unwrap();
    assert_eq!(
        (first.original.as_str(), first.translation.as_deref()),
        ("First.", Some("첫 번째."))
    );
    assert_eq!(captions.try_recv().unwrap().original, "Second.");
}

#[tokio::test]
async fn transcription_stream_sends_pcm_and_finalizes_the_committed_item() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!(
        "ws://{}/v1/realtime?intent=transcription",
        listener.local_addr().unwrap()
    );
    let fixture = async {
        let (stream, _) = listener.accept().await.unwrap();
        let mut server = accept_hdr_async(
            stream,
            |request: &server::Request, response: server::Response| {
                assert_eq!(request.uri().query(), Some("intent=transcription"));
                assert_eq!(request.headers()["authorization"], "Bearer fixture-key");
                Ok(response)
            },
        )
        .await
        .unwrap();

        let update = next(&mut server).await;
        assert_eq!(update["type"], "session.update");
        assert_eq!(update["session"]["type"], "transcription");
        let input = &update["session"]["audio"]["input"];
        assert_eq!(input["format"], json!({"type": "audio/pcm", "rate": 24000}));
        assert_eq!(input["transcription"]["model"], "gpt-live-transcribe");
        assert_eq!(input["transcription"]["languages"], json!(["en"]));
        assert!(input["turn_detection"].is_null());
        send(&mut server, json!({"type": "session.updated"})).await;

        let append = next(&mut server).await;
        assert_eq!(append["type"], "input_audio_buffer.append");
        let audio = STANDARD.decode(append["audio"].as_str().unwrap()).unwrap();
        assert_eq!(audio.len(), 9_600);
        assert_eq!(&audio[100..104], &[0, 16, 0, 16]);
        assert_eq!(next(&mut server).await["type"], "input_audio_buffer.commit");
        send(
            &mut server,
            json!({
                "type": "conversation.item.input_audio_transcription.delta",
                "item_id": "item_from_system", "delta": "Good"
            }),
        )
        .await;
        send(
            &mut server,
            json!({
                "type": "conversation.item.input_audio_transcription.completed",
                "item_id": "item_from_system", "transcript": "Good morning."
            }),
        )
        .await;
        send(
            &mut server,
            json!({
                "type": "input_audio_buffer.committed", "item_id": "item_from_system"
            }),
        )
        .await;
        assert!(matches!(server.next().await, Some(Ok(Message::Close(_)))));
    };

    let client = async {
        let connection = Connection::open(&endpoint, Mode::Transcription("en"), "fixture-key")
            .await
            .unwrap();
        let (input, frames) = mpsc::channel(4);
        let received = Instant::now();
        input
            .send(AudioPacket {
                input: AudioInput::System,
                pcm: vec![0.125; 3200],
                received,
            })
            .await
            .unwrap();
        drop(input);
        let (emit, mut events) = mpsc::unbounded_channel();
        let previews: SendEvent = Arc::new(move |event| emit.send(event).is_ok());
        let (out, mut captions) = mpsc::channel(4);
        let sequence = AtomicU64::new(7);
        connection
            .run(AudioInput::System, frames, &sequence, out, &previews)
            .await
            .unwrap();
        assert!(matches!(
            events.try_recv().unwrap(),
            SubtitleEvent::Preview { input: AudioInput::System, sequence: 8, text, .. } if text == "Good"
        ));
        let caption = captions.try_recv().unwrap();
        assert_eq!(
            (caption.input, caption.sequence, caption.original.as_str()),
            (AudioInput::System, 8, "Good morning.")
        );
        assert_eq!(caption.end, received);
        assert!(caption.translation.is_none());
    };
    timeout(Duration::from_secs(5), async {
        tokio::join!(client, fixture);
    })
    .await
    .unwrap();
}

async fn next(socket: &mut WebSocketStream<TcpStream>) -> Value {
    let message = socket.next().await.unwrap().unwrap();
    serde_json::from_str(message.to_text().unwrap()).unwrap()
}

async fn send(socket: &mut WebSocketStream<TcpStream>, value: Value) {
    socket
        .send(Message::Text(value.to_string().into()))
        .await
        .unwrap();
}

#[tokio::test]
async fn realtime_translation_keeps_the_input_identity_and_drains_tail_into_history() {
    use super::super::{realtime_subtitles, CaptionWriter, LiveDirection, LiveHistory, Recording};
    use crate::AppCore;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!(
        "ws://{}/v1/realtime/translations?model=gpt-realtime-translate",
        listener.local_addr().unwrap()
    );
    let serve = |stream| async move {
        let mut server = accept_hdr_async(
            stream,
            |request: &server::Request, response: server::Response| {
                assert_eq!(
                    request.uri().path_and_query().unwrap().as_str(),
                    "/v1/realtime/translations?model=gpt-realtime-translate"
                );
                Ok(response)
            },
        )
        .await
        .unwrap();
        let update = next(&mut server).await;
        assert_eq!(
            update,
            json!({
                "type": "session.update",
                "session": {"audio": {
                    "input": {"transcription": {"model": "gpt-realtime-whisper"}},
                    "output": {"language": "ko"}
                }}
            })
        );
        send(&mut server, json!({"type": "session.updated"})).await;
        let append = next(&mut server).await;
        assert_eq!(append["type"], "session.input_audio_buffer.append");
        let audio = STANDARD.decode(append["audio"].as_str().unwrap()).unwrap();
        assert_eq!(audio.len(), 9_600);
        let sample = i16::from_le_bytes([audio[100], audio[101]]);
        let (original, translation) = match sample {
            4096 => (Some("Good morning."), "좋은 아침입니다."),
            -4096 => (None, "오늘의 소식입니다."),
            other => panic!("unexpected audio sample {other}"),
        };
        assert_eq!(next(&mut server).await["type"], "session.close");
        send(
            &mut server,
            json!({
                "type": "session.output_transcript.delta",
                "delta": translation,
                "elapsed_ms": 200
            }),
        )
        .await;
        if let Some(original) = original {
            send(
                &mut server,
                json!({
                    "type": "session.input_transcript.delta",
                    "delta": original,
                    "elapsed_ms": 200
                }),
            )
            .await;
        }
        send(&mut server, json!({"type": "session.closed"})).await;
        assert!(matches!(server.next().await, Some(Ok(Message::Close(_)))));
    };
    let fixture = async {
        let (left, _) = listener.accept().await.unwrap();
        let (right, _) = listener.accept().await.unwrap();
        tokio::join!(serve(left), serve(right));
    };

    let client = async {
        let core = AppCore::new(None);
        let direction = LiveDirection::EnglishToKorean;
        let store = tempfile::tempdir().unwrap();
        let history = LiveHistory::new(store.path().join("captions.sqlite3"));
        let recording = Recording::begin(&history, CaptureSource::Both, direction, None, None)
            .await
            .unwrap();
        let sequence = AtomicU64::new(0);
        let overrun = AtomicBool::new(false);
        let (events, mut observed) = mpsc::unbounded_channel();
        let emit: SendEvent = Arc::new(move |event| events.send(event).is_ok());
        let connections = Connections::open_at(
            CaptureSource::Both,
            Mode::Translation("ko"),
            "fixture-key",
            &endpoint,
        )
        .await
        .unwrap();
        let (feed, mut audio) = mpsc::channel(4);
        for (input, sample) in [
            (AudioInput::Microphone, 0.125),
            (AudioInput::System, -0.125),
        ] {
            feed.send(AudioPacket {
                input,
                pcm: vec![sample; 3200],
                received: Instant::now(),
            })
            .await
            .unwrap();
        }
        drop(feed);
        let writer = CaptionWriter::new(&core, direction, None, Some(&recording), &emit);
        realtime_subtitles(
            connections,
            &mut audio,
            &overrun,
            &AtomicBool::new(false),
            &sequence,
            writer,
        )
        .await
        .unwrap();
        recording.finish(false).await.unwrap();

        let final_events: Vec<_> = std::iter::from_fn(|| observed.try_recv().ok())
            .filter(|event| {
                matches!(
                    event,
                    SubtitleEvent::Original { .. } | SubtitleEvent::Translation { .. }
                )
            })
            .collect();
        assert_eq!(final_events.len(), 4);
        let mut saved_sequences = Vec::new();
        for pair in final_events.chunks_exact(2) {
            let [SubtitleEvent::Original {
                input,
                sequence,
                text: original,
                ..
            }, SubtitleEvent::Translation {
                sequence: translated_sequence,
                text: translation,
                ..
            }] = pair
            else {
                panic!("expected original before translation: {pair:?}");
            };
            assert_eq!(sequence, translated_sequence);
            saved_sequences.push(*sequence);
            let (expected_original, expected_translation) = match input {
                AudioInput::Microphone => ("Good morning.", "좋은 아침입니다."),
                AudioInput::System => ("", "오늘의 소식입니다."),
            };
            assert_eq!(original, expected_original);
            assert_eq!(translation, expected_translation);
        }
        assert_ne!(saved_sequences[0], saved_sequences[1]);

        let session = serde_json::to_value(&history.list(None).unwrap()[0]).unwrap();
        let saved =
            serde_json::to_value(history.open(session["id"].as_str().unwrap()).unwrap()).unwrap();
        let captions = saved["captions"].as_array().unwrap();
        assert_eq!(captions.len(), 2);
        let microphone = captions
            .iter()
            .find(|row| row["input"] == "microphone")
            .unwrap();
        assert_eq!(microphone["original"], "Good morning.");
        assert_eq!(microphone["translation"], "좋은 아침입니다.");
        let system = captions
            .iter()
            .find(|row| row["input"] == "system")
            .unwrap();
        assert_eq!(system["original"], "");
        assert_eq!(system["translation"], "오늘의 소식입니다.");
        assert_eq!(saved["incomplete"], false);
    };
    timeout(Duration::from_secs(5), async {
        tokio::join!(client, fixture);
    })
    .await
    .unwrap();
}

#[test]
fn caption_accuracy_preview_keeps_original_when_an_explicit_statement_is_reversed() {
    let (finals, _) = mpsc::channel(1);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let emit: SendEvent = Arc::new(move |event| tx.send(event).is_ok());
    let output = Output {
        input: AudioInput::System,
        next_sequence: &AtomicU64::new(0),
        finals,
        emit: &emit,
        source_is_korean: true,
    };
    output.preview(7, "승인하지 않았습니다.", Some("We approved it."));
    assert!(
        matches!(rx.try_recv().unwrap(), SubtitleEvent::Preview{sequence:7,text,translation:None,..} if text=="승인하지 않았습니다.")
    );
    output.preview(7, "승인하지 않았습니다.", Some("We did not approve it."));
    assert!(
        matches!(rx.try_recv().unwrap(), SubtitleEvent::Preview{sequence:7,translation:Some(v),..} if v=="We did not approve it.")
    );
}
