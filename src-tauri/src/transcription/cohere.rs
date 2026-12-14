use super::{FileLanguage, Language, Offsets, WhisperOutput, WhisperSegment};
use serde::Deserialize;

pub(crate) const MODEL: &str = "cohere-transcribe-2-q8_0.gguf";
pub(crate) const WORKER_FILES: &[&str] = &["crispasr", "libc2pa_c.dylib"];
const PAUSE_MS: u64 = 450;
const TARGET_SEGMENT_MS: u64 = 8000;
const OPTIONS: &[&str] = &[
    "-t",
    "4",
    "--lid-backend",
    "off",
    "--transcript-mode",
    "verbatim",
    "-ojf",
];

#[derive(Deserialize)]
struct CrispOutput {
    crispasr: Language,
    transcription: Vec<TimedSegment>,
}

#[derive(Deserialize)]
struct TimedSegment {
    #[serde(flatten)]
    segment: WhisperSegment,
    #[serde(default)]
    words: Vec<WhisperSegment>,
}

pub(super) fn arguments(language: FileLanguage) -> impl Iterator<Item = &'static str> {
    ["--backend", "cohere_v2", "-l", language.code()]
        .into_iter()
        .chain(OPTIONS.iter().copied())
}

pub(super) fn settings(language: FileLanguage) -> String {
    format!(
        "{}; split on sentence, {PAUSE_MS} ms pause or {TARGET_SEGMENT_MS} ms span",
        arguments(language).collect::<Vec<_>>().join(" ")
    )
}

pub(super) fn parse_output(bytes: &[u8]) -> Result<WhisperOutput, serde_json::Error> {
    let raw: CrispOutput = serde_json::from_slice(bytes)?;
    Ok(WhisperOutput {
        settings: None,
        result: raw.crispasr,
        transcription: raw
            .transcription
            .into_iter()
            .flat_map(split_segment)
            .collect(),
    })
}

fn split_segment(input: TimedSegment) -> Vec<WhisperSegment> {
    let TimedSegment { segment, words } = input;
    if words.is_empty()
        || !segment
            .text
            .split_whitespace()
            .eq(words.iter().map(|w| w.text.trim()))
    {
        return vec![segment];
    }
    let mut last_end = segment.offsets.from;
    for word in &words {
        if word.offsets.from < last_end
            || word.offsets.to < word.offsets.from
            || word.offsets.to > segment.offsets.to
        {
            return vec![segment];
        }
        last_end = word.offsets.to;
    }

    let mut segments = Vec::new();
    let mut first = 0;
    for (i, word) in words.iter().enumerate() {
        let from = words[first].offsets.from;
        let to = word.offsets.to;
        let pause = words
            .get(i + 1)
            .is_none_or(|next| next.offsets.from - to >= PAUSE_MS);
        let sentence_end = word
            .text
            .trim_end()
            .ends_with(['.', '!', '?', '。', '！', '？']);
        if to > from && (pause || sentence_end || to - from >= TARGET_SEGMENT_MS) {
            segments.push(WhisperSegment {
                offsets: Offsets { from, to },
                text: words[first..=i]
                    .iter()
                    .map(|w| w.text.trim())
                    .collect::<Vec<_>>()
                    .join(" "),
            });
            first = i + 1;
        }
    }
    // Keep the engine's full text if some words cannot form valid playback spans.
    if first != words.len() {
        return vec![segment];
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_complete_mixed_text_at_timed_sentence_boundaries() {
        let raw = r#"{"crispasr":{"language":"auto"},"transcription":[
          {"offsets":{"from":100,"to":2400},"text":"API를 쓰면 안 돼. Try again.","words":[
            {"offsets":{"from":100,"to":400},"text":"API를"},
            {"offsets":{"from":400,"to":650},"text":"쓰면"},
            {"offsets":{"from":650,"to":800},"text":"안"},
            {"offsets":{"from":800,"to":1100},"text":"돼."},
            {"offsets":{"from":1400,"to":1900},"text":"Try"},
            {"offsets":{"from":1900,"to":2400},"text":"again."}
          ]}
        ]}"#;
        let output = parse_output(raw.as_bytes()).unwrap();
        assert_eq!(output.result.language, "auto");
        let rows = output.transcription;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].text, "API를 쓰면 안 돼.");
        assert_eq!(rows[0].offsets.to, 1100);
        assert_eq!(rows[1].offsets.from, 1400);
        assert_eq!(rows[1].text, "Try again.");
    }

    #[test]
    fn preserves_full_text_if_word_alignment_is_incomplete() {
        let raw = r#"{"crispasr":{"language":"auto"},"transcription":[
          {"offsets":{"from":100,"to":1200},"text":"API를 쓰면 안 돼.","words":[
            {"offsets":{"from":100,"to":400},"text":"API를"}
          ]}
        ]}"#;
        let output = parse_output(raw.as_bytes()).unwrap();
        assert_eq!(output.transcription.len(), 1);
        assert_eq!(output.transcription[0].text, "API를 쓰면 안 돼.");
        assert_eq!(output.transcription[0].offsets.to, 1200);
    }
}
