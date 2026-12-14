//! Text reconciliation for bounded, overlapping recognition windows.

use super::glossary::LiveGlossary;
use regex::Regex;
use std::sync::LazyLock;

static CAPTION_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\S+").unwrap());

#[derive(Default)]
pub(super) struct Preview {
    sequence: u64,
    previous: String,
    pub(super) first_seen_samples: usize,
}

impl Preview {
    pub(super) fn unchanged_since(&self, sequence: u64, text: &str) -> Option<usize> {
        (self.sequence == sequence && self.previous == text).then_some(self.first_seen_samples)
    }

    pub(super) fn stable_sentence(&self, sequence: u64, text: &str) -> Option<usize> {
        self.unchanged_since(sequence, text)
            .filter(|_| text.ends_with("니다.") && text.split_whitespace().count() >= 2)
    }

    pub(super) fn advance(&mut self, sequence: u64, text: &str) -> Option<String> {
        let text = text.trim();
        if (self.sequence != sequence && text.is_empty())
            || (self.sequence == sequence && self.previous == text)
        {
            return None;
        }
        self.sequence = sequence;
        self.previous = text.to_owned();
        Some(self.previous.clone())
    }
}

// On a full Whisper window the timestamped decode can collapse to a
// single Korean word. A preview alone must never become a saved caption.
#[derive(Default)]
pub(super) struct KoreanWindow {
    sequence: u64,
    numeric_preview: String,
}
impl KoreanWindow {
    pub(super) fn observe(&mut self, sequence: u64, text: &str) {
        if sequence != self.sequence {
            self.sequence = sequence;
            self.numeric_preview.clear();
        }
        if text.len() <= 512
            && text.split_whitespace().count() >= 6
            && text.bytes().any(|b| b.is_ascii_digit())
        {
            self.numeric_preview.clear();
            self.numeric_preview.push_str(text);
        }
    }
    pub(super) fn collapsed(&self, sequence: u64, text: &str) -> bool {
        let word = text.trim_end_matches(['.', ',', '!', '?', '。']);
        self.sequence == sequence
            && !self.numeric_preview.is_empty()
            && (2..=5).contains(&word.chars().count())
            && word.chars().all(|c| matches!(c, '가'..='힣'))
            && self
                .numeric_preview
                .split_whitespace()
                .any(|part| part.starts_with(word))
    }
    pub(super) fn confirmed_prefix<'a>(&self, retry: &'a str) -> Option<&'a str> {
        if self.numeric_preview.is_empty() || retry.len() > 768 {
            return None;
        }
        let expected = comparison_key(&self.numeric_preview);
        // Return a span of the second decode, never a reconstructed string.
        // Do not cut a number or a compound word, or publish the unconfirmed
        // continuation that will also appear in the next window.
        for word in CAPTION_WORD.find_iter(retry) {
            let prefix = &retry[..word.end()];
            let key = comparison_key(prefix);
            if key == expected {
                return Some(prefix);
            }
            if !expected.starts_with(&key) {
                break;
            }
        }
        None
    }
}

pub(super) type WordTime = (u32, u32);
pub(super) const EDGE_WORDS: usize = 12;
pub(super) const TIME_TOLERANCE_MS: u32 = 240;

// Times are in the same coordinate system (milliseconds from the new window).
// Match a complete interval, never two isolated similar words far apart.
fn aligned(left: &[WordTime], right: &[WordTime]) -> bool {
    let valid = |span: &[WordTime]| {
        !span.is_empty()
            && span.iter().all(|(s, e)| s < e)
            && span
                .windows(2)
                .all(|w| w[0].0 <= w[1].0 && w[0].1 <= w[1].1)
    };
    if !valid(left) || !valid(right) {
        return false;
    }
    let ((a, b), (c, d)) = (
        (left[0].0, left[left.len() - 1].1),
        (right[0].0, right[right.len() - 1].1),
    );
    if a.max(c) >= b.min(d) || b.abs_diff(d) > TIME_TOLERANCE_MS {
        return false;
    }
    // The first word in the new window may be a clipped suffix.
    if a.abs_diff(c) > TIME_TOLERANCE_MS && !(a < c && c < left[0].1) {
        return false;
    }
    if left.len() == right.len() {
        return left.iter().zip(right).all(|(&(start, end), &(s, e))| {
            start.abs_diff(s) <= TIME_TOLERANCE_MS && end.abs_diff(e) <= TIME_TOLERANCE_MS
                || start.max(s) < end.min(e)
        });
    }
    true
}

fn one_disagreement(left: &str, right: &str) -> bool {
    // This check only raises a review hint. Never delete an approximate match.
    let (a, b) = (left.chars().count(), right.chars().count());
    if a.min(b) < 5 || a.abs_diff(b) > 1 {
        return false;
    }
    if a == b {
        return left
            .chars()
            .zip(right.chars())
            .filter(|(l, r)| l != r)
            .take(2)
            .count()
            == 1;
    }
    let prefix = left
        .chars()
        .zip(right.chars())
        .take_while(|(l, r)| l == r)
        .count();
    let suffix = left
        .chars()
        .rev()
        .zip(right.chars().rev())
        .take_while(|(l, r)| l == r)
        .count();
    prefix + suffix >= a.min(b)
}

#[derive(Default)]
pub(super) struct Boundary<'a> {
    prior: Vec<WordTime>,
    previous: String,
    deferred: String,
    // Never attach a cropped vote label to a different count in the next window.
    pending_count: Option<(String, String)>,
    glossary: Option<&'a LiveGlossary>,
}

impl<'a> Boundary<'a> {
    pub(super) fn new(glossary: Option<&'a LiveGlossary>) -> Self {
        Self {
            glossary,
            ..Self::default()
        }
    }

    pub(super) fn timed_join(
        &self,
        text: &str,
        continued: bool,
        head: &[WordTime],
    ) -> (String, bool) {
        self.join_window(text, continued, Some(head))
    }

    pub(super) fn remember_tail(&mut self, tail: Vec<WordTime>) {
        self.prior = tail;
    }

    pub(super) fn join(&self, text: &str, continued: bool) -> String {
        self.join_window(text, continued, None).0
    }

    fn join_window(
        &self,
        text: &str,
        continued: bool,
        times: Option<&[WordTime]>,
    ) -> (String, bool) {
        if !continued {
            return (text.into(), false);
        }
        if text.trim().is_empty() {
            return (self.deferred.clone(), false);
        }
        let words: Vec<_> = CAPTION_WORD.find_iter(text).collect();
        let spans = |text: &str| {
            self.glossary
                .map_or_else(Vec::new, |glossary| glossary.term_spans(text, "ko"))
        };
        let right_terms = spans(text);
        // Compare registered aliases without adding their punctuation to the raw caption.
        let key = |text: &str| match self.glossary {
            Some(glossary) => comparison_key(&glossary.apply(text, "ko", None).0),
            None => comparison_key(text),
        };
        let previous_words: Vec<_> = CAPTION_WORD.find_iter(&self.previous).collect();
        let previous_terms = spans(&self.previous);
        let tails: Vec<_> = previous_words
            .iter()
            .rev()
            .take(EDGE_WORDS)
            .enumerate()
            .filter(|(_, w)| {
                !previous_terms
                    .iter()
                    .any(|t| t.start < w.start() && w.start() < t.end)
            })
            .map(|(i, w)| (i + 1, w.start(), key(&self.previous[w.start()..])))
            .filter(|(_, _, s)| !s.is_empty())
            .collect();
        let mut repeated = 0;
        let mut check = false;
        let limit = times.map_or(EDGE_WORDS, |head| head.len().min(EDGE_WORDS));
        'head: for (index, word) in words.iter().take(limit).enumerate().rev() {
            let n = index + 1;
            let end = word.end();
            if right_terms.iter().any(|t| t.start < end && end < t.end) {
                continue;
            }
            let head = &text[..end];
            if times.is_some()
                && self.deferred.is_empty()
                && self.previous.ends_with(['.', '!', '?', '。', '！', '？'])
                && head.ends_with(['.', '!', '?', '。', '！', '？'])
                && (n <= 2 || self.previous.trim() == head.trim())
            {
                continue;
            }
            let candidate = key(head);
            for (count, start, prior_key) in &tails {
                if let Some(clock) = times {
                    let Some(i) = self.prior.len().checked_sub(*count) else {
                        continue;
                    };
                    if !aligned(&self.prior[i..], &clock[..n]) {
                        continue;
                    }
                    if n >= 2 && *count >= 2 && one_disagreement(prior_key, &candidate) {
                        // A separate one-syllable word can start the next phrase.
                        // Keep that word and try the preceding complete word boundary.
                        let extension = candidate.starts_with(prior_key)
                            && key(&text[..words[index - 1].end()]) == *prior_key;
                        if !extension {
                            check = true;
                        }
                    }
                    if *count == n
                        && n > 1
                        && n < words.len()
                        // The previous complete term remains visible. Never split a multiword alias.
                        && !previous_terms.iter().any(|t| t.end > previous_words[previous_words.len()-n].end())
                        && !right_terms.iter().any(|t| t.start < end)
                    {
                        use super::cohere_korean::{clipped_suffix, Suffix};
                        match clipped_suffix(&self.previous[*start..], head) {
                            Suffix::Repeated => {
                                repeated = n;
                                break 'head;
                            }
                            Suffix::Review => check = true,
                            Suffix::Different => {}
                        }
                    }
                }
                if *prior_key == candidate {
                    repeated = n;
                    break 'head;
                }
            }
            if check {
                break;
            }
        }
        let suffix = words[repeated..]
            .iter()
            .map(|word| word.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let suffix = match &self.pending_count {
            Some((label, expected)) if suffix.starts_with(expected) => format!("{label} {suffix}"),
            _ => suffix,
        };
        let joined = if self.deferred.is_empty() {
            suffix
        } else if suffix.is_empty() {
            self.deferred.clone()
        } else {
            format!("{} {suffix}", self.deferred)
        };
        (joined, check && repeated == 0 && self.deferred.is_empty())
    }

    pub(super) fn finish_recovered(&mut self, prefix: &str, retry: &str) -> String {
        static FIRST_COUNT: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^\d[\d,]{0,15}\s*[명표]").unwrap());
        if let Some((head, label)) = prefix.rsplit_once(char::is_whitespace) {
            if matches!(label, "찬성" | "반대" | "기권" | "재석") {
                let published = self.finish(head.trim_end().into(), true);
                // Remember the next number as a cross-check, never as evidence.
                // Only a confirmed following caption can supply its value.
                let tail = retry.strip_prefix(prefix).unwrap_or("").trim_start();
                self.pending_count = FIRST_COUNT
                    .find(tail)
                    .map(|n| (label.to_owned(), n.as_str().to_owned()));
                return published;
            }
        }
        self.finish(prefix.to_owned(), true)
    }

    pub(super) fn finish(&mut self, text: String, rollover: bool) -> String {
        self.prior.clear();
        self.pending_count = None;
        if !rollover {
            self.previous.clear();
            self.deferred.clear();
            return text;
        }
        let split = text.char_indices().rev().find_map(|(at, punctuation)| {
            if !matches!(
                punctuation,
                ',' | ';' | '.' | '?' | '!' | '。' | '？' | '！'
            ) {
                return None;
            }
            let end = at + punctuation.len_utf8();
            let prefix = &text[..end];
            let suffix = &text[end..];
            // A short fragment after a sentence break still has audio in
            // the next window. Keep it with the next sentence.
            let last_word = text[..at].split_whitespace().next_back()?;
            let tail_words = suffix.split_whitespace().count();
            let is_short_clause = if punctuation == ',' {
                let connector = suffix.split_whitespace().next().unwrap_or_default();
                (2..=8).contains(&tail_words)
                    && [
                        "and",
                        "but",
                        "because",
                        "unless",
                        "although",
                        "while",
                        "so",
                        "다만",
                        "그리고",
                        "하지만",
                        "그러나",
                        "그래서",
                        "반면",
                    ]
                    .iter()
                    .any(|word| connector.eq_ignore_ascii_case(word))
                    && !suffix
                        .trim_end()
                        .ends_with(['.', '!', '?', '。', '！', '？'])
            } else {
                (1..=5).contains(&tail_words)
            };
            (suffix.starts_with(char::is_whitespace)
                && is_short_clause
                && prefix.split_whitespace().count() >= 4
                && !(punctuation == '.' && last_word.is_ascii() && last_word.len() <= 3))
                .then_some(end)
        });
        let end = split.unwrap_or(text.len());
        self.deferred = text[end..].trim().to_owned();
        let published = text[..end].to_owned();
        self.previous = text;
        published
    }
}

// A number, sign, decimal separator, currency or identifier punctuation is
// evidence. Only ordinary sentence endings and ASR spacing may be discarded.
pub(super) fn comparison_key(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let mut key = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        // A period at a word boundary is not a decimal point. Do not join two
        // separate numeric tokens into a new number when ignoring ASR spacing.
        if key.ends_with(|c: char| c.is_ascii_digit())
            && word.starts_with(|c: char| c.is_ascii_digit())
        {
            key.push(' ');
        }
        let word = word.trim_end_matches(['.', ',', '!', '?', '。', '？', '！', ';']);
        // Capitalization can change a unit (MB vs Mb) or product code.
        if word.chars().any(|c| c.is_ascii_digit())
            || word
                .chars()
                .filter(char::is_ascii_uppercase)
                .take(2)
                .count()
                == 2
        {
            key.extend(word.nfc());
        } else {
            key.extend(word.nfc().flat_map(char::to_lowercase));
        }
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    // Equal intervals represent a multi-word segment returned as one token.
    impl Boundary<'_> {
        fn join_cohere(&mut self, text: &str, continued: bool, count: usize) -> String {
            self.remember_tail(vec![(400, 1300); EDGE_WORDS]);
            self.timed_join(text, continued, &vec![(400, 1300); count])
                .0
        }
    }

    #[test]
    fn korean_rollover_requires_independent_confirmation_before_restoring_a_number() {
        let mut window = KoreanWindow::default();
        let preview = "투표를 종료하겠습니다. 의사일정 제2항에 대한 투표 결과 재석은 41명 중 찬성";
        window.observe(29, preview);
        window.observe(29, "투표");
        assert!(window.collapsed(29, "투표"));
        assert!(!window.collapsed(28, "투표"));
        assert!(!window.collapsed(29, ""));
        assert!(!window.collapsed(29, "41명"));
        assert!(!window.collapsed(29, "다른발언"));
        assert!(!window.collapsed(29, "투표를 종료하겠습니다"));
        let retry = format!("{preview} 38명 반대 1명 기권");
        assert_eq!(window.confirmed_prefix(&retry), Some(preview));
        assert_eq!(
            window.confirmed_prefix(&retry.replace("41명", "42명")),
            None
        );
        assert_eq!(
            window.confirmed_prefix(&retry.replace("찬성", "찬성하지")),
            None
        );
        assert_eq!(window.confirmed_prefix("김지경 기자가 보도합니다."), None);
        assert_eq!(window.confirmed_prefix(""), None);
        let mut boundary = Boundary::default();
        let shown = boundary.finish_recovered(window.confirmed_prefix(&retry).unwrap(), &retry);
        assert!(!shown.ends_with("찬성"));
        let conflict = boundary.join("1명 기권 2명으로 가결되었음을 선포합니다", true);
        assert!(!conflict.contains("찬성"));
        assert!(!boundary.join("38표 반대 1표", true).contains("찬성"));
        assert_eq!(
            boundary
                .join("찬성 38명 반대 1명", true)
                .matches("찬성")
                .count(),
            1
        );
        assert!(!boundary.join("38명 반대 1명", false).contains("찬성"));
        let following = boundary.join("38명 반대 1명 기권 2명으로 가결되었음을 선포합니다", true);
        let joined = format!("{shown} {following}");
        assert!(joined.contains("재석은 41명 중 찬성 38명 반대 1명 기권 2명"));
        assert_eq!(joined.matches("38명").count(), 1);
        let first = boundary.finish_recovered(preview, preview);
        assert!(!first.ends_with("찬성"));
        assert!(!boundary.join("1명 기권 2명", true).contains("찬성"));
        window.observe(30, "금요일 회의는 온라인으로 진행할 예정입니다");
        assert!(!window.collapsed(30, "회의"));
    }

    #[test]
    fn korean_rollover_does_not_copy_early_or_unsupported_speech() {
        let mut window = KoreanWindow::default();
        let speech="투표를 더 하셨습니까? 투표를 종료하겠습니다. 의사일정 제1항에 대한 투표 결과 재석은 38명 중";
        window.observe(22, speech);
        assert!(window.collapsed(22, "의사일정"));
        let retry="투표를 더 하셨습니까 투표를 종료하겠습니다 의사일정 제1항에 대한 투표결과 재석은 38명 중";
        assert_eq!(window.confirmed_prefix(retry), Some(retry));
        let mut boundary = Boundary::default();
        let text = boundary.finish(retry.into(), true);
        let next = boundary.join(
            "38명 중 찬성 36명 기권 2명으로 가결되었음을 선포합니다.",
            true,
        );
        assert!(format!("{text} {next}").contains("38명 중 찬성 36명"));
        assert_eq!(format!("{text} {next}").matches("38명").count(), 1);
        window.observe(23, "수요일에 만납시다.");
        assert!(!window.collapsed(23, "수요일"));
        window.observe(24, &"모임 일정은 1월 첫 주 입니다 ".repeat(50));
        assert!(!window.collapsed(24, "모임"));
    }

    #[test]
    fn preview_replaces_visible_words_while_the_sentence_is_open() {
        let mut preview = Preview::default();
        assert_eq!(
            preview.advance(1, "다음 주 금요일에"),
            Some("다음 주 금요일에".into())
        );
        assert_eq!(
            preview.advance(1, "다음 주 목요일에"),
            Some("다음 주 목요일에".into())
        );
        assert_eq!(preview.advance(1, "다음 주"), Some("다음 주".into()));
        assert_eq!(preview.advance(1, "다음 주"), None);
        assert_eq!(preview.advance(1, ""), Some(String::new()));
        assert_eq!(preview.advance(1, ""), None);
        assert_eq!(preview.advance(2, ""), None);
        assert_eq!(preview.advance(2, "다음 주"), Some("다음 주".into()));
    }

    #[test]
    fn a_fragment_crossing_the_boundary_is_shown_with_its_continuation() {
        let mut boundary = Boundary::default();
        let prior = boundary.finish(
            "The client approves the revised figures. Please".into(),
            true,
        );
        assert_eq!(prior, "The client approves the revised figures.");
        assert_eq!(
            boundary.join("figures. Please reduce the unit cost", true),
            "Please reduce the unit cost"
        );
        assert_eq!(
            boundary.join("reduce the unit cost", true),
            "Please reduce the unit cost"
        );
        assert_eq!(
            boundary.join("Please say that again.", false),
            "Please say that again."
        );
    }

    #[test]
    fn an_unfinished_coordinated_clause_waits_for_the_next_window() {
        let mut boundary = Boundary::default();
        let prior = boundary.finish(
            "Reduce the unit cost by 28 euros, and keep the price for existing".into(),
            true,
        );
        assert_eq!(prior, "Reduce the unit cost by 28 euros,");
        assert_eq!(
            boundary.join("the price for existing customers unchanged.", true),
            "and keep the price for existing customers unchanged."
        );
    }

    #[test]
    fn cohere_korean_requires_both_clocks_and_marks_conflicts_without_deleting() {
        let mut b = Boundary::default();
        b.finish("검증하고 자료를 다시".into(), true);
        b.prior = vec![(250, 700), (700, 1200), (1200, 1450)];
        let matching = [(420, 710), (760, 1140), (1150, 1490)];
        assert_eq!(
            b.timed_join("하고 자료를 다시 전송합니다.", true, &matching),
            ("전송합니다.".into(), false)
        );
        let distinct = [(1580, 1720), (1720, 1830), (1830, 2000)];
        assert_eq!(
            b.timed_join("하고 자료를 다시 전송합니다.", true, &distinct)
                .0,
            "하고 자료를 다시 전송합니다."
        );
        assert_eq!(
            b.timed_join("하고 자료를 다시 전송합니다.", true, &[]).0,
            "하고 자료를 다시 전송합니다."
        );
        for (old, new) in [
            ("토큰을 인증하는 절차를", "토큰을 인정하는 절차를"),
            ("서버는 15대가 필요합니다", "서버는 16대가 필요합니다"),
            ("서버는 15대가 필요합니다", "서버는 5대가 필요합니다"),
            ("해당 기능을 활성화합니다", "해당 기능을 비활성화합니다"),
            ("접속할 수 있습니다", "접속할 수 없습니다"),
        ] {
            b.finish(old.into(), true);
            b.prior = matching.to_vec();
            let right = format!("{new} 다음으로 넘어가죠.");
            assert_eq!(b.timed_join(&right, true, &matching), (right.clone(), true));
            assert_eq!(b.timed_join(&right, false, &matching), (right, false));
        }
    }

    #[test]
    fn cohere_korean_a_new_interjection_does_not_hide_the_exact_prefix() {
        let mut b = Boundary::default();
        b.finish("결과를 검토한 결론은".into(), true);
        b.prior = vec![(400, 1120); 3];
        let result = b.timed_join("결과를 검토한 결론은 아 이겁니다.", true, &[(400, 1120); 4]);
        assert_eq!(result, ("아 이겁니다.".into(), false));
    }

    #[test]
    fn cohere_korean_protects_amounts_negation_and_deferred_comparisons() {
        let mut b = Boundary::default();
        for (left, right) in [
            (
                "십만 원을 지급합니다",
                "만 원을 지급합니다 다음은 일정입니다",
            ),
            (
                "안하고 자료를 넘깁니다",
                "하고 자료를 넘깁니다 다음은 일정입니다",
            ),
            ("못하고 있어요 지금", "하고 있어요 지금 바로"),
            (
                "승인하지 않고 서비스를 중단합니다",
                "고 서비스를 중단합니다 지금",
            ),
        ] {
            b.finish(left.into(), true);
            b.prior = vec![(400, 1200); 4];
            assert_eq!(
                b.timed_join(right, true, &[(400, 1200); 3]),
                (right.to_owned(), true)
            );
        }
        assert_eq!(
            b.finish(
                "기존 계약은 모두 종료합니다. 서버는 15대가 필요합니다".into(),
                true
            ),
            "기존 계약은 모두 종료합니다."
        );
        b.prior = vec![(400, 1200); 3];
        let (text, link) = b.timed_join("서버는 16대가 필요합니다 다음은", true, &[(400, 1200); 3]);
        assert!(!link && text.contains("15대") && text.contains("16대"));
    }

    #[test]
    fn cohere_korean_handles_clipped_connectives_and_mixed_terms() {
        let book = LiveGlossary::parse("OCI | OCI").unwrap();
        let mut phrase = Boundary::new(Some(&book));
        phrase.finish("우리 OCI에 권한을 요청합니다.".into(), true);
        assert_eq!(
            phrase.join_cohere("에 권한을 요청합니다. 다음은 위임입니다.", true, 3),
            "다음은 위임입니다."
        );
        assert_eq!(
            phrase.join_cohere("에 권한을 취소합니다. 다음은 위임입니다.", true, 3),
            "에 권한을 취소합니다. 다음은 위임입니다."
        );
        let mut b = Boundary::default();
        b.finish("사용하셔도 되고 다시".into(), true);
        assert_eq!(
            b.join_cohere("도 되고 다시 설정합니다.", true, 3),
            "설정합니다."
        );
        b.finish("이 권한이나 이게 쉽지".into(), true);
        assert_eq!(
            b.join_cohere("나 이게 쉽지 않습니다.", true, 3),
            "않습니다."
        );
        b.finish("로그인하고 Azure 설정을".into(), true);
        assert_eq!(
            b.join_cohere("하고 Azure 설정을 확인합니다.", true, 3),
            "확인합니다."
        );
        b.finish("수정해도 15ms 유지".into(), true);
        assert_eq!(
            b.join_cohere("도 5ms 유지 여부를 확인합니다.", true, 3),
            "도 5ms 유지 여부를 확인합니다."
        );
    }

    #[test]
    fn cohere_korean_removes_only_clipped_overlap_in_the_shared_audio() {
        let mut boundary = Boundary::default();
        boundary.finish("먼저 인증 코드를 가져오고 이 코드를".into(), true);
        assert_eq!(
            boundary.join_cohere("오고 이 코드를 검증합니다.", true, 3),
            "검증합니다."
        );
        assert_eq!(
            boundary.join_cohere("오고 이 코드를 검증합니다.", true, 2),
            "오고 이 코드를 검증합니다."
        );
        assert_eq!(
            boundary.join_cohere("오고 이 코드를 검증합니다.", false, 3),
            "오고 이 코드를 검증합니다."
        );
        boundary.finish("서비스를 등록하고 클라이언트".into(), true);
        assert_eq!(
            boundary.join_cohere("하고 클라이언트 연결을 확인합니다.", true, 2),
            "연결을 확인합니다."
        );
        boundary.finish("테스트 결과를 가지고 확인한 결론은".into(), true);
        assert_eq!(
            boundary.join_cohere("를 가지고 확인한 결론은 다음과 같습니다.", true, 4),
            "다음과 같습니다."
        );
    }

    #[test]
    fn cohere_korean_preserves_emphasis_numbers_negation_and_terms() {
        let mut boundary = Boundary::default();
        for (left, right) in [
            ("응답은 35초 후에", "5초 후에 멈춥니다."),
            (
                "적용은 불가능하다고 합니다",
                "가능하다고 합니다. 확인합시다.",
            ),
            ("필요한 수량은 세 대입니다", "은 두 대입니다."),
            ("다시 시도하세요.", "다시 시도하세요."),
            ("절대 하지 마세요.", "절대 하지 마세요."),
            ("한 번 더 확인합니다.", "더 확인합니다. 다음 화면입니다."),
            ("서비스를 등록하고 클라이언트", "하고 클라이언트"),
            ("진행합니다", "합니다. 끝입니다."),
        ] {
            boundary.finish(left.into(), true);
            assert_eq!(boundary.join_cohere(right, true, 4), right);
        }
        let glossary = LiveGlossary::parse("클라이언트 도구 | Client Tools").unwrap();
        let mut boundary = Boundary::new(Some(&glossary));
        boundary.finish("서비스를 등록하고 클라이언트".into(), true);
        assert_eq!(
            boundary.join_cohere("하고 클라이언트 도구를 설치합니다.", true, 2),
            "하고 클라이언트 도구를 설치합니다."
        );
    }

    #[test]
    fn korean_spacing_variations_do_not_repeat_the_overlap() {
        let mut boundary = Boundary::default();
        boundary.finish("고객 가격은 그대로 두고 단가를 낮춰 주세요".into(), true);
        assert_eq!(
            boundary.join("단가를 낮춰주세요 그리고 검토", true),
            "그리고 검토"
        );
    }

    #[test]
    fn korean_glossary_matches_the_overlap_without_rewriting_the_raw_caption() {
        let glossary = LiveGlossary::parse(
            "비슈케크 | Bishkek | 비쉬케크\n에이. 별관 | Building A | 에이별관",
        )
        .unwrap();
        let mut boundary = Boundary::new(Some(&glossary));
        let first = "시민들은 모두 함께 그곳에서 에이별관 오늘 이야기를 시작했다 비쉬케크가";
        assert_eq!(boundary.finish(boundary.join(first, false), true), first);
        let second = "비슈케크가 무정부 상태로 빠지고 있습니다";
        assert_eq!(boundary.join(second, true), "무정부 상태로 빠지고 있습니다");
        assert_eq!(boundary.join(second, false), second);
        assert_eq!(
            boundary.finish(boundary.join(second, true), false),
            "무정부 상태로 빠지고 있습니다"
        );
        assert_eq!(
            boundary.finish("그곳으로 갔을 때 비쉬케크가".into(), true),
            "그곳으로 갔을 때 비쉬케크가"
        );
        assert_eq!(boundary.join(second, true), "무정부 상태로 빠지고 있습니다");
    }

    #[test]
    fn korean_glossary_does_not_cut_a_registered_multiword_term() {
        let glossary =
            LiveGlossary::parse("서울 | Seoul | 쏘울\n남산타워 | N Seoul Tower | 서울 타워")
                .unwrap();
        let mut boundary = Boundary::new(Some(&glossary));
        boundary.finish("첫 번째 장소 이름은 쏘울".into(), true);
        let second = "서울 타워가 문을 엽니다";
        assert_eq!(boundary.join(second, true), second);
        boundary.finish("첫 번째 장소는 서울 타워가".into(), true);
        let second = "타워가 문을 엽니다";
        assert_eq!(boundary.join(second, true), second);
    }

    #[test]
    fn different_amounts_in_overlap_remain_distinct() {
        let mut boundary = Boundary::default();
        boundary.finish("units cost 1.2".into(), true);
        assert_eq!(boundary.join("12 is the total.", true), "12 is the total.");
    }

    #[test]
    fn empty_final_can_complete_real_speech_deferred_at_a_window_boundary() {
        let mut boundary = Boundary::default();
        boundary.finish(
            "The client approves the final report. Thank you".into(),
            true,
        );
        assert_eq!(boundary.join("", true), "Thank you");
    }

    #[test]
    fn caption_accuracy_overlapping_punctuation_does_not_repeat_shared_speech() {
        for (first, next, want) in [
            (
                "기존 모델 그거 더 좋은 모델로",
                "모델. 그거 더 좋은 모델로 옮겨 주세요.",
                "옮겨 주세요.",
            ),
            (
                "답이 없으니까 그거",
                "없으니까. 그거 때문이었어요.",
                "때문이었어요.",
            ),
            (
                "The price was 12.50 before tax",
                "12.50, before tax and fees.",
                "and fees.",
            ),
            (
                "The price was 12.50 before tax",
                "1250, before tax and fees.",
                "1250, before tax and fees.",
            ),
        ] {
            let mut b = Boundary::default();
            b.finish(first.into(), true);
            assert_eq!(b.join(next, true), want);
        }
    }

    #[test]
    fn caption_accuracy_preserves_amounts_times_and_identifiers_at_overlap() {
        for (first, next) in [
            ("The charge was $28", "€28 was the estimate."),
            ("The payload was 10 MB", "10 Mb is different."),
            ("Size is 25MB", "25Mb per transfer."),
            ("The deadline is 12:30", "1230 is the room number."),
            ("The rate was -3%", "3% is the target."),
            ("사용 언어는 C++", "C 언어도 지원합니다."),
            ("배포 버전은 1.05", "105개를 준비합니다."),
        ] {
            let mut boundary = Boundary::default();
            boundary.finish(first.into(), true);
            assert_eq!(boundary.join(next, true), next, "{first}");
        }
    }

    #[test]
    fn caption_accuracy_continues_contrast_without_merging_separate_input() {
        for (first, published, next, expected) in [
            (
                "We can release the preview, but not the full",
                "We can release the preview,",
                "the full version until Friday.",
                "but not the full version until Friday.",
            ),
            (
                "기본 기능은 오늘 공개합니다, 다만 외부 배포는",
                "기본 기능은 오늘 공개합니다,",
                "외부 배포는 승인 후 진행합니다.",
                "다만 외부 배포는 승인 후 진행합니다.",
            ),
            (
                "The report is ready, because we checked",
                "The report is ready,",
                "we checked all figures twice.",
                "because we checked all figures twice.",
            ),
        ] {
            let mut b = Boundary::default();
            assert_eq!(b.finish(first.into(), true), published);
            assert_eq!(b.join(next, true), expected);
            assert_eq!(b.join(next, false), next);
            assert_eq!(b.finish(expected.into(), false), expected);
            assert_eq!(b.join(next, true), next);
        }
    }

    #[test]
    fn repeated_words_in_the_shared_audio_are_not_displayed_twice() {
        let mut boundary = Boundary::default();
        boundary.finish("keep the price for existing".into(), true);
        assert_eq!(
            boundary.join("the price for existing customers unchanged.", true),
            "customers unchanged."
        );
    }
}
