// Only replace the audio device in this test executable. The session, recorder,
// ASR protocol and library all run through their normal entry points.
#![cfg(target_os = "macos")]

use malimana::{
    live::{
        CaptureSource, LiveDirection, LiveEngine, LiveHistory, LiveTranslation, SubtitleEvent,
        WhisperTranslator,
    },
    transcript_store::TranscriptStore,
    AppCore,
};
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::{mpsc, Semaphore};

static INPUT: AtomicU64 = AtomicU64::new(0);
static OPENS: AtomicU64 = AtomicU64::new(0);
extern "C" {
    fn malimana_live_samples(token: u64, source: i32, samples: *const f32, count: usize);
    fn malimana_live_status(token: u64, status: i32);
    fn malimana_live_stopped(token: u64, status: i32);
}
#[no_mangle]
extern "C" fn malimana_audio_start(token: u64, _source: i32) {
    INPUT.store(token, Ordering::SeqCst);
    OPENS.fetch_add(1, Ordering::SeqCst);
    tokio::spawn(async move { unsafe { malimana_live_status(token, 0) } });
}
#[no_mangle]
extern "C" fn malimana_audio_stop(token: u64) {
    let _ = INPUT.compare_exchange(token, 0, Ordering::SeqCst, Ordering::SeqCst);
    tokio::spawn(async move { unsafe { malimana_live_stopped(token, 0) } });
}
#[no_mangle]
extern "C" fn malimana_microphone_blocked() -> bool {
    false
}

async fn until(events: &mut mpsc::UnboundedReceiver<SubtitleEvent>, kind: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(35), async {
        loop {
            let value =
                serde_json::to_value(events.recv().await.expect("event channel closed")).unwrap();
            assert_ne!(value["kind"], "failed", "{value}");
            if value["kind"] == kind {
                return value;
            }
            assert_ne!(value["kind"], "stopped", "session stopped before {kind}");
        }
    })
    .await
    .expect("caption lifecycle timed out")
}

async fn feed(token: u64, samples: &[f32]) {
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    for block in samples.chunks(320) {
        tick.tick().await;
        unsafe { malimana_live_samples(token, 2, block.as_ptr(), block.len()) };
    }
}

fn trial_direction() -> LiveDirection {
    match std::env::var("MALIMANA_SOAK_DIRECTION").as_deref() {
        Err(_) | Ok("ko-ko") => LiveDirection::KoreanOnly,
        Ok("en-ko") => LiveDirection::EnglishToKorean,
        Ok("ko-en") => LiveDirection::KoreanToEnglish,
        Ok(other) => panic!("unknown test direction {other}"),
    }
}

#[tokio::test]
async fn saving_during_system_pause_then_resuming_keeps_one_ordered_session() {
    let tmp = tempfile::tempdir().unwrap();
    let history = LiveHistory::new(tmp.path().join("live.sqlite3"));
    let library = TranscriptStore::new(tmp.path().join("library.sqlite3"));
    let public = std::env::var_os("MALIMANA_SLEEP_TEST_WAV");
    let (worker, weights, engine, direction, audio) = if let Some(path) = &public {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
        let mut wav = hound::WavReader::open(path).unwrap();
        assert_eq!((wav.spec().sample_rate, wav.spec().channels), (16000, 1));
        let audio: Vec<f32> = wav
            .samples::<i16>()
            .take(32 * 16000)
            .map(|s| s.unwrap() as f32 / 32768.)
            .collect();
        assert_eq!(audio.len(), 32 * 16000);
        (
            assets.join("engine/asr/whisper-live"),
            assets.join("models/whisper/ggml-small-q5_1.bin"),
            LiveEngine::WhisperTurboFp16,
            trial_direction(),
            audio,
        )
    } else {
        let worker = tmp.path().join("whisper-live");
        fs::write(
            &worker,
            r#"#!/usr/bin/env python3
import struct,sys
i,o=sys.stdin.buffer,sys.stdout.buffer
o.write(b'MLW3'); o.flush()
while header:=i.read(12):
    size,_,_=struct.unpack('<III',header)
    i.read(size*2)
    text='음성 입력을 확인합니다.'.encode()
    o.write(struct.pack('<I',len(text))+text); o.flush()
"#,
        )
        .unwrap();
        fs::set_permissions(&worker, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(tmp.path().join("ggml-silero-v6.2.0.bin"), []).unwrap();
        let weights = tmp.path().join("small.bin");
        fs::write(&weights, [1]).unwrap();
        let mut phrase = vec![0.2; 6400];
        phrase.resize(22400, 0.0);
        (
            worker,
            weights,
            LiveEngine::WhisperSmall,
            LiveDirection::KoreanOnly,
            phrase.repeat(2),
        )
    };
    let service = Arc::new(LiveTranslation::new(worker, weights, history.clone()));
    let (tx, mut events) = mpsc::unbounded_channel();
    let token = service
        .start_archiving(
            Arc::new(AppCore::new(None)),
            CaptureSource::System,
            direction,
            Some(engine),
            WhisperTranslator::Apple,
            None,
            true,
            Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap(),
            Some(malimana::live::AutoArchive::new(
                library.clone(),
                Default::default(),
            )),
            Some(tmp.path().to_owned()),
            move |event| tx.send(event).is_ok(),
        )
        .unwrap();
    let started = until(&mut events, "session_started").await;
    let id = started["id"].as_str().unwrap();
    until(&mut events, "capturing").await;
    let previous_input = INPUT.load(Ordering::SeqCst);
    let (first, second) = audio.split_at(audio.len() / 2);
    feed(previous_input, first).await;
    if public.is_none() {
        // A loud block followed by silence must be visible before the ASR final.
        let signal =
            tokio::time::timeout(Duration::from_secs(1), until(&mut events, "input_level"))
                .await
                .expect("no level event");
        assert_eq!(signal["input"], "system");
        assert!(signal["level"].as_u64().unwrap() > 0);
        loop {
            let next = until(&mut events, "input_level").await;
            if next["level"] == 0 {
                break;
            }
        }
    }
    until(
        &mut events,
        if matches!(direction, LiveDirection::KoreanOnly) {
            "original"
        } else {
            "translation"
        },
    )
    .await;
    if public.is_none() {
        // Cross the old periodic deadline while the session is still active.
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(181)).await;
        tokio::time::resume();
        let early = tokio::time::timeout(Duration::from_millis(500), async {
            while let Some(event) = events.recv().await {
                if matches!(
                    event,
                    SubtitleEvent::LibrarySaved { .. } | SubtitleEvent::LibrarySaveFailed { .. }
                ) {
                    return;
                }
            }
        })
        .await;
        assert!(early.is_err(), "unexpected library write before stop");
        assert!(library.live_save_receipt(&history, id).unwrap().is_none());
    }
    service.pause_for_sleep();
    assert_eq!(until(&mut events, "paused").await["automatic"], true);
    assert_eq!(INPUT.load(Ordering::SeqCst), 0);
    assert!(history.unfinished().unwrap().is_empty());
    let before = serde_json::to_value(history.open(id).unwrap()).unwrap();
    let earlier = before["captions"].as_array().unwrap();
    assert!(!earlier.is_empty());
    let saved = serde_json::to_value(library.save_live_captions(&history, id).unwrap()).unwrap();
    assert_eq!(saved["caption_count"], earlier.len());
    assert_eq!(saved["finished"], false);
    service.pause_for_sleep();
    // A callback retained by the old device must not publish after sleep or into the new segment.
    unsafe { malimana_live_samples(previous_input, 2, first.as_ptr(), 320) };
    assert_eq!(OPENS.load(Ordering::SeqCst), 1);
    if public.is_none() {
        // A missing worker on wake must leave the same session available for saving and retry.
        let worker = tmp.path().join("whisper-live");
        let unavailable = tmp.path().join("unavailable");
        fs::rename(&worker, &unavailable).unwrap();
        service.set_paused(token, false).unwrap();
        let paused = until(&mut events, "paused").await;
        assert_eq!(paused["automatic"], true);
        assert!(paused["message"].is_string());
        assert_eq!(INPUT.load(Ordering::SeqCst), 0);
        assert_eq!(
            serde_json::to_value(history.open(id).unwrap()).unwrap()["captions"],
            before["captions"]
        );
        fs::rename(unavailable, worker).unwrap();
    }
    service.set_paused(token, false).unwrap();
    until(&mut events, "capturing").await;
    let new_input = INPUT.load(Ordering::SeqCst);
    assert_ne!(new_input, previous_input);
    assert_eq!(OPENS.load(Ordering::SeqCst), 2);
    unsafe { malimana_live_samples(previous_input, 2, first.as_ptr(), 320) };
    // Model a headset connect, disconnect and another default input change.
    // Even when using the real recognizer, the device itself stays a fixture.
    let mut new_input = new_input;
    for expected_opens in 3..=5 {
        let old = new_input;
        unsafe { malimana_live_status(old, 5) };
        let paused = until(&mut events, "paused").await;
        assert!(paused["message"].as_str().unwrap().contains("장치"));
        assert_eq!(INPUT.load(Ordering::SeqCst), 0);
        assert_eq!(OPENS.load(Ordering::SeqCst), expected_opens - 1);
        service.set_paused(token, false).unwrap();
        until(&mut events, "capturing").await;
        new_input = INPUT.load(Ordering::SeqCst);
        assert_ne!(new_input, old);
        assert_eq!(OPENS.load(Ordering::SeqCst), expected_opens);
        unsafe { malimana_live_status(old, 5) };
        assert_eq!(INPUT.load(Ordering::SeqCst), new_input);
    }
    feed(new_input, second).await;
    service.stop(token);
    let last = until(&mut events, "library_saved").await;
    let recorded = until(&mut events, "audio_saved").await;
    assert_eq!(recorded["partial"], false);
    let path = Path::new(recorded["path"].as_str().unwrap());
    assert_eq!(path.parent().unwrap(), tmp.path());
    assert_eq!(path.extension().unwrap(), "m4a");
    assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
    // Check the playable duration, excluding sleep, reconnects and stale callbacks.
    let wav = tmp.path().join("decoded.wav");
    assert!(std::process::Command::new("/usr/bin/afconvert")
        .args(["-f", "WAVE", "-d", "LEI16"])
        .arg(path)
        .arg(&wav)
        .status()
        .unwrap()
        .success());
    let decoded = hound::WavReader::open(wav).unwrap();
    assert_eq!(
        (decoded.spec().sample_rate, decoded.spec().channels),
        (16000, 1)
    );
    assert_eq!(decoded.duration() as usize, audio.len());
    assert_eq!(last["receipt"]["finished"], true);
    assert_eq!(last["receipt"]["number"], saved["number"]);
    until(&mut events, "stopped").await;
    let latest = serde_json::to_value(history.open(id).unwrap()).unwrap();
    let rows = latest["captions"].as_array().unwrap();
    assert!(rows.len() > earlier.len());
    assert_eq!(&rows[..earlier.len()], earlier);
    assert!(rows
        .windows(2)
        .all(|pair| pair[0]["sequence"].as_u64() < pair[1]["sequence"].as_u64()));
    assert!(latest["finished_at"].is_number());
    assert_eq!(latest["incomplete"], false);
    assert_eq!(latest["direction"], json!(direction));
    if matches!(direction, LiveDirection::KoreanOnly) {
        assert!(rows
            .iter()
            .all(|r| r["translation"].is_null() && r["translation_error"].is_null()));
    } else {
        assert!(rows
            .iter()
            .all(|r| r["translation"].as_str().is_some_and(|s| !s.is_empty())));
    }
    let refresh = serde_json::to_value(library.save_live_captions(&history, id).unwrap()).unwrap();
    assert_eq!(refresh["number"], saved["number"]);
    assert_eq!(refresh["caption_count"], rows.len());
    assert_eq!(refresh["finished"], true);
    assert_eq!(history.list(None).unwrap().len(), 1);
    eprintln!(
        "{}",
        json!({"direction":direction,"before_sleep":earlier.len(),"after_resume":rows.len()-earlier.len(),"saved":rows.len(),"capture_opens":OPENS.load(Ordering::SeqCst),"device_changes":3})
    );
}

// Inject PCM only at the native input boundary. ASR, translation, SQLite and the
// final save all use the desktop paths. Run this test alone (single audio route).
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "real-time endurance run with local models and a public 16 kHz WAV"]
async fn continuous_caption_archive() {
    use malimana::live::AutoArchive;
    use malimana::transcript_store::LibrarySharing;
    use std::collections::HashSet;
    let folder = std::path::PathBuf::from(std::env::var_os("MALIMANA_SOAK_OUT").unwrap());
    fs::create_dir(&folder).unwrap();
    let minutes: usize = std::env::var("MALIMANA_SOAK_MINUTES")
        .unwrap_or("4".into())
        .parse()
        .unwrap();
    assert!(minutes > 0);
    let direction = trial_direction();
    let bilingual = !matches!(direction, LiveDirection::KoreanOnly);
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let mut wav =
        hound::WavReader::open(std::env::var_os("MALIMANA_SLEEP_TEST_WAV").unwrap()).unwrap();
    assert_eq!((wav.spec().sample_rate, wav.spec().channels), (16000, 1));
    // A meeting review must not silently repeat the opening five minutes.
    // Retain the bounded looping fixture for the separate endurance test.
    let once = std::env::var_os("MALIMANA_SOAK_ONCE").is_some();
    if once {
        assert!(
            minutes <= 15 && wav.duration() as usize >= minutes * 60 * 16000,
            "single-pass test requires enough non-repeated audio, up to 15 minutes"
        );
    }
    let seconds = if once { minutes * 60 } else { 300 };
    let mut pcm: Vec<_> = wav
        .samples::<i16>()
        .take(seconds * 16000)
        .map(|s| s.unwrap() as f32 / 32768.)
        .collect();
    assert!(pcm.len() >= 16000);
    if once {
        assert_eq!(pcm.len(), seconds * 16000);
    }
    // Preserve the last partial 20 ms of short, synthesized fixtures.
    pcm.resize(pcm.len().next_multiple_of(320), 0.0);
    let history = LiveHistory::new(folder.join("live.sqlite3"));
    let library = TranscriptStore::new(folder.join("library.sqlite3"));
    let service = Arc::new(LiveTranslation::new(
        assets.join("engine/asr/whisper-live"),
        assets.join("models/whisper/ggml-small-q5_1.bin"),
        history.clone(),
    ));
    let engine = match std::env::var("MALIMANA_SOAK_ENGINE").as_deref() {
        Ok("fp16") => Some(LiveEngine::WhisperTurboFp16),
        Ok("q5") => Some(LiveEngine::WhisperTurboQ5),
        Err(_) | Ok("auto") => None,
        Ok(other) => panic!("unknown test engine {other}"),
    };
    let (tx, mut events) = mpsc::unbounded_channel();
    let record = std::env::var_os("MALIMANA_SOAK_RECORD").is_some();
    let token = service
        .start_archiving(
            Arc::new(AppCore::new(None)),
            CaptureSource::System,
            direction,
            engine,
            WhisperTranslator::Apple,
            None,
            true,
            Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap(),
            Some(AutoArchive::new(library.clone(), LibrarySharing::default())),
            record.then(|| folder.clone()),
            move |event| tx.send(event).is_ok(),
        )
        .unwrap();
    let selected = until(&mut events, "engine_selected").await;
    let chosen = selected["engine"].as_str().unwrap();
    assert!(matches!(chosen, "whisper_turbo_fp16" | "whisper_turbo_q5"));
    if let Some(requested) = engine {
        assert_eq!(serde_json::to_value(requested).unwrap(), selected["engine"]);
    }
    eprintln!("endurance engine: {chosen}");
    let started = until(&mut events, "session_started").await;
    let id = started["id"].as_str().unwrap();
    until(&mut events, "capturing").await;
    let input = INPUT.load(Ordering::SeqCst);
    let clock = tokio::time::Instant::now();
    let sender = tokio::spawn(async move {
        for (i, chunk) in pcm
            .chunks_exact(320)
            .cycle()
            .take(minutes * 3000)
            .enumerate()
        {
            tokio::time::sleep_until(clock + Duration::from_millis(i as u64 * 20)).await;
            unsafe { malimana_live_samples(input, 2, chunk.as_ptr(), chunk.len()) };
        }
        let stop_requested = tokio::time::Instant::now();
        service.stop(token);
        stop_requested
    });
    let mut audio_saved = false;
    let mut originals = HashSet::new();
    let mut translated = HashSet::new();
    let mut latency = Vec::new();
    let mut previews = 0usize;
    let mut discarded = 0usize;
    let bookmark_every: usize = std::env::var("MALIMANA_SOAK_BOOKMARK_EVERY")
        .unwrap_or_else(|_| "0".into())
        .parse()
        .unwrap();
    let metrics = std::env::var_os("MALIMANA_SOAK_METRICS").is_some();
    let mut skips = 0;
    let mut saves = 0;
    let mut duplicates = 0;
    let mut number = None;
    let mut failures = 0;
    while let Some(event) = events.recv().await {
        match event {
            SubtitleEvent::Preview { .. } => previews += 1,
            SubtitleEvent::Discarded { sequence, .. } => {
                discarded += 1;
                if metrics {
                    eprintln!("{}", json!({"metric":"discarded","sequence":sequence}));
                }
            }
            SubtitleEvent::Original {
                sequence,
                after_speech_ms,
                end_ms,
                ..
            } => {
                if metrics {
                    eprintln!(
                        "{}",
                        json!({"metric":"asr","sequence":sequence,"end_ms":end_ms,"delay":after_speech_ms,"previews":previews})
                    );
                }
                if !bilingual {
                    latency.push(after_speech_ms);
                }
                if !originals.insert(sequence) {
                    duplicates += 1
                }
                if bookmark_every > 0 && originals.len() % bookmark_every == 0 {
                    let begin = std::time::Instant::now();
                    library.mark_live(&history, id, sequence, true).unwrap();
                    assert!(library.marked_live(id).unwrap().contains(&sequence));
                    eprintln!(
                        "{}",
                        json!({"metric":"bookmark","sequence":sequence,"us":begin.elapsed().as_micros()})
                    );
                }
            }
            SubtitleEvent::Translation {
                sequence,
                after_speech_ms,
                ..
            } => {
                if metrics {
                    eprintln!(
                        "{}",
                        json!({"metric":"translation","sequence":sequence,"delay":after_speech_ms})
                    );
                }
                if !translated.insert(sequence) {
                    duplicates += 1;
                }
                latency.push(after_speech_ms);
            }
            SubtitleEvent::TranslationUnavailable { .. } => failures += 1,
            SubtitleEvent::Skipped => skips += 1,
            SubtitleEvent::LibrarySaved { receipt } => {
                assert_eq!(
                    *number.get_or_insert(receipt.item.number),
                    receipt.item.number
                );
                saves += 1;
                assert_eq!(saves, 1, "the same session was auto-saved twice");
                assert_eq!(serde_json::to_value(&receipt).unwrap()["finished"], true);
                let mut timings = latency.clone();
                timings.sort_unstable();
                eprintln!(
                    "{}",
                    json!({"seconds":clock.elapsed().as_secs(),"originals":originals.len(),"translations":translated.len(),"save":saves,"skips":skips,"duplicates":duplicates,"failures":failures,"p95_ms":timings.get((timings.len()*95).div_ceil(100).saturating_sub(1)),"receipt":receipt})
                );
            }
            SubtitleEvent::LibrarySaveFailed { message } | SubtitleEvent::Failed { message } => {
                panic!("{message}")
            }
            SubtitleEvent::AudioSaved { path, partial } => {
                assert!(!partial && path.is_file() && !audio_saved);
                audio_saved = true;
            }
            SubtitleEvent::AudioSaveFailed { message } => panic!("{message}"),
            SubtitleEvent::Stopped => break,
            _ => {}
        }
    }
    assert_eq!(audio_saved, record);
    assert_eq!(
        fs::read_dir(&folder)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|f| f.path().extension().is_some_and(|v| v == "m4a"))
            .count(),
        usize::from(record)
    );
    let stop_requested = sender.await.unwrap();
    if metrics {
        eprintln!(
            "{}",
            json!({
                "metric":"stopped",
                "ms":clock.elapsed().as_millis(),
                "drain_ms":stop_requested.elapsed().as_millis(),
                "previews":previews,
                "discarded":discarded
            })
        );
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    if bookmark_every > 0 {
        assert_eq!(
            library.marked_live(id).unwrap().len(),
            originals.len() / bookmark_every
        );
    }
    let begin = std::time::Instant::now();
    let summary = history.finished_summary(id).unwrap();
    let us = begin.elapsed().as_micros();
    let summary = serde_json::to_value(summary).unwrap();
    assert_eq!(summary["captions"], originals.len());
    assert_eq!(summary["failed"], 0);
    assert_eq!(summary["missing"], 0);
    if metrics {
        eprintln!("{}", json!({"metric":"summary","us":us,"result":summary}));
    }
    let stored = serde_json::to_value(library.open_library_live(number.unwrap()).unwrap()).unwrap();
    assert_eq!(
        stored,
        serde_json::to_value(history.open(id).unwrap()).unwrap()
    );
    assert_eq!(
        stored["captions"].as_array().unwrap().len(),
        originals.len()
    );
    assert!(stored["finished_at"].is_number());
    assert_eq!(stored["incomplete"], false);
    assert_eq!(skips + duplicates + failures, 0);
    assert_eq!(summary["bilingual"], bilingual);
    assert_eq!(stored["direction"], json!(direction));
    if bilingual {
        assert_eq!(translated, originals);
    } else {
        assert!(translated.is_empty());
    }
    assert!(!originals.is_empty());
    for row in stored["captions"].as_array().unwrap() {
        assert!(row["original"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty()));
        if bilingual {
            assert!(row["translation"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty()));
        } else {
            assert!(row["translation"].is_null() && row["translation_error"].is_null());
        }
    }
    assert_eq!(saves, 1, "expected one final library save");
}
