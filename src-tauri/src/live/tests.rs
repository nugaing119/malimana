use super::*;
use crate::EngineFiles;
use std::path::Path;

#[cfg(unix)]
#[tokio::test]
async fn korean_captions_start_small_and_medium_as_separate_engines() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path();
    let executable = folder.join("whisper-live");
    std::fs::write(
        &executable,
        r#"#!/bin/sh
printf '%s\n' "${1##*/}" >> "${0%/*}/started-models"
printf MLW3
exec cat >/dev/null
"#,
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::File::create(folder.join(worker::VAD_MODEL)).unwrap();
    std::fs::File::create(folder.join("ggml-medium-q5_0.bin"))
        .unwrap()
        .set_len(LiveModelId::Medium.bytes())
        .unwrap();
    let weights = folder.join("ggml-small-q5_1.bin");
    std::fs::File::create(&weights).unwrap();
    let service = LiveTranslation::new(
        executable,
        weights,
        LiveHistory::new(folder.join("captions.sqlite3")),
    );
    let settings = Settings::default();
    let direction = LiveDirection::KoreanOnly;
    let glossary = LiveGlossary::default();
    for engine in [LiveEngine::WhisperSmall, LiveEngine::WhisperMedium] {
        let route = Route::select(&settings, direction, engine, WhisperTranslator::Qwen4B).unwrap();
        let (control, receiver) = watch::channel(SessionControl::Running);
        let stop = control.clone();
        let emit: SendEvent = Arc::new(move |event| {
            if let SubtitleEvent::EngineSelected { engine: actual } = event {
                assert_eq!(actual, engine);
                stop.send_replace(SessionControl::Stopped);
            }
            true
        });
        service
            .run(
                &AppCore::new(None),
                CaptureSource::System,
                direction,
                route,
                false,
                &glossary,
                &settings,
                &control,
                receiver,
                None,
                None,
                emit,
            )
            .await
            .unwrap();
    }

    assert_eq!(
        std::fs::read_to_string(folder.join("started-models")).unwrap(),
        "ggml-small-q5_1.bin\nggml-medium-q5_0.bin\n"
    );
    assert!(service
        .caption_model_availability()
        .iter()
        .any(|model| model.model == ModelId::Caption(LiveModelId::Medium) && model.installed));
    assert_eq!(
        serde_json::from_str::<LiveModelId>(r#""medium""#).unwrap(),
        LiveModelId::Medium
    );
    let cloud = Settings {
        live_transcription: true,
        ..settings
    };
    assert!(Route::select(
        &cloud,
        direction,
        LiveEngine::WhisperMedium,
        WhisperTranslator::Qwen4B
    )
    .is_err());
}

#[test]
fn live_translation_checks_values_units_and_registered_names_before_replacing_a_draft() {
    use super::translation_check::Verification;
    let glossary = LiveGlossary::parse("비슈케크 | Bishkek").unwrap();
    let source = "비슈케크까지 2km이고 비용은 28유로입니다.";
    let (_, names) = glossary.apply(source, "ko", None);
    let check = Verification::new(source, "ko", "en", Some(&glossary), &names);
    let draft = check.review("The trip is 2,000 m and costs 38 dollars.");
    assert!(check.needs_revision(&draft));
    assert!(check.accepts(
        &draft,
        &check.review("The Bishkek trip is 2,000 m and costs 28 euros.")
    ));
    assert!(!check.accepts(
        &draft,
        &check.review("The Bishkek trip is 2,000 m and saves 28 euros.")
    ));
    assert!(!check.accepts(
        &draft,
        &check.review("The Bishkek trip is 2,000 m and costs 28 dollars.")
    ));
    assert!(!check.accepts(
        &draft,
        &check.review("The Bishkek trip is 28 euros and costs 2,000 m.")
    ));
    assert!(!check.needs_revision(&check.review("The Bishkek trip is 2,000 m and costs 28 euros.")));
    let percentage = Verification::new(
        "The rate is 12.5% and GPT-4.1 is available.",
        "en",
        "ko",
        None,
        &[],
    );
    assert!(percentage
        .needs_revision(&percentage.review("비율은 15%이고 GPT-4.1을 사용할 수 있습니다.")));
    assert!(!percentage
        .needs_revision(&percentage.review("비율은 12.50%이고 GPT-4.1을 사용할 수 있습니다.")));
    let ambiguous = Verification::new(
        "가격은 28유로이고 배송비는 6유로입니다.",
        "ko",
        "en",
        None,
        &[],
    );
    assert!(!ambiguous
        .needs_revision(&ambiguous.review("The price is 6 euros and shipping is 38 euros.")));
}

#[test]
fn live_translation_checks_scaled_money_and_explicit_meaning() {
    use super::translation_check::Verification;

    let price = Verification::new("한국은 지금 950만원입니다.", "ko", "en", None, &[]);
    let wrong = price.review("It costs 950,000 won.");
    assert!(price.needs_revision(&wrong));
    assert!(price.accepts(&wrong, &price.review("It costs 9.5 million won.")));
    assert!(!price.accepts(&wrong, &price.review("It costs 9.5 million dollars.")));
    let cloud_price =
        Verification::for_route("한국은 지금 950만원입니다.", "ko", "en", None, &[], false);
    assert!(!cloud_price.needs_revision(&cloud_price.review("It costs 950,000 won.")));
    // Compound Korean amounts are outside the single-scale numeric check.
    for source in [
        "가격은 1억5000만 원입니다.",
        "가격은 2만 500원입니다.",
        "가격은 ₩1억5000만 원입니다.",
    ] {
        let compound = Verification::new(source, "ko", "en", None, &[]);
        assert!(!compound.needs_revision(&compound.review("It costs 150 million won.")));
    }
    let exchange = Verification::new("The cost is 1.25 million won.", "en", "ko", None, &[]);
    assert!(!exchange.needs_revision(&exchange.review("가격은 125만원입니다.")));
    assert!(exchange.needs_revision(&exchange.review("가격은 12만 원입니다.")));

    let source = "DGX Spark 두 대에도 안정적으로 돌거나 이게 되니까";
    let check = Verification::new(source, "ko", "en", None, &[]);
    let draft = check.review("DGX Spark can't even run on 2 units.");
    assert!(check.meaning_repair(&draft).is_some());
    assert!(check.accepts_meaning(
        &draft,
        &check.review("DGX Spark can run stably on 2 units, so")
    ));
    assert!(!check.accepts_meaning(
        &draft,
        &check.review("DGX Spark can run stably on 3 units, so")
    ));
    assert!(!check.accepts_meaning(&draft, &check.review("There are 2 DGX Spark units.")));
    let dual = check.review("DGX Spark can't run on a single unit or two units.");
    assert!(check.accepts_meaning(
        &dual,
        &check.review("DGX Spark can run stably on one unit or two units.")
    ));
    assert!(!check.accepts_meaning(
        &dual,
        &check.review("DGX Spark can run stably on three units.")
    ));
    assert!(!check.accepts_meaning(
        &dual,
        &check.review("A different device can run stably on one unit or two units.")
    ));

    let condition = Verification::new("승인을 받아야만 배포할 수 있습니다.", "ko", "en", None, &[]);
    let draft = condition.review("We can deploy.");
    assert!(condition.meaning_repair(&draft).is_some());
    assert!(condition.accepts_meaning(
        &draft,
        &condition.review("We can deploy only if we have approval.")
    ));
    assert!(!condition.accepts_meaning(&draft, &condition.review("We can deploy tomorrow.")));
    assert!(condition
        .meaning_repair(&condition.review("We can deploy after obtaining approval."))
        .is_none());
    assert!(!condition.accepts_meaning(
        &draft,
        &condition.review("We can deploy only if approval is denied.")
    ));
    assert!(
        !condition.accepts_meaning(&draft, &condition.review("We can deploy only if it rains."))
    );
    assert!(!condition.accepts_meaning(
        &draft,
        &condition.review("We can cancel only if we have approval.")
    ));

    let reverse = Verification::new("This cannot run on this device.", "en", "ko", None, &[]);
    assert!(reverse
        .meaning_repair(&reverse.review("이 장치에서 실행할 수 있습니다."))
        .is_some());
    let inverse = Verification::new(
        "이 장치에서는 실행할 수 있지 않습니다.",
        "ko",
        "en",
        None,
        &[],
    );
    assert!(inverse
        .meaning_repair(&inverse.review("It can run on this device."))
        .is_some());
    let draft = reverse.review("이 장치에서 안정적으로 돌아갑니다.");
    assert!(reverse.accepts_meaning(
        &draft,
        &reverse.review("이 장치에서 안정적으로 동작하지 않습니다.")
    ));
    let mixed = Verification::new(
        "한 대로 실행할 수 없지만 두 대에서는 안정적으로 돌아갑니다.",
        "ko",
        "en",
        None,
        &[],
    );
    assert!(mixed
        .meaning_repair(&mixed.review("It cannot run on one device but runs stably on two."))
        .is_none());
}

#[test]
fn live_translation_keeps_unsupported_conversions_and_non_fact_wording() {
    let temperature = Verification::new("It is 0°C.", "en", "ko", None, &[]);
    assert!(!temperature.needs_revision(&temperature.review("32°F입니다.")));
    let rate = Verification::new("It costs 60 euros per hour.", "en", "ko", None, &[]);
    assert!(!rate.needs_revision(&rate.review("분당 1유로입니다.")));
    let concentration = Verification::new("It is 1,000 mg/L.", "en", "ko", None, &[]);
    assert!(!concentration.needs_revision(&concentration.review("농도는 1 mg/mL입니다.")));
    let temperature = Verification::new("It is 32 Fahrenheit.", "en", "ko", None, &[]);
    assert!(!temperature.needs_revision(&temperature.review("섭씨 0도입니다.")));
    let area = Verification::new("It is 1 m².", "en", "ko", None, &[]);
    assert!(!area.needs_revision(&area.review("면적은 10,000 cm²입니다.")));
    let range = Verification::new("Use 30–40 kg.", "en", "ko", None, &[]);
    assert!(!range.needs_revision(&range.review("30,000–40,000 g을 사용합니다.")));
    let weight = Verification::new("It weighs .5 kg.", "en", "ko", None, &[]);
    assert!(!weight.needs_revision(&weight.review("무게는 500그램입니다.")));
    let charge = Verification::new("The value is -$28.", "en", "ko", None, &[]);
    assert!(!charge.needs_revision(&charge.review("금액은 -28달러입니다.")));

    let signing = Verification::new("다시 서명하고 28유로를 내세요.", "ko", "en", None, &[]);
    let draft = signing.review("Re-sign and pay 38 euros.");
    assert!(!signing.accepts(&draft, &signing.review("Resign and pay 28 euros.")));
    let glossary = LiveGlossary::parse("비슈케크 | Bishkek").unwrap();
    let source = "Pay 28 euros in Bishkek.";
    let (_, names) = glossary.apply(source, "en", None);
    let journey = Verification::new(source, "en", "ko", Some(&glossary), &names);
    let draft = journey.review("비슈케크에서 38유로를 내세요.");
    assert!(journey.accepts(&draft, &journey.review("비슈케크에서 28유로를 내세요.")));
    assert!(!journey.accepts(&draft, &journey.review("비슈케크까지 28유로를 내세요.")));
    let glossary = LiveGlossary::parse("알파 | Alpha\n베타 | Beta").unwrap();
    let order = "알파 베타 순서로 28그램을 나눠 주세요.";
    let (_, names) = glossary.apply(order, "ko", None);
    let check = Verification::new(order, "ko", "en", Some(&glossary), &names);
    let draft = check.review("Distribute 38 grams in Alpha Beta order.");
    assert!(check.accepts(
        &draft,
        &check.review("Distribute 28 grams in Alpha Beta order.")
    ));
    assert!(!check.accepts(
        &draft,
        &check.review("Distribute 28 grams in Beta Alpha order.")
    ));
}

#[tokio::test]
async fn live_translation_only_replaces_the_saved_row_when_the_retry_is_verified() {
    use axum::{routing::post, Json, Router};
    use serde_json::{json, Value};
    use std::collections::VecDeque;

    let responses = Arc::new(Mutex::new(VecDeque::from([
        (None, "Reduce the price by 38 dollars."),
        (
            Some("Reduce the price by 38 dollars."),
            "Reduce the price by 28 euros.",
        ),
        (None, "Reduce the price by 48 euros."),
        (
            Some("Reduce the price by 48 euros."),
            "Increase the price by 28 euros.",
        ),
        (None, "Reduce the price by 28 euros."),
        (None, "Reduce the price by 58 euros."),
        (None, "Reduce the price by 68 euros."),
        (Some("Reduce the price by 68 euros."), ""),
    ])));
    let handled = responses.clone();
    let emitted = Arc::new(Mutex::new(Vec::new()));
    let seen = emitted.clone();
    let router = Router::new().route("/responses", post(move |Json(body): Json<Value>| {
        let (draft, answer) = handled.lock().unwrap().pop_front().expect("unexpected retry");
        let seen = seen.clone();
        async move {
            let message = body["input"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap();
            if let Some(draft) = draft {
                let payload: Value = serde_json::from_str(message).unwrap();
                assert_eq!(payload["draft"], draft);
                assert_eq!(payload["quantities"], json!(["28유로"]));
                assert!(matches!(seen.lock().unwrap().last(), Some(SubtitleEvent::Translation { text, .. }) if text == draft));
            } else {
                assert_eq!(message, "가격을 28유로 낮춰 주세요.");
            }
            Json(json!({"status":"completed","model":"fixture-text","output":[{"content":[{"type":"output_text","text":answer}]}]}))
        }
    }));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let provider = crate::openai::OpenAi::test_server(
        format!("http://{}", listener.local_addr().unwrap()),
        Settings {
            live_translation: true,
            ..Default::default()
        },
    );
    let session = provider
        .session_for(&provider.settings(), &[Feature::LiveTranslation])
        .await
        .unwrap()
        .unwrap();
    let router_task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let core = AppCore::new(None).with_openai(provider);
    let directory = tempfile::tempdir().unwrap();
    let history = LiveHistory::new(directory.path().join("caption.db"));
    let direction = LiveDirection::KoreanToEnglish;
    let recording = Recording::begin(&history, CaptureSource::System, direction, None, None)
        .await
        .unwrap();
    let events = emitted.clone();
    let emit: SendEvent = Arc::new(move |event| {
        events.lock().unwrap().push(event);
        true
    });
    let mut writer = CaptionWriter::new(&core, direction, Some(&session), Some(&recording), &emit);
    for sequence in 1..=5 {
        assert!(writer
            .write(
                Caption {
                    input: AudioInput::System,
                    sequence,
                    original: "가격을 28유로 낮춰 주세요.".into(),
                    translation: None,
                    end: Instant::now(),
                },
                || sequence != 4
            )
            .await
            .unwrap());
    }
    recording.finish(false).await.unwrap();
    let rows = serde_json::to_value(history.list(None).unwrap()).unwrap();
    let result = history.open(rows[0]["id"].as_str().unwrap()).unwrap();
    let result = serde_json::to_value(result).unwrap();
    let items = result["captions"].as_array().unwrap();
    assert_eq!(items.len(), 5);
    for (row, expected) in items.iter().zip([
        "Reduce the price by 28 euros.",
        "Reduce the price by 48 euros.",
        "Reduce the price by 28 euros.",
        "Reduce the price by 58 euros.",
        "Reduce the price by 68 euros.",
    ]) {
        assert_eq!(row["original"], "가격을 28유로 낮춰 주세요.");
        assert_eq!(row["translation"], expected);
    }
    assert!(responses.lock().unwrap().is_empty());
    router_task.abort();
}

#[test]
fn short_reply_check_preserves_a_recognized_reply_and_a_sentence_ending() {
    assert!(can_recover_short_reply("오늘 날씨가 좋네."));
    assert!(!can_recover_short_reply("오늘은 여기까지 할게요, 네,"));
    assert!(!can_recover_short_reply("그치? 근데"));
}

#[test]
fn sustained_tail_does_not_guess_or_repeat_the_first_sentence() {
    let first = "롤백 절차를 점검하겠습니다.";
    let next = "서버 배포는 보류합니다.";
    assert_eq!(confirmed_tail(first, next, next), Some(next));
    let cut = "점검하겠습니다. 서버 배포는 보류합니다.";
    assert_eq!(confirmed_tail(first, cut, cut), None);
    let separate = "모델 교체도 보류합니다.";
    assert_eq!(confirmed_tail(next, separate, separate), Some(separate));
    let technical = "API 2.4.1로 롤백합니다.";
    assert_eq!(confirmed_tail(next, technical, technical), Some(technical));
    for (one, two) in [
        (next, "서버 배포는 승인합니다."),
        (next, ""),
        (first, first),
        ("점검하겠습니다.", "점검하겠습니다."),
        ("시청해 주셔서 감사합니다.", "시청해 주셔서 감사합니다."),
        ("서버 배포는", "서버 배포는"),
        ("배포를 취소합니다.", "배포를 취소하지 않습니다."),
        ("GPU 32GB로 결정합니다.", "GPU 32Gb로 결정합니다."),
    ] {
        assert_eq!(confirmed_tail(first, one, two), None);
    }
}

#[test]
fn overlap_tail_requires_same_input_preview_final_and_late_voice() {
    let glossary = LiveGlossary::parse("Azure | Azure | 애저").unwrap();
    let mut preview = Preview::default();
    let text = "애저 정책을 확인하세요.";
    let mut clip = Utterance {
        pcm: vec![4000; 6 * speech::RATE],
        last_voice: Instant::now(),
        from_ms: 0,
        until_ms: None,
    };
    preview.advance(3, "Azure 정책을 확인하세요.");
    preview.first_seen_samples = 3 * speech::RATE;
    let check = |seq, raw, clip: &Utterance| {
        cohere_korean::overlap_start(&preview, seq, raw, Some(&glossary), clip)
    };
    assert_eq!(check(3, text, &clip), Some(3 * speech::RATE));
    assert_eq!(check(4, text, &clip), None);
    assert_eq!(check(3, "애저 정책을 변경하세요.", &clip), None);
    clip.until_ms = Some(7500);
    assert_eq!(check(3, text, &clip), None);
    clip.until_ms = None;
    clip.from_ms = 400;
    assert_eq!(check(3, text, &clip), None);
    clip.from_ms = 0;
    clip.pcm[3 * speech::RATE..].fill(0);
    assert_eq!(check(3, text, &clip), None);
}

#[test]
fn overlap_tail_rejects_uncertain_or_repeated_speech() {
    let original = "토큰을 갱신하지 않습니다.";
    let next = "다섯 대가 아니라 열다섯 대입니다.";
    let check = |first: &str, second: &str| {
        cohere_korean::confirmed_overlap(original, first, second).map(str::to_owned)
    };
    assert_eq!(check(next, next).as_deref(), Some(next));
    for (a, b) in [
        (next, "여섯 대가 아니라 열다섯 대입니다."),
        (next, "다섯 대가 아니라 열다섯 개입니다."),
        ("정책을 변경하지 않습니다.", "정책을 변경합니다."),
        (original, original),
        ("토큰을 갱신합니다.", "토큰을 갱신합니다."),
        ("도구를 사용합니다.", "도구를 사용합니다."),
        ("감사합니다.", "감사합니다."),
        ("部署를 다시 확인합니다.", "部署를 다시 확인합니다."),
        ("기존 설정을 그대로", "기존 설정을 그대로"),
    ] {
        assert!(check(a, b).is_none(), "{a}");
    }
}

#[test]
fn overlap_tail_only_removes_a_verified_shared_sentence_ending() {
    let raw = "배포 환경에서는 권한을 변경하지 않습니다.";
    let read = "권한을 변경하지 않습니다. 서버 두 대를 교체합니다.";
    assert_eq!(
        cohere_korean::confirmed_overlap(raw, read, read),
        Some("서버 두 대를 교체합니다.")
    );
    for other in [
        "권한을 변경합니다. 서버 두 대를 교체합니다.",
        "않습니다. 서버 두 대를 교체합니다.",
        "권한을 변경하지 않습니다. 서버 세 대를 교체합니다.",
    ] {
        assert_eq!(cohere_korean::confirmed_overlap(raw, read, other), None);
    }
}

#[test]
fn meeting_glossaries_keep_ambiguous_acronyms_and_allow_long_postprocessing() {
    let identity =
        LiveGlossary::parse(include_str!("../../resources/identity-glossary.txt")).unwrap();
    let original="애저 엔트라 ID에 아이디피를 연결합니다. 키클러와 키컬러를 시험합니다. ITP와 IM, OS 2.0도 별도입니다.";
    assert_eq!(identity.apply(original,"ko",None).0,"Azure Entra ID에 IdP를 연결합니다. Keycloak과 Keycloak을 시험합니다. ITP와 IM, OS 2.0도 별도입니다.");
    let db = LiveGlossary::parse(include_str!("../../resources/database-glossary.txt")).unwrap();
    assert_eq!(
        db.apply("에이디비에서 에스큐엘을 실행합니다. 버전 2.1", "ko", None)
            .0,
        "ADB에서 SQL을 실행합니다. 버전 2.1"
    );
    let long = (0..40)
        .map(|i| format!("프로젝트식별자{i} | ProjectIdentifier{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let book = LiveGlossary::parse(&long).unwrap();
    assert!(book.prompt("ko").is_none());
    assert_eq!(
        book.apply("ProjectIdentifier39", "ko", None).0,
        "프로젝트식별자39"
    );
    assert!(LiveGlossary::parse(&(long + "\n추가 | Extra")).is_err());
}

#[test]
fn technical_glossary_matches_aliases_without_changing_identifiers_or_units() {
    let g = LiveGlossary::parse(include_str!("../../resources/technical-glossary.txt")).unwrap();
    let input="디지엑스 스파크에서 딥시크를 실행하고 레디스와 쿠버네티스를 점검합니다. 512GB 512Gb 32B 320ms v2.4.1";
    assert_eq!(g.apply(input,"ko",None).0,
        "DGX Spark에서 DeepSeek를 실행하고 Redis와 Kubernetes를 점검합니다. 512GB 512Gb 32B 320ms v2.4.1");
    let protected = "RedisDB myRedis redis2 GPU16 32B 32b 320ms v2.4.10 DJX파크 QN 3.7";
    assert_eq!(g.apply(protected, "ko", None).0, protected);
    assert!(g.prompt("ko").unwrap().contains("DGX Spark"));
    assert_eq!(
        g.apply("딥식이 확실히, dgx 스파크나 레디스가", "ko", None)
            .0,
        "DeepSeek가 확실히, DGX Spark나 Redis가"
    );
    assert_eq!(g.apply("DeepSeek이", "ko", None).0, "DeepSeek가");
}

#[test]
fn live_glossary_corrects_registered_names_at_word_boundaries() {
    let glossary =
        LiveGlossary::parse("비슈케크 | Bishkek | 비쉬케크\n마리마나 | malimana | 마리 마나")
            .unwrap();
    let (text, terms) = glossary.apply("비쉬케크에서 마리 마나를 썼다. 비쉬케크시장.", "ko", None);
    assert_eq!(text, "비슈케크에서 마리마나를 썼다. 비쉬케크시장.");
    assert_eq!(
        terms.iter().map(|term| term.form("en")).collect::<Vec<_>>(),
        ["Bishkek", "malimana"]
    );
    let (text, _) = glossary.apply("MALIMANA and malimana2", "en", Some(&terms));
    assert_eq!(text, "malimana and malimana2");
    let (text, terms) = glossary.apply("오늘 회의를 시작합니다.", "ko", None);
    assert_eq!(text, "오늘 회의를 시작합니다.");
    assert!(terms.is_empty());
    assert!(
        LiveGlossary::parse("비슈케크 | Bishkek | 비쉬케크\n마리마나 | malimana | 비쉬케크")
            .is_err()
    );
    assert!(LiveGlossary::parse("도쿄 | Tokyo | 東京").is_err());
    let glossary = LiveGlossary::parse(
        "애크미 | Acme\n애크미 앤 코 | Acme & Co\n커피 | Coffee | Cafe\n서울랩 | Seoul Lab | 서울라보",
    ).unwrap();
    let (_, terms) = glossary.apply("Acme", "en", None);
    assert_eq!(
        glossary.apply("Acme & Company", "ko", None).0,
        "애크미 & Company"
    );
    assert_eq!(
        glossary.apply("Acme & Co", "ko", Some(&terms)).0,
        "애크미 & Co"
    );
    assert_eq!(glossary.apply("Cafe\u{301}", "en", None).0, "Cafe\u{301}");
    assert_eq!(
        glossary.apply("서울라보에서는 서울라보가", "ko", None).0,
        "서울랩에서는 서울랩이"
    );
}

#[test]
fn automatic_whisper_uses_an_installed_turbo_and_respects_memory() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path();
    let recognizer = folder.join("whisper-live");
    let small = folder.join("ggml-small-q5_1.bin");
    let live = LiveTranslation::new(
        recognizer.clone(),
        small,
        LiveHistory::new(folder.join("history")),
    );
    let mut settings = Settings::default();
    assert_eq!(
        live.default_engine(&settings),
        live.setup_status().recommended_engine
    );
    std::fs::File::create(&recognizer).unwrap();
    std::fs::File::create(folder.join(worker::VAD_MODEL)).unwrap();
    let q5 = std::fs::File::create(folder.join("ggml-large-v3-turbo-q5_0.bin")).unwrap();
    q5.set_len(LiveModelId::WhisperTurboQ5.bytes()).unwrap();
    assert!(live.setup_status().whisper_turbo_q5);
    assert_eq!(live.default_engine(&settings), LiveEngine::WhisperTurboQ5);
    let model = std::fs::File::create(folder.join("ggml-large-v3-turbo.bin")).unwrap();
    model.set_len(7).unwrap();
    assert_eq!(live.default_engine(&settings), LiveEngine::WhisperTurboQ5);
    model.set_len(1_624_555_275).unwrap();
    assert_eq!(
        live.default_engine(&settings),
        live.setup_status().recommended_engine
    );
    settings.live_transcription = true;
    assert_eq!(live.default_engine(&settings), LiveEngine::WhisperSmall);
}

#[test]
fn packaged_turbo_is_ready_for_a_fresh_profile_and_used_as_a_fallback() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let recognizer = root.join("whisper-live");
    std::fs::File::create(&recognizer).unwrap();
    std::fs::File::create(root.join(worker::VAD_MODEL)).unwrap();
    let sidecar = root.join("sidecar/whisper");
    let installed = root.join("profile/models");
    let bundled = root.join("resources/models");
    let model = LiveModelId::WhisperTurboFp16;
    let bundled_file = model.path(&bundled);
    let installed_file = model.path(&installed);
    let sidecar_file = sidecar.join(model.name());
    let live = LiveTranslation::new(
        recognizer,
        sidecar.join("ggml-small-q5_1.bin"),
        LiveHistory::new(root.join("history.sqlite3")),
    )
    .with_model_install_directory(installed)
    .with_bundled_model_directory(bundled);

    let create = |file: &Path, size| {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::File::create(file).unwrap().set_len(size).unwrap();
    };

    create(&bundled_file, model.bytes());
    assert_eq!(live.model_weights(model), bundled_file);
    assert!(live.setup_status().whisper_turbo_fp16);
    assert_eq!(
        live.setup_status().automatic_engine,
        LiveEngine::WhisperTurboFp16
    );
    create(&installed_file, model.bytes() - 1);
    create(&sidecar_file, model.bytes() - 1);
    assert_eq!(live.model_weights(model), bundled_file);
    create(&sidecar_file, model.bytes());
    assert_eq!(live.model_weights(model), sidecar_file);
    create(&installed_file, model.bytes());
    assert_eq!(live.model_weights(model), installed_file);
}

#[test]
fn whisper_translation_routing_respects_language_and_explicit_cloud_preferences() {
    let settings = Settings::default();
    for direction in [
        LiveDirection::KoreanToEnglish,
        LiveDirection::EnglishToKorean,
    ] {
        for engine in [
            LiveEngine::WhisperSmall,
            LiveEngine::WhisperMedium,
            LiveEngine::WhisperTurboFp16,
            LiveEngine::WhisperTurboQ5,
        ] {
            let default =
                Route::select(&settings, direction, engine, WhisperTranslator::default()).unwrap();
            assert!(default.uses_apple_translation());
            assert!(!default.uses_local_text() && default.features().is_empty());
            let bundled =
                Route::select(&settings, direction, engine, WhisperTranslator::Qwen2B).unwrap();
            assert_eq!(
                bundled.explicit_translation_model(),
                Some(TranslationModelId::Qwen2B)
            );
            assert!(bundled.uses_local_text() && !bundled.uses_apple_translation());
            let high =
                Route::select(&settings, direction, engine, WhisperTranslator::Qwen4B).unwrap();
            assert_eq!(high.whisper_translator(), Some(WhisperTranslator::Qwen4B));
            assert!(high.uses_local_text() && !high.uses_apple_translation());
            let common =
                Route::select(&settings, direction, engine, WhisperTranslator::Common).unwrap();
            assert!(common.uses_local_text() && !common.uses_apple_translation());
        }
    }
    for direction in [LiveDirection::KoreanOnly, LiveDirection::EnglishOnly] {
        for provider in [
            WhisperTranslator::Apple,
            WhisperTranslator::Qwen2B,
            WhisperTranslator::Qwen4B,
        ] {
            let route = Route::select(&settings, direction, LiveEngine::WhisperTurboFp16, provider)
                .unwrap();
            assert!(
                route.whisper_translator().is_none()
                    && !route.uses_apple_translation()
                    && !route.uses_local_text()
            );
        }
    }
    let cloud = Settings {
        live_translation: true,
        ..Settings::default()
    };
    let route = Route::select(
        &cloud,
        LiveDirection::KoreanToEnglish,
        LiveEngine::WhisperTurboFp16,
        WhisperTranslator::Apple,
    )
    .unwrap();
    assert!(route.uses_openai_text() && !route.uses_apple_translation());
    assert!(route.whisper_translator().is_none());
}

#[test]
fn turbo_fp16_is_an_explicit_local_caption_choice_with_the_same_translation_route() {
    let mut settings = Settings::default();
    let direction = LiveDirection::KoreanToEnglish;
    let default = Route::select(
        &settings,
        direction,
        LiveEngine::WhisperSmall,
        WhisperTranslator::Qwen4B,
    )
    .unwrap();
    assert!(matches!(
        default,
        Route::Local {
            model: WhisperModel::Small,
            ..
        }
    ));
    let turbo = Route::select(
        &settings,
        direction,
        LiveEngine::WhisperTurboFp16,
        WhisperTranslator::Qwen4B,
    )
    .unwrap();
    assert!(matches!(
        turbo,
        Route::Local {
            model: WhisperModel::TurboFp16,
            ..
        }
    ));
    assert!(turbo.uses_local_text());
    let small = Path::new("weights/ggml-small-q5_1.bin");
    assert_eq!(WhisperModel::Small.path(small), small);
    assert_eq!(
        WhisperModel::TurboFp16.path(small),
        Path::new("weights/ggml-large-v3-turbo.bin")
    );
    settings.live_translation = true;
    let turbo = Route::select(
        &settings,
        direction,
        LiveEngine::WhisperTurboFp16,
        WhisperTranslator::Qwen4B,
    )
    .unwrap();
    assert!(matches!(turbo.features(), [Feature::LiveTranslation]));
    settings.live_transcription = true;
    assert!(Route::select(
        &settings,
        direction,
        LiveEngine::WhisperTurboFp16,
        WhisperTranslator::Qwen4B
    )
    .is_err());
}

#[test]
fn cohere_dropdown_keeps_recognition_local_and_uses_the_selected_translation_provider() {
    let engine = serde_json::from_str::<LiveEngine>(r#""cohere_transcribe_2""#).unwrap();
    let mut settings = Settings::default();
    let bilingual = LiveDirection::KoreanToEnglish;
    let local = Route::select(&settings, bilingual, engine, WhisperTranslator::Qwen4B).unwrap();
    assert_eq!(local.local_engine(), Some(LiveEngine::CohereTranscribe2));
    assert!(local.uses_local_text());
    assert!(local.features().is_empty());
    assert!(local.mode().is_none());
    assert!(local.parse_glossary("딥시크 | DeepSeek | 딥식").is_ok());

    settings.live_translation = true;
    let cloud_text =
        Route::select(&settings, bilingual, engine, WhisperTranslator::Qwen4B).unwrap();
    assert!(matches!(cloud_text.features(), [Feature::LiveTranslation]));
    assert!(cloud_text.mode().is_none());
    let korean_only = Route::select(
        &settings,
        LiveDirection::KoreanOnly,
        engine,
        WhisperTranslator::Qwen4B,
    )
    .unwrap();
    assert!(korean_only.features().is_empty());

    settings.live_transcription = true;
    assert!(Route::select(&settings, bilingual, engine, WhisperTranslator::Qwen4B).is_err());
}

#[test]
fn verified_downloads_are_found_alongside_existing_sidecar_models() {
    let directory = tempfile::tempdir().unwrap();
    let weights = directory.path().join("old/whisper/ggml-small-q5_1.bin");
    std::fs::create_dir_all(weights.parent().unwrap()).unwrap();
    std::fs::write(&weights, b"existing Small").unwrap();
    let models = directory.path().join("app-data/models");
    let live = LiveTranslation::new(
        directory.path().join("whisper-live"),
        weights.clone(),
        LiveHistory::new(directory.path().join("history")),
    )
    .with_model_install_directory(models.clone());
    let turbo = LiveModelId::WhisperTurboFp16;
    let downloaded = turbo.path(&models);
    std::fs::create_dir_all(downloaded.parent().unwrap()).unwrap();
    let file = std::fs::File::create(&downloaded).unwrap();
    file.set_len(128).unwrap();
    assert!(!live.model_installed(turbo));
    assert_eq!(live.model_availability(turbo).installed_bytes, None);
    file.set_len(turbo.bytes()).unwrap();
    assert!(live.model_installed(turbo));
    assert_eq!(live.model_weights(turbo), downloaded);
    assert_eq!(
        live.model_availability(turbo).installed_bytes,
        Some(turbo.bytes())
    );
    assert_eq!(
        live.model_availability(LiveModelId::WhisperSmall)
            .installed_bytes,
        Some(14)
    );
    assert_eq!(live.model_weights(LiveModelId::WhisperSmall), weights);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[tokio::test]
#[ignore = "downloads and verifies the pinned 190 MB public Whisper Small model in a temporary directory"]
async fn installs_whisper_small_from_its_public_source() {
    use crate::model_install::{DownloadProgress, ModelDownloads};
    let directory = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let install = directory.path().join("models");
    let live = LiveTranslation::new(
        root.join("engine/asr/whisper-live"),
        directory.path().join("sidecar/whisper/ggml-small-q5_1.bin"),
        LiveHistory::new(directory.path().join("captions.sqlite3")),
    )
    .with_model_install_directory(install.clone());
    let model = LiveModelId::WhisperSmall;
    assert!(!live.model_installed(model));
    let downloads = ModelDownloads::default();
    downloads.start(ModelId::Caption(model), &install).unwrap();
    let terminal = tokio::time::timeout(Duration::from_secs(240), async {
        loop {
            match downloads.status().unwrap() {
                DownloadProgress::Downloading { .. } | DownloadProgress::Verifying { .. } => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                terminal => break terminal,
            }
        }
    })
    .await
    .expect("model download timed out");
    match terminal {
        DownloadProgress::Installed { .. } => {}
        DownloadProgress::Failed { message, .. } => panic!("{message}"),
        _ => panic!("model installation did not complete"),
    }
    assert!(live.model_installed(model));
    assert_eq!(live.model_weights(model), model.path(&install));
}

#[cfg(unix)]
#[tokio::test]
async fn only_automatic_turbo_retries_with_small_when_the_worker_cannot_load_it() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path();
    let worker = folder.join("whisper-live");
    std::fs::write(&worker, "#!/bin/sh\ncase \"$1\" in *ggml-small-q5_1.bin) printf MLW3; cat >/dev/null ;; *) exit 1 ;; esac\n").unwrap();
    std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o700)).unwrap();
    let small = folder.join("ggml-small-q5_1.bin");
    std::fs::File::create(&small).unwrap();
    std::fs::File::create(folder.join(worker::VAD_MODEL)).unwrap();
    let live = LiveTranslation::new(worker, small, LiveHistory::new(folder.join("history")));
    assert!(live
        .prepare_whisper(WhisperModel::TurboFp16, "ko", None, false)
        .await
        .is_err());
    let (mut recognizer, model) = live
        .prepare_whisper(WhisperModel::TurboFp16, "ko", None, true)
        .await
        .unwrap();
    assert!(matches!(model, WhisperModel::Small));
    recognizer.stop().await;
}

#[test]
fn apple_live_captions_keep_speech_and_translation_on_device() {
    let mut settings = Settings::default();
    for (direction, input, output) in [
        (LiveDirection::KoreanOnly, "ko", None),
        (LiveDirection::EnglishOnly, "en", None),
        (LiveDirection::KoreanToEnglish, "ko", Some("en")),
        (LiveDirection::EnglishToKorean, "en", Some("ko")),
    ] {
        let route = Route::select(
            &settings,
            direction,
            LiveEngine::AppleSpeech,
            WhisperTranslator::Qwen4B,
        )
        .unwrap();
        assert!(
            matches!(route, Route::AppleSpeech { language, target } if language == input && target == output)
        );
        assert!(route.features().is_empty());
        assert!(!route.uses_local_text());
    }
    settings.live_translation = true;
    let route = Route::select(
        &settings,
        LiveDirection::EnglishToKorean,
        LiveEngine::AppleSpeech,
        WhisperTranslator::Qwen4B,
    )
    .unwrap();
    assert!(matches!(
        route,
        Route::AppleSpeech {
            language: "en",
            target: Some("ko")
        }
    ));
    assert!(route.features().is_empty());
    assert!(!route.uses_local_text());
    let whisper = Route::select(
        &settings,
        LiveDirection::EnglishToKorean,
        LiveEngine::WhisperSmall,
        WhisperTranslator::Qwen4B,
    )
    .unwrap();
    assert!(matches!(whisper.features(), [Feature::LiveTranslation]));
    settings.live_transcription = true;
    assert!(Route::select(
        &settings,
        LiveDirection::EnglishToKorean,
        LiveEngine::AppleSpeech,
        WhisperTranslator::Qwen4B
    )
    .is_err());
}

#[tokio::test]
#[ignore = "requires a local caption engine, translation model for bilingual runs, and a 16 kHz mono WAV (MALIMANA_LIVE_FIXTURE)"]
async fn reference_audio_produces_ordered_original_and_translation_events() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let file = std::env::var_os("MALIMANA_LIVE_FIXTURE").expect("set MALIMANA_LIVE_FIXTURE");
    let benchmark = std::env::var_os("MALIMANA_LIVE_BENCHMARK_OUT").map(PathBuf::from);
    let mut preparing = Instant::now();
    let english = std::env::var("MALIMANA_LIVE_LANGUAGE").as_deref() != Ok("ko");
    let transcript_only = std::env::var_os("MALIMANA_LIVE_TRANSCRIPT_ONLY").is_some();
    let direction = match (english, transcript_only) {
        (true, true) => LiveDirection::EnglishOnly,
        (false, true) => LiveDirection::KoreanOnly,
        (true, false) => LiveDirection::EnglishToKorean,
        (false, false) => LiveDirection::KoreanToEnglish,
    };
    let (engine, model) = match std::env::var("MALIMANA_LIVE_ENGINE").as_deref() {
        Ok("apple_speech") => (LiveEngine::AppleSpeech, WhisperModel::Small),
        Ok("cohere_transcribe_2") => (LiveEngine::CohereTranscribe2, WhisperModel::Small),
        Ok("whisper_turbo_fp16") => (LiveEngine::WhisperTurboFp16, WhisperModel::TurboFp16),
        Ok("whisper_turbo_q5") => (LiveEngine::WhisperTurboQ5, WhisperModel::TurboQ5),
        Ok("whisper_medium") => (LiveEngine::WhisperMedium, WhisperModel::Medium),
        Ok("whisper_small") | Err(std::env::VarError::NotPresent) => {
            (LiveEngine::WhisperSmall, WhisperModel::Small)
        }
        configured => panic!("unsupported MALIMANA_LIVE_ENGINE: {configured:?}"),
    };
    let apple = engine == LiveEngine::AppleSpeech;
    let cohere = engine == LiveEngine::CohereTranscribe2;
    // The reference harness also benchmarks custom GGUF files through the common model.
    let translator = match std::env::var("MALIMANA_LIVE_WHISPER_TRANSLATOR").as_deref() {
        Ok("apple") => WhisperTranslator::Apple,
        Ok("qwen_2b") => WhisperTranslator::Qwen2B,
        Ok("qwen_4b") => WhisperTranslator::Qwen4B,
        Ok("common") | Err(std::env::VarError::NotPresent) => WhisperTranslator::Common,
        value => panic!("unsupported benchmark translator: {value:?}"),
    };
    let route = Route::select(&Settings::default(), direction, engine, translator).unwrap();
    let mut glossary = route
        .parse_glossary(&std::env::var("MALIMANA_LIVE_GLOSSARY").unwrap_or_default())
        .unwrap();
    glossary.suppress_prompt = std::env::var_os("MALIMANA_CORRECTION_ONLY").is_some();
    let fixture = std::env::var("MALIMANA_LIVE_CONTINUITY");
    // Isolate the caption join from decoder prompting for the known alias overlap.
    let prompt = if matches!(route, Route::Local { .. }) && fixture.as_deref() != Ok("ko-boundary")
    {
        glossary.prompt(direction.source_language())
    } else {
        None
    };
    let mut wave = hound::WavReader::open(file).unwrap();
    assert_eq!((wave.spec().sample_rate, wave.spec().channels), (16000, 1));
    let input: Vec<_> = wave
        .samples::<i16>()
        .map(|s| s.unwrap() as f32 / 32768.0)
        .collect();
    let mut translation_model = std::env::var_os("MALIMANA_LIVE_TEST_TRANSLATION_WEIGHTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("models/Qwen3.5-4B-Q4_K_M.gguf"));
    let install_trial =
        std::env::var_os("MALIMANA_LIVE_DOWNLOAD_QWEN_2B").map(|_| tempfile::tempdir().unwrap());
    let mut core =
        AppCore::new(
            (!transcript_only && route.uses_local_text()).then(|| EngineFiles {
                executable: root.join("engine/llama-server"),
                model: match &install_trial {
                    Some(temporary) => temporary.path().join("legacy/Qwen3.5-4B-Q4_K_M.gguf"),
                    None => translation_model.clone(),
                },
            }),
        );
    if let Some(temporary) = &install_trial {
        use crate::model_install::{DownloadProgress, ModelDownloads, TranslationModelId};
        assert!(matches!(direction, LiveDirection::KoreanToEnglish) && !apple);
        let models = temporary.path().join("models");
        let model = TranslationModelId::Qwen2B;
        core = core.with_model_install_directory(models.clone());
        assert!(core.models().await.available.is_empty());
        assert!(core.select_model(model.name()).await.is_err());
        let downloader = ModelDownloads::default();
        downloader
            .start(ModelId::Translation(model), &models)
            .unwrap();
        tokio::time::timeout(Duration::from_secs(360), async {
            loop {
                match downloader.status().unwrap() {
                    DownloadProgress::Installed { .. } => break,
                    DownloadProgress::Cancelled { .. } => panic!("Qwen download cancelled"),
                    DownloadProgress::Failed { message, .. } => panic!("{message}"),
                    _ => tokio::time::sleep(Duration::from_millis(500)).await,
                }
            }
        })
        .await
        .expect("Qwen 2B installation timed out");
        assert_eq!(core.models().await.available, [model.name()]);
        core.select_model(model.name()).await.unwrap();
        core.select_text_model(Some(model.name())).await.unwrap();
        let selection = core.models().await;
        assert_eq!(selection.selected.as_deref(), Some(model.name()));
        assert_eq!(selection.text_selected.as_deref(), Some(model.name()));
        translation_model = models.join(model.name());
        eprintln!("Verified Qwen 2B in an empty model directory and selected it for both routes.");
        preparing = Instant::now();
    }
    let (mut recognizer, connection) = if apple {
        let connection = Connections::open_apple(
            CaptureSource::System,
            &root.join("engine/asr/apple-speech-live"),
            direction.source_language(),
        )
        .await
        .unwrap();
        (None, Some(connection))
    } else if cohere {
        let recognizer = CohereRecognizer::start(
            &root.join("engine/asr/cohere"),
            &LiveModelId::CohereTranscribe2.path(&root.join("models")),
            direction.source_language(),
        )
        .await
        .unwrap();
        (Some(LocalRecognizer::Cohere(recognizer)), None)
    } else {
        let executable = std::env::var_os("MALIMANA_LIVE_TEST_WORKER")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("engine/asr/whisper-live"));
        let weights = std::env::var_os("MALIMANA_LIVE_TEST_WEIGHTS")
            .map(PathBuf::from)
            .unwrap_or_else(|| model.path(&root.join("models/whisper/ggml-small-q5_1.bin")));
        let recognizer = Recognizer::start(
            &executable,
            &weights,
            direction.source_language(),
            prompt.as_deref(),
        )
        .await
        .unwrap();
        (Some(LocalRecognizer::Whisper(recognizer)), None)
    };
    let (live_worker, mut apple_translation) = route
        .prepare_text(&core, direction, &root.join("engine/asr/apple-speech-live"))
        .await
        .unwrap();
    let (frames, mut audio) = mpsc::channel(24);
    let (clips, utterances) = mpsc::channel(2);
    let (drafts, draft_rx) = mpsc::channel(2);
    let (events, mut observed) = mpsc::unbounded_channel();
    if benchmark.is_some() {
        eprintln!(
            "{}",
            serde_json::json!({
                "metric":"ready",
                "preparation_ms":preparing.elapsed().as_millis(),
                "translation_model": route.explicit_translation_model().map(|model| model.name())
                    .or_else(|| live_worker.as_ref().and_then(|_| translation_model.file_name()?.to_str())),
            })
        );
    }
    let paced = benchmark.is_some();
    // Fast local correctness check only. Use the original presentation times,
    // backpressure and finalized captions, with no previews or latency scoring.
    let finals_only = std::env::var_os("MALIMANA_COHERE_FINALS_ONLY").is_some();
    if finals_only {
        assert!(paced && cohere && matches!(direction, LiveDirection::KoreanOnly));
        eprintln!("Accelerated Cohere final text check. Timing is not a realtime measurement.");
    }
    let repeats = std::env::var("MALIMANA_LIVE_FIXTURE_REPEATS")
        .map(|n| n.parse::<usize>().expect("fixture repeats must be numeric"))
        .unwrap_or(1);
    assert!(repeats > 0 && (paced || repeats == 1));
    let replay_started = Instant::now();
    let emit: SendEvent = Arc::new(move |event| {
        let mut row = serde_json::to_value(&event).unwrap();
        row["observed_ms"] = serde_json::json!(replay_started.elapsed().as_millis() as u64);
        eprintln!("{row}");
        // Benchmarks stream each event to the log and each final to SQLite.
        paced || events.send(event).is_ok()
    });
    let overrun = AtomicBool::new(false);
    let dropped_packets = AtomicU64::new(0);
    let draining = AtomicBool::new(finals_only);
    let next_sequence = AtomicU64::new(0);
    let archive_dir = tempfile::tempdir().unwrap();
    let history = LiveHistory::new(
        benchmark
            .as_deref()
            .unwrap_or(archive_dir.path())
            .join("captions.sqlite3"),
    );
    let recording = Recording::begin(
        &history,
        CaptureSource::System,
        direction,
        Some(engine),
        route.whisper_translator(),
    )
    .await
    .unwrap();
    let feed = async {
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let start = tokio::time::Instant::now();
        let frames = frames;
        let silence = [0.0; 320];
        for (index, part) in (0..repeats)
            .flat_map(|_| input.chunks(320))
            .chain(std::iter::repeat_n(silence.as_slice(), 35))
            .enumerate()
        {
            let scheduled = start + Duration::from_millis(index as u64 * 20);
            if paced && !finals_only {
                tokio::time::sleep_until(scheduled).await;
            } else if !paced {
                tick.tick().await;
            }
            let packet = AudioPacket {
                input: AudioInput::System,
                pcm: part.to_vec(),
                received: if paced {
                    scheduled.into_std()
                } else {
                    Instant::now()
                },
            };
            if paced && !finals_only {
                match frames.try_send(packet) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        dropped_packets.fetch_add(1, Ordering::Relaxed);
                        overrun.store(true, Ordering::Relaxed);
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        panic!("audio consumer closed during replay")
                    }
                }
            } else {
                frames.send(packet).await.unwrap();
            }
        }
    };
    let result = {
        let pipeline = async {
            let mut writer = CaptionWriter::new(&core, direction, None, Some(&recording), &emit);
            writer.apple_translation = apple_translation.as_mut();
            writer.glossary = Some(&glossary);
            if let Some(connection) = connection {
                return realtime_subtitles(
                    connection,
                    &mut audio,
                    &overrun,
                    &draining,
                    &next_sequence,
                    writer,
                )
                .await;
            }
            let input = collect(
                recognizer.as_ref().unwrap().capture_mode(
                    direction,
                    CaptureSource::System,
                    writer.apple_translation.is_some(),
                ),
                &mut audio,
                &overrun,
                &draining,
                &next_sequence,
                clips,
                drafts,
                &emit,
            );
            let captions = subtitles(
                recognizer.as_mut().unwrap(),
                direction,
                utterances,
                draft_rx,
                &draining,
                writer,
            );
            tokio::pin!(input, captions);
            tokio::select! {
                biased;
                result = &mut captions => result,
                () = &mut input => captions.await,
            }
        };
        // Match the live session: propagate a decoder error immediately, even during a long replay.
        tokio::pin!(feed, pipeline);
        tokio::select! {
            biased;
            result = &mut pipeline => result,
            () = &mut feed => pipeline.await,
        }
    };
    result.unwrap();
    if let Some(recognizer) = &mut recognizer {
        recognizer.stop().await;
    }
    recording.finish(false).await.unwrap();
    if let Some(out) = benchmark {
        let saved = history.open(recording.id()).unwrap();
        std::fs::write(
            out.join("captions.json"),
            serde_json::to_vec_pretty(&saved).unwrap(),
        )
        .unwrap();
        eprintln!(
            "{}",
            serde_json::json!({"metric":"saved", "observed_ms":replay_started.elapsed().as_millis(),
            "dropped_packets":dropped_packets.load(Ordering::Relaxed),"session_id":recording.id()})
        );
        if let Some(worker) = live_worker {
            core.release_live_translation(worker).await;
        }
        eprintln!(
            "{}",
            serde_json::json!({"metric":"released", "observed_ms":replay_started.elapsed().as_millis()})
        );
        tokio::time::sleep(Duration::from_secs(2)).await;
        core.shutdown().await;
        return;
    }
    let sessions = history.list(None).unwrap();
    if fixture.as_deref() == Ok("silence") {
        assert!(sessions.is_empty());
        assert!(std::iter::from_fn(|| observed.try_recv().ok())
            .all(|event| matches!(event, SubtitleEvent::Discarded { .. })));
        core.shutdown().await;
        return;
    }
    let summary = serde_json::to_value(&sessions[0]).unwrap();
    let saved = history.open(summary["id"].as_str().unwrap()).unwrap();
    let saved = serde_json::to_value(saved).unwrap();
    let saved_captions = saved["captions"].as_array().unwrap();
    assert!(!saved_captions.is_empty());
    assert!(saved_captions.iter().all(|row| {
        row["input"] == "system"
            && row["end_ms"].as_u64().unwrap() > 0
            && row["translation"].is_null() == transcript_only
    }));
    if let Ok(fixture) = fixture {
        let collected: Vec<_> = std::iter::from_fn(|| observed.try_recv().ok())
            .map(|event| serde_json::to_value(event).unwrap())
            .collect();
        let previews: Vec<_> = collected
            .iter()
            .filter(|event| event["kind"] == "preview")
            .collect();
        let originals: Vec<_> = collected
            .iter()
            .filter(|event| event["kind"] == "original")
            .collect();
        let translated: Vec<_> = collected
            .iter()
            .filter(|event| event["kind"] == "translation")
            .collect();
        assert_eq!(saved_captions.len(), originals.len());
        assert!(
            !previews.is_empty(),
            "a long utterance should show a preview before it finishes"
        );
        if matches!(
            fixture.as_str(),
            "replay" | "ko-boundary" | "ko-short-replies" | "ko-no-added-reply"
        ) {
            assert!(collected.iter().all(|event| event["kind"] != "skipped"));
            assert!(saved_captions.iter().zip(&originals).all(|(row, event)| {
                row["sequence"] == event["sequence"] && row["original"] == event["text"]
            }));
            if fixture == "ko-boundary" {
                let text = saved_captions
                    .iter()
                    .filter_map(|row| row["original"].as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                assert!(text.contains("보아 비슈케크가 무정부 상태"), "{text}");
                assert_eq!(text.matches("비슈케크").count(), 1, "{text}");
            } else if fixture == "ko-short-replies" {
                let captions = saved_captions
                    .iter()
                    .filter_map(|row| row["original"].as_str())
                    .collect::<Vec<_>>();
                assert_eq!(captions.len(), 3, "{captions:?}");
                assert!(captions.iter().all(|text| matches!(text.split_whitespace().last(), Some("네" | "네."))
                    && text.split_whitespace().filter(|token| matches!(*token, "네" | "네.")).count() == 1),
                    "the three short replies must follow their corresponding statements: {captions:?}");
            } else if fixture == "ko-no-added-reply" {
                let text = saved_captions
                    .iter()
                    .filter_map(|row| row["original"].as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                assert!(text.contains("근데"), "{text}");
                assert!(
                    text.split_whitespace().all(|word| !matches!(
                        word.trim_end_matches(['.', '?', '!']),
                        "네" | "예" | "응"
                    )),
                    "{text}"
                );
            }
        } else if fixture == "seam" {
            let combined = originals
                .iter()
                .filter_map(|event| event["text"].as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase();
            assert_eq!(combined.matches("please").count(), 1, "{combined}");
            assert!(
                combined.contains("please reduce the unit cost by 28 euros"),
                "{combined}"
            );
            assert!(
                combined.contains("the price for existing customers unchanged"),
                "{combined}"
            );
            assert_eq!(translated.len(), originals.len());
            let last = translated.last().unwrap()["text"].as_str().unwrap();
            assert!(
                last.contains("기존 고객") && last.contains("가격"),
                "{last}"
            );
            assert!(
                !last.contains("법적 검토") && !last.contains("단가"),
                "{last}"
            );
        } else {
            assert_eq!(
                originals.len(),
                1,
                "one uninterrupted sentence should finalize once"
            );
            assert_eq!(translated.len(), 1);
            assert_eq!(previews[0]["sequence"], originals[0]["sequence"]);
            assert_eq!(originals[0]["sequence"], translated[0]["sequence"]);
            let expected = if fixture == "amount" {
                "existing customers unchanged"
            } else {
                "complete, but only if"
            };
            assert!(
                originals[0]["text"].as_str().unwrap().contains(expected),
                "{:?}",
                originals[0]
            );
        }
        core.shutdown().await;
        return;
    }

    let original = loop {
        let event = observed.try_recv().unwrap();
        if !matches!(event, SubtitleEvent::Preview { .. }) {
            break event;
        }
    };
    assert_eq!(saved_captions.len(), 1);
    assert!(matches!(
        original,
        SubtitleEvent::Original { sequence: 1, text, .. }
        if text.chars().any(|ch| if english { ch.is_ascii_alphabetic() } else { ('가'..='힣').contains(&ch) })
    ));
    if !transcript_only {
        assert!(
            matches!(observed.try_recv().unwrap(), SubtitleEvent::Translation { sequence: 1, text, .. }
        if text.chars().any(|ch| if english { ('가'..='힣').contains(&ch) } else { ch.is_ascii_alphabetic() }))
        );
    }
    assert!(
        observed.try_recv().is_err(),
        "a single reference sentence produced extra subtitles"
    );
    core.shutdown().await;
}

#[test]
fn en_ko_early_result_is_never_published_for_resumed_audio_or_another_input() {
    let mut clip = Utterance {
        pcm: vec![0; 16000],
        from_ms: 0,
        until_ms: None,
        last_voice: Instant::now(),
    };
    let cached = EarlyResult::new(
        7,
        &clip,
        12000,
        LocalRecognition {
            text: "Do not deploy.".into(),
            times: Default::default(),
        },
    );
    let valid = |clip: &Utterance| cached.matches(AudioInput::System, 7, clip);
    assert!(valid(&clip));
    assert!(!cached.matches(AudioInput::System, 8, &clip));
    assert!(!cached.matches(AudioInput::Microphone, 7, &clip));
    clip.pcm[12000] = 1;
    assert!(!valid(&clip));
    clip.pcm[12000] = 0;
    clip.until_ms = Some(7500);
    assert!(!valid(&clip));
    clip.until_ms = None;
    clip.pcm.pop();
    assert!(!valid(&clip));
    clip.pcm.push(0);
    clip.last_voice += Duration::from_millis(20);
    assert!(!valid(&clip));
}

#[tokio::test]
async fn closing_input_keeps_the_last_utterance_when_the_final_queue_is_full() {
    let (frames, mut audio) = mpsc::channel(5);
    let (clips, mut utterances) = mpsc::channel::<CapturedUtterance>(1);
    let (drafts, _preview) = mpsc::channel(1);
    let started = Instant::now();
    for (pcm, time_ms) in [
        (vec![0.2; 4800], 0),
        (vec![0.0; 9600], 300),
        (vec![0.3; 4800], 900),
        (vec![0.0; 9600], 1200),
        (vec![0.4; 4800], 1800),
    ] {
        frames
            .send(AudioPacket {
                input: AudioInput::System,
                pcm,
                received: started + Duration::from_millis(time_ms),
            })
            .await
            .unwrap();
    }
    drop(frames);
    let overrun = AtomicBool::new(false);
    let draining = AtomicBool::new(true);
    let emit: SendEvent = Arc::new(|_| true);
    let receive = async {
        let mut sequences = Vec::new();
        while let Some(clip) = utterances.recv().await {
            sequences.push(clip.sequence);
        }
        sequences
    };
    let next_sequence = AtomicU64::new(0);
    let ((), sequences) = tokio::join!(
        collect(
            CaptureMode::Standard,
            &mut audio,
            &overrun,
            &draining,
            &next_sequence,
            clips,
            drafts,
            &emit
        ),
        receive,
    );
    assert_eq!(sequences, [1, 2, 3]);
}

#[tokio::test]
async fn both_inputs_keep_their_own_audio_when_callbacks_pause() {
    let (frames, mut audio) = mpsc::channel(8);
    let (clips, mut utterances) = mpsc::channel(4);
    let (drafts, _draft_rx) = mpsc::channel(2);
    let emit: SendEvent = Arc::new(|_| true);
    let overflow = AtomicBool::new(false);
    let probe = async move {
        let now = Instant::now();
        for _ in 0..10 {
            for (input, value) in [(AudioInput::Microphone, 0.2), (AudioInput::System, -0.2)] {
                frames
                    .send(AudioPacket {
                        input,
                        pcm: vec![value; 320],
                        received: now,
                    })
                    .await
                    .unwrap();
            }
        }
        // Keep both channels open. A paused capture may send no silence packets.
        let clips = tokio::time::timeout(Duration::from_millis(950), async {
            [
                utterances.recv().await.unwrap(),
                utterances.recv().await.unwrap(),
            ]
        })
        .await
        .unwrap();
        drop(frames);
        clips
    };
    let draining = AtomicBool::new(false);
    let next_sequence = AtomicU64::new(0);
    let ((), clips) = tokio::join!(
        collect(
            CaptureMode::Standard,
            &mut audio,
            &overflow,
            &draining,
            &next_sequence,
            clips,
            drafts,
            &emit
        ),
        probe
    );
    assert_eq!(clips[0].input, AudioInput::Microphone);
    assert_eq!(clips[1].input, AudioInput::System);
    assert!(clips[0].clip.pcm.iter().all(|&sample| sample > 0));
    assert!(clips[1].clip.pcm.iter().all(|&sample| sample < 0));
}

#[tokio::test]
#[ignore = "requires installed Whisper Small and Silero VAD"]
async fn speech_model_rejects_silence_and_steady_noise() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let mut recognizer = Recognizer::start(
        &root.join("engine/asr/whisper-live"),
        &root.join("models/whisper/ggml-small-q5_1.bin"),
        "en",
        None,
    )
    .await
    .unwrap();
    let hum: Vec<_> = (0..64_000)
        .map(|t| (800.0 * (t as f32 * std::f32::consts::TAU * 60.0 / 16000.0).sin()) as i16)
        .collect();
    assert!(recognizer
        .recognize(&vec![0; hum.len()], 0, None)
        .await
        .unwrap()
        .is_empty());
    assert!(recognizer
        .recognize(&hum, 0, None)
        .await
        .unwrap()
        .is_empty());
    recognizer.stop().await;
}

#[test]
fn preview_slots_do_not_displace_finals_and_a_dropped_boundary_cannot_be_reused() {
    let (finals, mut final_rx) = mpsc::channel(2);
    let (drafts, mut draft_rx) = mpsc::channel(1);
    let emit: SendEvent = Arc::new(|_| true);
    let mut queue = CaptionQueue {
        sender: &finals,
        previews: &drafts,
        emit: &emit,
        next_sequence: &AtomicU64::new(0),
        missed: false,
    };
    let mut span = CaptionSpan::default();
    let window = |from_ms| Utterance {
        pcm: vec![4; 320],
        last_voice: Instant::now(),
        from_ms,
        until_ms: Some(7500),
    };
    let input = AudioInput::System;
    queue.send(input, &mut span, window(0), ClipKind::Final);
    queue.send(input, &mut span, window(400), ClipKind::Preview);
    queue.send(input, &mut span, window(400), ClipKind::Final);
    assert!(!queue.missed);
    assert_eq!(draft_rx.try_recv().unwrap().sequence, 2);

    queue.send(input, &mut span, window(400), ClipKind::Final);
    assert!(queue.missed);
    assert_eq!(final_rx.try_recv().unwrap().sequence, 1);
    let last_delivered = final_rx.try_recv().unwrap().sequence;

    queue.send(input, &mut span, window(400), ClipKind::Final);
    let next = final_rx.try_recv().unwrap();
    assert_eq!(next.continued_from, Some(3));
    assert_ne!(next.continued_from, Some(last_delivered));
}

#[test]
fn pause_must_finish_before_resume_and_stop_cannot_be_reversed() {
    let (control, receiver) = watch::channel(SessionControl::Running);
    assert!(request_pause(&control, false).is_err());
    request_pause(&control, true).unwrap();
    assert_eq!(*receiver.borrow(), SessionControl::PauseRequested);
    assert!(request_pause(&control, false).is_err());

    control.send_replace(SessionControl::Paused);
    request_pause(&control, false).unwrap();
    assert_eq!(*receiver.borrow(), SessionControl::Running);

    request_pause(&control, true).unwrap();
    control.send_replace(SessionControl::Stopped);
    assert!(request_pause(&control, false).is_err());
    assert_eq!(*receiver.borrow(), SessionControl::Stopped);
}

#[test]
fn repeated_power_notifications_keep_the_session_paused_until_explicit_resume() {
    let dir = tempfile::tempdir().unwrap();
    let service = LiveTranslation::new(
        dir.path().join("worker"),
        dir.path().join("weights"),
        LiveHistory::new(dir.path().join("captions.sqlite3")),
    );
    let (control, state) = watch::channel(SessionControl::Running);
    *service.active.lock().unwrap() = Some((7, control.clone()));
    service.pause_for_sleep();
    assert_eq!(*state.borrow(), SessionControl::SleepRequested);
    assert!(service.set_paused(7, false).is_err());
    control.send_replace(SessionControl::SleepPaused);
    service.pause_for_sleep();
    assert_eq!(*state.borrow(), SessionControl::SleepPaused);
    service.set_paused(7, false).unwrap();
    assert_eq!(*state.borrow(), SessionControl::Running);
    service.stop(7);
    service.pause_for_sleep();
    assert_eq!(*state.borrow(), SessionControl::Stopped);
}

#[tokio::test]
#[ignore = "requires the local Qwen translation model and worker"]
async fn local_model_rechecks_seeded_live_translation_errors() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let core = AppCore::new(Some(EngineFiles {
        executable: root.join("engine/llama-server"),
        model: root.join("models/Qwen3.5-4B-Q4_K_M.gguf"),
    }));
    core.prepare_live_translation(None)
        .await
        .unwrap_or_else(|error| panic!("{}", error.message()));
    let glossary = LiveGlossary::parse("비슈케크 | Bishkek").unwrap();
    let regressions = [
        (
            "낮아서 dgx 스파크 한 대에도 돌거나 두 대에도 안정적으로 돌거나 이게 되니까 갑자기 사람들이",
            "It can't even run stably on a single DGX Spark unit, let alone two. That's why people suddenly",
            LiveDirection::KoreanToEnglish,
            false,
        ),
        (
            "승인을 받아야만 배포할 수 있습니다.",
            "We can deploy.",
            LiveDirection::KoreanToEnglish,
            true,
        ),
        (
            "한국은 지금 950만 원입니다.",
            "The price in Korea is currently 950,000 won.",
            LiveDirection::KoreanToEnglish,
            true,
        ),
    ];
    let earlier_probes = [
        (
            "가격을 28유로 낮춰 주세요.",
            "Reduce the price by 38 dollars.",
            LiveDirection::KoreanToEnglish,
        ),
        (
            "이 수하물은 12킬로그램입니다.",
            "This luggage weighs 12 grams.",
            LiveDirection::KoreanToEnglish,
        ),
        (
            "오류율은 12.5%입니다.",
            "The error rate is 15.5%.",
            LiveDirection::KoreanToEnglish,
        ),
        (
            "Set the limit at 50 kilograms.",
            "한도를 50그램으로 설정하세요.",
            LiveDirection::EnglishToKorean,
        ),
        (
            "비슈케크 여행은 다음 주입니다.",
            "The trip is next week.",
            LiveDirection::KoreanToEnglish,
        ),
        (
            "비슈케크는 올해 대회 주최 도시입니다.",
            "The host city this year is.",
            LiveDirection::KoreanToEnglish,
        ),
        (
            "비율은 25퍼센트입니다.",
            "The rate is 25%.",
            LiveDirection::KoreanToEnglish,
        ),
        (
            "가격은 28유로이고 배송비는 6유로입니다.",
            "Shipping is 6 euros and the price is 28 euros.",
            LiveDirection::KoreanToEnglish,
        ),
    ];
    for ((source, draft, direction), expected) in regressions
        .into_iter()
        .map(|(source, draft, direction, expected)| ((source, draft, direction), Some(expected)))
        .chain(earlier_probes.into_iter().map(|item| (item, None)))
    {
        let source_language = direction.source_language();
        let target_language = direction.target_language().unwrap();
        let (source, names) = glossary.apply(source, source_language, None);
        let check = Verification::new(
            &source,
            source_language,
            target_language,
            Some(&glossary),
            &names,
        );
        let first = check.review(draft);
        let repair_meaning = check.meaning_repair(&first);
        if !check.needs_revision(&first) && repair_meaning.is_none() {
            assert!(expected.is_none(), "Guard missed regression: {source}");
            eprintln!(
                "{}",
                serde_json::json!({"source":source,"draft":draft,"attempted":false})
            );
            continue;
        }
        let quantities = check.required_quantities(&first);
        let terms: Vec<_> = names
            .iter()
            .map(|name| (name.form(source_language), name.form(target_language)))
            .collect();
        let started = Instant::now();
        let response = tokio::time::timeout(
            Duration::from_secs(2),
            core.translate_live(
                TranslationRequest {
                    text: source.clone(),
                    direction: direction.translation().unwrap(),
                },
                LiveContext {
                    previous: &[],
                    glossary: &terms,
                    repair: Some(LiveRepair {
                        draft,
                        quantities: &quantities,
                        meaning: repair_meaning,
                    }),
                },
                None,
            ),
        )
        .await;
        let response = response
            .ok()
            .and_then(Result::ok)
            .map(|response| response.translation);
        let accepted = response.as_ref().is_some_and(|text| {
            let review = check.review(text);
            if repair_meaning.is_some() {
                check.accepts_meaning(&first, &review)
            } else {
                check.accepts(&first, &review)
            }
        });
        if expected == Some(true) {
            assert!(
                accepted,
                "4B repair did not pass for {source}: {response:?}"
            );
        }
        eprintln!(
            "{}",
            serde_json::json!({"source":source,"draft":draft,"attempted":true,
            "candidate":response,"accepted":accepted,"repair_ms":started.elapsed().as_millis()})
        );
    }
    core.shutdown().await;
}

#[tokio::test]
#[ignore = "requires the public Korean benchmark trace, Qwen 4B and llama-server"]
async fn korean_caption_replay_compares_a_boundary_with_its_next_preview() {
    use serde_json::{json, Value};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let path = std::env::var_os("MALIMANA_LIVE_CONTINUATION_TRACE")
        .expect("set MALIMANA_LIVE_CONTINUATION_TRACE");
    let trace = std::fs::read_to_string(path).unwrap();
    let events: Vec<Value> = trace
        .lines()
        .filter_map(|line| {
            line.get(line.find('{')?..)
                .and_then(|json| serde_json::from_str(json).ok())
        })
        .collect();
    let original = events
        .iter()
        .find(|event| event["sequence"] == 66 && event["kind"] == "original")
        .unwrap();
    let next_preview = events
        .iter()
        .find(|event| event["sequence"] == 67 && event["kind"] == "preview")
        .unwrap();
    let next_final = events
        .iter()
        .find(|event| event["sequence"] == 67 && event["kind"] == "original")
        .unwrap();
    let prior_preview = events
        .iter()
        .rev()
        .find(|event| event["sequence"] == 66 && event["kind"] == "preview")
        .unwrap();
    let cut = original["text"].as_str().unwrap();
    let continuation = next_preview["text"]
        .as_str()
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    assert_eq!(continuation, "못하고");
    assert!(
        cut.ends_with("워킹을")
            && prior_preview["text"]
                .as_str()
                .unwrap()
                .ends_with("워킹을 못하고")
    );
    assert_eq!(original["input"], next_preview["input"]);
    let previous = (64..=65)
        .map(|sequence| {
            let lookup = |kind| {
                events
                    .iter()
                    .find(|event| event["sequence"] == sequence && event["kind"] == kind)
                    .and_then(|event| event["text"].as_str())
                    .unwrap()
                    .to_owned()
            };
            (lookup("original"), lookup("translation"))
        })
        .collect::<Vec<_>>();
    let core = AppCore::new(Some(EngineFiles {
        executable: root.join("engine/llama-server"),
        model: root.join("models/Qwen3.5-4B-Q4_K_M.gguf"),
    }));
    let lease = core
        .prepare_live_translation(None)
        .await
        .map_err(|error| error.message())
        .unwrap();
    let translated = async |text: String| {
        core.translate_live(
            TranslationRequest {
                text,
                direction: Direction::KoreanToEnglish,
            },
            LiveContext {
                previous: &previous,
                glossary: &[],
                repair: None,
            },
            None,
        )
        .await
        .map_err(|error| error.message())
        .unwrap()
    };
    let old = translated(cut.to_owned()).await;
    let joined = translated(format!("{cut} {continuation}")).await;
    let after_first_sentence = joined
        .translation
        .split_once(". ")
        .map_or(joined.translation.as_str(), |(_, tail)| tail);
    let lower = after_first_sentence.to_lowercase();
    assert!(
        [
            "can't work",
            "cannot work",
            "don't work",
            "do not work",
            "doesn't work",
            "does not work",
            "doesn't function",
            "does not function",
            "didn't work",
            "did not work",
            "wouldn't work",
            "can't run",
            "cannot run"
        ]
        .iter()
        .any(|phrase| lower.contains(phrase)),
        "{}",
        joined.translation
    );
    let ms = |event: &Value| event["observed_ms"].as_u64().unwrap();
    eprintln!(
        "{}",
        json!({
            "cut": cut, "confirmed_continuation": continuation,
            "without_waiting": old.translation, "with_continuation": joined.translation,
            "wait_for_preview_ms": ms(next_preview) - ms(original),
            "wait_for_final_ms": ms(next_final) - ms(original),
            "retranslation_ms": joined.elapsed_ms,
        })
    );
    core.release_live_translation(lease).await;
    core.shutdown().await;
}

#[test]
fn registered_korean_names_tolerate_asr_spacing_but_not_embedded_words() {
    let dictionary = LiveGlossary::parse(
        "딥시크 | DeepSeek\n클로드 코드 | Claude Code | 클로드 코트\n서울랩 | Seoul Lab | 서울라보",
    )
    .unwrap();
    let (text, terms) = dictionary.apply(
        "딥 시크와 클로드코드, 클 로드  코트로 서울 라보가 2.5%를 확인했습니다.",
        "ko",
        None,
    );
    assert_eq!(
        text,
        "딥시크와 클로드 코드, 클로드 코드로 서울랩이 2.5%를 확인했습니다."
    );
    assert_eq!(terms.len(), 3);
    for unchanged in [
        "딥 시크릿",
        "딥시크서버",
        "A딥 시크",
        "딥\n시크",
        "Claude Codec",
        "클로드 코드값",
    ] {
        assert_eq!(dictionary.apply(unchanged, "ko", None).0, unchanged);
    }
    assert!(LiveGlossary::parse("딥시크 | DeepSeek\n딥 시크 | Other").is_err());
    assert_eq!(
        dictionary.apply("Claude Code 2.0", "en", None).0,
        "Claude Code 2.0"
    );
}

#[test]
fn correction_only_does_not_bias_the_decoder_and_flags_risky_retranslations() {
    let mut dictionary = LiveGlossary::parse("딥시크 | DeepSeek | 딥식").unwrap();
    dictionary.suppress_prompt = true;
    assert!(dictionary.prompt("ko").is_none());
    assert_eq!(
        dictionary.apply("딥식이나 딥 시크", "ko", None).0,
        "딥시크나 딥시크"
    );
    for (source, draft) in [
        ("딥시크는 실행할 수 없습니다.", "DeepSeek can run."),
        ("딥시크를 확인하세요.", "Please check Deep look."),
        ("금액은 50달러입니다.", "The price is 500 dollars."),
        ("성장률은 2.5%입니다.", "We saw growth."),
    ] {
        assert!(
            dictionary
                .verify_refinement(source, draft, "ko", "en")
                .1
                .is_some(),
            "{source} -> {draft}"
        );
    }
    assert!(dictionary
        .verify_refinement("딥시크를 사용합니다.", "We use DeepSeek.", "ko", "en")
        .1
        .is_none());
}

#[test]
fn registration_checks_the_actual_selection_and_korean_boundaries() {
    let source = "딥시크와 딥식당";
    assert!(LiveTranslation::preview_glossary(
        "딥시크 | DeepSeek | 딥식",
        source,
        LiveDirection::KoreanToEnglish,
        "딥식"
    )
    .is_err());
    let book = LiveGlossary::parse("딥시크 | DeepSeek\n쎄미 | Semi | 세미").unwrap();
    assert_eq!(
        book.apply("딥 시크라는 세미나", "ko", None).0,
        "딥시크라는 세미나"
    );
}

#[test]
fn meeting_refinements_flag_misleading_names_and_vote_meaning() {
    let glossary = LiveGlossary::parse("").unwrap();
    for (source, draft) in [
        (
            "위원회에서 원안 가결하였습니다.",
            "We look forward to the bill being passed.",
        ),
        ("부결되었습니다.", "It will be rejected."),
        ("가결되지 않았습니다.", "The motion passed."),
        ("안건이 통과되었습니다.", "The motion was rejected."),
        (
            "안건이 가결되었습니다.",
            "The bill is expected to be approved.",
        ),
        (
            "전라남도 유통분쟁조정위원회",
            "Gyeongnam Province Distribution Committee",
        ),
        (
            "투표 결과 제석원 42명",
            "The vote of Member Je Seokwon, 42 members",
        ),
        (
            "기권 2명으로 가결되었습니다.",
            "The motion passed with 2 ad askers.",
        ),
        ("찬성 38명, 반대 1명", "38 against and 1 in favor"),
        ("의사일정 제3항", "Agenda item 4"),
        (
            "의사일정 제3항부터 5항까지",
            "Agenda items, Item 5 through Item 3",
        ),
        (
            "찬성 38명으로 가결되었습니다.",
            "It was not passed with 38 in favor.",
        ),
        (
            "재석 41명, 찬성 38명",
            "Item 41 received 38 votes in favor.",
        ),
        ("경남도청", "Jeonnam Provincial Government"),
        (
            "반대 2명으로 부결되었습니다.",
            "The motion passed with 2 against.",
        ),
        ("오늘 표결을 시작합니다.", "I'm sorry. Voting begins today."),
    ] {
        assert!(
            glossary
                .verify_refinement(source, draft, "ko", "en")
                .1
                .is_some(),
            "{source} -> {draft}"
        );
    }
    for (source, draft) in [
        ("전라남도 위원회", "South Jeolla Province Committee"),
        ("전남도청", "Jeonnam Provincial Government"),
        ("의사일정 제3항", "Agenda Item 3"),
        (
            "의사일정 제1항부터 2항까지",
            "Agenda items, Item 1 and Item 2",
        ),
        ("재석 41명, 찬성 38명", "41 members present, 38 in favor"),
        (
            "기권 2명으로 가결되었습니다.",
            "The motion passed with 2 abstentions.",
        ),
        (
            "38명 중 찬성 36명, 기권 2명",
            "36 in favor and 2 abstentions out of 38 members",
        ),
        (
            "회의에서 기권 방법을 설명했습니다.",
            "The meeting explained how to abstain.",
        ),
    ] {
        assert!(
            glossary
                .verify_refinement(source, draft, "ko", "en")
                .1
                .is_none(),
            "{source} -> {draft}"
        );
    }
    assert!(glossary
        .verify_refinement("North Gyeongsang Province", "전라남도", "en", "ko")
        .1
        .is_some());
}

#[tokio::test]
async fn caption_accuracy_withholds_clear_reversals_but_keeps_the_source() {
    for (direction, source, target, problem) in [
        (
            LiveDirection::KoreanToEnglish,
            "예산을 승인하지 않았습니다.",
            "We approved the budget.",
            true,
        ),
        (
            LiveDirection::EnglishToKorean,
            "The payment was not completed.",
            "결제가 완료되었습니다.",
            true,
        ),
        (
            LiveDirection::EnglishToKorean,
            "We have approved the proposal.",
            "제안이 승인되지 않았습니다.",
            true,
        ),
        (
            LiveDirection::KoreanToEnglish,
            "아직 검토가 끝나지 않았습니다.",
            "The review is complete.",
            true,
        ),
        (
            LiveDirection::KoreanToEnglish,
            "변경에 동의합니다.",
            "I do not agree with the change.",
            true,
        ),
        (
            LiveDirection::KoreanToEnglish,
            "이 기능은 지원하지 않습니다.",
            "This feature is supported.",
            true,
        ),
        (
            LiveDirection::KoreanToEnglish,
            "회의가 취소되었습니다.",
            "The meeting was not cancelled.",
            true,
        ),
        (
            LiveDirection::KoreanToEnglish,
            "제안은 부결되었습니다.",
            "The proposal was approved.",
            true,
        ),
        (
            LiveDirection::EnglishToKorean,
            "We didn't approve this plan.",
            "이 계획은 아직 승인되지 않았습니다.",
            false,
        ),
        (
            LiveDirection::KoreanToEnglish,
            "승인이 필요하지 않습니다.",
            "No approval is required.",
            false,
        ),
        (
            LiveDirection::KoreanToEnglish,
            "결제는 완료됐지만 배포하지 않았습니다.",
            "Payment is complete, but we did not deploy.",
            false,
        ),
        (
            LiveDirection::EnglishToKorean,
            "Was the plan approved?",
            "계획이 승인되지 않았나요?",
            false,
        ),
        (
            LiveDirection::KoreanToEnglish,
            "계획을 승인한 것은 아닙니다.",
            "We did not approve the plan.",
            false,
        ),
        (
            LiveDirection::EnglishToKorean,
            "The plan was not only approved but also funded.",
            "계획이 승인되었고 예산도 확보됐습니다.",
            false,
        ),
        (
            LiveDirection::EnglishToKorean,
            "We approved A but did not approve B.",
            "A는 승인했고 B는 승인하지 않았습니다.",
            false,
        ),
    ] {
        let core = AppCore::new(None);
        let dir = tempfile::tempdir().unwrap();
        let history = LiveHistory::new(dir.path().join("sample.sqlite3"));
        let recording = Recording::begin(&history, CaptureSource::System, direction, None, None)
            .await
            .unwrap();
        let observed = Arc::new(Mutex::new(vec![]));
        let stream = observed.clone();
        let emit: SendEvent = Arc::new(move |event| {
            stream.lock().unwrap().push(event);
            true
        });
        let mut writer = CaptionWriter::new(&core, direction, None, Some(&recording), &emit);
        writer
            .write(
                Caption {
                    sequence: 1,
                    input: AudioInput::System,
                    original: source.into(),
                    translation: Some(target.into()),
                    end: Instant::now(),
                },
                || false,
            )
            .await
            .unwrap();
        recording.finish(false).await.unwrap();
        let result = serde_json::to_value(history.open(recording.id()).unwrap()).unwrap();
        let row = &result["captions"][0];
        assert_eq!(row["original"], source);
        assert_eq!(
            row["translation"].is_null(),
            problem,
            "{source} -> {target}"
        );
        let events = observed.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(
            matches!(events[1], SubtitleEvent::TranslationUnavailable { .. }),
            problem
        );
        if problem {
            assert!(row["translation_error"].as_str().unwrap().contains("원문"));
        } else {
            assert_eq!(row["translation"], target);
        }
    }
}

#[test]
fn caption_accuracy_calendar_clock_and_money_match_values_in_both_directions() {
    let glossary =
        LiveGlossary::parse("이서연 | Seoyeon Lee | 이서영\n에코랩 | Echo Labs\n큐엠 4 | QM 4")
            .unwrap();
    for (ko, en) in [
        (
            "회의는 2027년 3월 12일 오후 3시 30분입니다.",
            "The meeting is on March 12, 2027 at 3:30 PM.",
        ),
        (
            "4월 8일 오전 12시에 시작해요.",
            "It starts at 00:00 on 8 April.",
        ),
        (
            "7월 15일 오후 두 시 반에 만나요.",
            "See you on July 15th at 14:30.",
        ),
        (
            "월요일 14:05에 시작합니다.",
            "We start on Monday at 2:05 p.m.",
        ),
        (
            "2026-12-18 오후 12시까지 납부하세요.",
            "Please pay by 12 PM on December 18, 2026.",
        ),
        (
            "가격은 3억 5천만 원입니다.",
            "The amount is KRW 350,000,000.",
        ),
        (
            "예산은 1억5000만원입니다.",
            "The budget is 150 million won.",
        ),
        ("비용은 1,250달러입니다.", "The cost is USD 1,250."),
        ("비용은 9.5만 원입니다.", "The price is 95,000 won."),
        (
            "이서연은 에코랩에서 큐엠 4를 사용합니다.",
            "Seoyeon Lee uses QM 4 at Echo Labs.",
        ),
        (
            "거리는 2킬로미터이고 30분이 걸립니다.",
            "The distance is 2,000 meters and it takes half an hour (30 minutes).",
        ),
    ] {
        for (a, b, from, to) in [(ko, en, "ko", "en"), (en, ko, "en", "ko")] {
            let (_, warning) = glossary.verify_refinement(a, b, from, to);
            assert_eq!(warning, None, "valid pair {a} -> {b}");
        }
    }
    for (ko, en, label) in [
        (
            "회의는 2027년 3월 12일입니다.",
            "The meeting is March 13, 2027.",
            "날짜",
        ),
        ("다음 주 금요일입니다.", "It is next Thursday.", "요일"),
        (
            "일정은 2027-03-12입니다.",
            "The date is 2027-12-03.",
            "날짜",
        ),
        ("오후 3시 30분에 만나요.", "Meet at 3:30 a.m.", "시각"),
        ("일정은 14:05입니다.", "It is at 14:50.", "시각"),
        ("회의는 8월 15일입니다.", "We will meet later.", "날짜"),
        (
            "가격은 3억 5천만 원입니다.",
            "The price is 305 million won.",
            "금액",
        ),
        (
            "예산은 1억5000만원입니다.",
            "The budget is 150 million dollars.",
            "금액",
        ),
        (
            "최종 요금은 5,000원입니다.",
            "The fee is 50,000 won.",
            "금액",
        ),
        (
            "이서연이 에코랩을 방문합니다.",
            "Seoyeon Lee visits Eco Club.",
            "등록 용어",
        ),
        ("성장률은 2.5%입니다.", "Growth is 25 percent.", "숫자"),
    ] {
        let (_, warning) = glossary.verify_refinement(ko, en, "ko", "en");
        assert!(
            warning.as_deref().is_some_and(|w| w.contains(label)),
            "{ko} -> {en} expected {label}, got {warning:?}"
        );
    }
}

#[test]
fn caption_accuracy_compares_registered_people_and_technical_names_without_guessing() {
    let glossary = LiveGlossary::parse(
        "이서연 | Seoyeon Lee | 이서영\n에코랩 | Echo Labs | 에코 랩\n시제품 | Prototype",
    )
    .unwrap();
    for (ko, en, expected) in [
        (
            "이서연이 에코랩에 갑니다.",
            "Mina visits Echo Labs.",
            "Seoyeon Lee",
        ),
        (
            "에코랩이 API를 배포합니다.",
            "Echo Labs will release the SDK.",
            "API",
        ),
        (
            "에코랩 버전 v2.4를 확인하세요.",
            "Check Echo Labs version v2.5.",
            "v2.4",
        ),
        (
            "금액은 2억 3천만 원입니다.",
            "The amount is KRW 23,000,000.",
            "금액",
        ),
        (
            "이서연이 에코랩에 갑니다.",
            "Seoyeon Lee visits Echo Labs.",
            "",
        ),
        (
            "시제품은 2시간이 걸립니다.",
            "The prototype will take 120 minutes.",
            "",
        ),
        ("API와 PDF를 확인했습니다.", "We checked PDF and API.", ""),
        (
            "작업은 완료되지 않았습니다.",
            "The work is not yet complete.",
            "",
        ),
        (
            "기능을 지원하지 않습니다.",
            "Support for the feature is unavailable.",
            "",
        ),
        (
            "배포가 완료됐습니다.",
            "The deployment is no longer incomplete.",
            "",
        ),
        ("이미 결제를 했습니다.", "The balance is now paid.", ""),
    ] {
        let (_, warning) = glossary.verify_refinement(ko, en, "ko", "en");
        assert!(
            if expected.is_empty() {
                warning.is_none()
            } else {
                warning.as_deref().is_some_and(|w| w.contains(expected))
            },
            "{ko} -> {en}: {warning:?}"
        );
    }
}

#[test]
fn caption_accuracy_uses_clauses_not_a_standalone_negative_word() {
    for (ko, en) in [
        (
            "승인하지 않았습니다.",
            "This request has not yet been approved.",
        ),
        (
            "이 제품은 결제 기능을 지원하지 않습니다.",
            "Support for payments is unavailable.",
        ),
        (
            "작업이 완료되지 않았습니다.",
            "There is more work to complete.",
        ),
        ("아직 지급하지 않았습니다.", "There is an unpaid balance."),
        (
            "이용에 동의합니다.",
            "I agree, and do not require a receipt.",
        ),
        (
            "제안을 승인했습니다.",
            "We could not wait, so we approved the proposal.",
        ),
        (
            "출시를 취소하지 않았습니다.",
            "The decision not to cancel the launch stands.",
        ),
        ("아직 완성되지 않았습니다.", "The job is far from complete."),
    ] {
        assert_eq!(polarity::conflict(ko, en, "ko"), None, "{ko} -> {en}");
    }
    for (ko, en) in [
        ("변경안에 동의합니다.", "We do not agree to the change."),
        ("결제가 완료되지 않았습니다.", "The payment was completed."),
        ("승인되지 않았습니다.", "We have approved it."),
    ] {
        assert!(polarity::conflict(ko, en, "ko").is_some(), "{ko} -> {en}");
    }
}

#[test]
fn caption_accuracy_checks_payment_frequency_and_month_names_without_overblocking() {
    let dictionary = LiveGlossary::default();
    for (ko, en, issue) in [
        (
            "월 300만 원입니다.",
            "It costs 30 million won a month.",
            true,
        ),
        (
            "월 300만 원입니다.",
            "It costs 3 million won per month.",
            false,
        ),
        (
            "요금은 시간당 60유로입니다.",
            "The fee is one euro a minute.",
            false,
        ),
        (
            "매달 250만 원입니다.",
            "The cost is KRW 25 million per month.",
            true,
        ),
        (
            "가격은 20분에 30유로입니다.",
            "The rate is 90 euros per hour.",
            false,
        ),
    ] {
        let warning = dictionary.verify_refinement(ko, en, "ko", "en").1;
        assert_eq!(warning.is_some(), issue, "{ko} -> {en} {warning:?}");
    }
    assert!(polarity::conflict(
        "이 기능은 지원되지 않습니다.",
        "This feature lacks support.",
        "ko"
    )
    .is_none());
    assert!(
        polarity::conflict("5월에 승인하지 않았습니다.", "We approved it in May.", "ko").is_some()
    );
    assert!(polarity::conflict("승인하지 않았습니다.", "We may approve it.", "ko").is_none());
}

#[test]
fn caption_accuracy_understands_spoken_hour_with_dot_only_when_meridiem_is_explicit() {
    let glossary = LiveGlossary::default();
    let check = |en: &str, ko: &str| glossary.verify_refinement(en, ko, "en", "ko").1;
    assert_eq!(
        check("March 12 at 2.30pm.", "3월 12일 오후 2시 30분입니다."),
        None
    );
    assert!(check("At 2.30pm.", "오전 2시 30분입니다.")
        .unwrap()
        .contains("시각"));
    assert_eq!(check("The price is $2.30.", "가격은 2.30달러입니다."), None);
    assert!(check("The price is $2.30.", "가격은 2.03달러입니다.")
        .unwrap()
        .contains("금액"));
}
