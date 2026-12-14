//! Local, read-only evidence for a single review. Keep identifiers sparse:
//! a sequence is not an offset into the transcript.
use regex::Regex;
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::LazyLock;
#[derive(Clone, Serialize)]
struct Mention {
    sequence: u64,
    text: String,
}
#[derive(Serialize)]
pub struct Comparison {
    kind: &'static str,
    left: Mention,
    right: Mention,
}
#[derive(Default)]
pub(super) struct Index {
    counts: HashMap<(String, String), VecDeque<Count>>,
    seen: HashSet<(&'static str, String, String)>,
    names: HashMap<String, VecDeque<Named>>,
    durations: VecDeque<DurationToken>,
    pub pairs: Vec<Comparison>,
}
struct DurationToken {
    at: Mention,
    end_ms: u64,
    minutes: bool,
    digits: String,
    time_context: bool,
}
struct Count {
    at: Mention,
    topic: Option<String>,
    value: u64,
}

struct Named {
    at: Mention,
    spelling: String,
    sound: Vec<u32>,
    amount: Option<u64>,
    topic: Option<String>,
}

// Generate a comparison key, never a replacement. Only called for Hangul
// syllables captured in name-like positions. Link a simple final consonant
// to a following vowel (할인 / 하린). Leave compound codas alone.
fn sound_key(word: &str) -> Vec<u32> {
    let mut key = Vec::with_capacity(word.chars().count() * 3);
    for ch in word.chars() {
        let code = ch as u32 - 0xac00;
        let mut onset = code / 588;
        if onset == 11 {
            if let Some(end) = key.last_mut() {
                let linked = match *end {
                    1 => Some(0),
                    4 => Some(2),
                    7 => Some(3),
                    8 => Some(5),
                    16 => Some(6),
                    17 => Some(7),
                    19 => Some(9),
                    22 => Some(12),
                    _ => None,
                };
                if let Some(next) = linked {
                    *end = 0;
                    onset = next;
                }
            }
        }
        let vowel = match (code / 28) % 21 {
            16 => 20,
            1 => 5,
            v => v,
        };
        key.extend([onset, vowel, code % 28]);
    }
    key
}
// Reuse the same spelling list for both parsing and numeric equivalence.
const NUMERALS: &[(&str, u64)] = &[
    ("영", 0),
    ("공", 0),
    ("한", 1),
    ("하나", 1),
    ("일", 1),
    ("두", 2),
    ("둘", 2),
    ("이", 2),
    ("세", 3),
    ("셋", 3),
    ("삼", 3),
    ("네", 4),
    ("넷", 4),
    ("사", 4),
    ("다섯", 5),
    ("오", 5),
    ("여섯", 6),
    ("육", 6),
    ("일곱", 7),
    ("칠", 7),
    ("여덟", 8),
    ("팔", 8),
    ("아홉", 9),
    ("구", 9),
    ("열", 10),
    ("십", 10),
    ("스무", 20),
    ("이십", 20),
];
fn value(word: &str) -> Option<u64> {
    NUMERALS
        .iter()
        .find(|(k, _)| *k == word)
        .map(|&(_, v)| v)
        .or_else(|| word.replace(',', "").parse().ok())
}
fn comparable(s: &str) -> bool {
    ![
        "목표", "예상", "추정", "기준", "가정", "제안", "변경", "증가", "감소", "이상", "이하",
        "에서", "이전", "이후", "최대", "최소", "수정", "아닙", "?", "？",
    ]
    .iter()
    .any(|t| s.contains(t))
}
impl Index {
    fn compare_name(
        &mut self,
        scope: &str,
        name: &str,
        at: &Mention,
        amount: Option<u64>,
        topic: Option<&str>,
    ) {
        if name.chars().count() > 4
            || matches!(
                name,
                "전체"
                    | "회원"
                    | "주문"
                    | "결과"
                    | "현재"
                    | "요청"
                    | "사람"
                    | "번호"
                    | "한도"
                    | "수량"
                    | "담당"
                    | "다음"
                    | "오늘"
                    | "모두"
                    | "인원"
            )
        {
            return;
        }
        let sound = sound_key(name);
        let bucket = self.names.entry(scope.to_owned()).or_default();
        // Only compare mentions with the same unit or job title. Keep a bounded
        // recent set even for a long session with thousands of repeated values.
        // Once the same spelling and value recur, don't pair every repetition
        // against one older near-match.
        if let Some(other) = bucket
            .iter()
            .take_while(|o| {
                !(o.spelling == name && o.amount == amount && o.topic.as_deref() == topic)
            })
            .find(|o| {
                o.at.sequence != at.sequence
                    && o.spelling != name
                    && o.sound.len() == sound.len()
                    && (topic.is_none() || o.topic.is_none() || o.topic.as_deref() == topic)
                    && o.sound
                        .iter()
                        .zip(&sound)
                        .filter(|(a, b)| a != b)
                        .take(2)
                        .count()
                        <= 1
            })
        {
            self.pairs.push(Comparison {
                kind: if amount != other.amount {
                    "name_count"
                } else {
                    "name"
                },
                left: other.at.clone(),
                right: at.clone(),
            });
        }
        bucket.retain(|o| o.spelling != name);
        bucket.push_front(Named {
            at: at.clone(),
            spelling: name.into(),
            sound,
            amount,
            topic: topic.map(str::to_owned),
        });
        bucket.truncate(32);
    }
    fn compare_minutes(&mut self, sequence: u64, end_ms: u64, text: &str) {
        static MINUTES: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"([0-9]{1,4})[ \t]*(분|부)").unwrap());
        if !text.contains(['부', '분'])
            || text.contains("목표")
            || text.contains("기준")
            || [
                "인쇄", "출력", "복사", "자료", "서류", "부작", "부씩", "문서", "발행", "배부",
                "책자", "부록", "부제",
            ]
            .iter()
            .any(|s| text.contains(s))
        {
            return;
        }
        let time_context = [
            "시간", "대기", "기다", "소요", "걸리", "걸린", "단축", "지연", "분간",
        ]
        .iter()
        .any(|s| text.contains(s));
        for c in MINUTES.captures_iter(text).take(8) {
            let matched = c.get(0).unwrap();
            let head = &text[..matched.start()];
            let tail = &text[matched.end()..];
            if head.ends_with(|c: char| {
                c.is_alphanumeric() || matches!(c, '.' | ',' | '_' | '+' | '-')
            }) || head.trim_end().ends_with('제')
            {
                continue;
            }
            if tail.starts_with(|c: char| c.is_alphanumeric())
                && ![
                    "은", "는", "이", "입", "가", "을", "를", "만", "간", "으로", "과", "와", "도",
                    "의",
                ]
                .iter()
                .any(|s| tail.starts_with(s))
            {
                continue;
            }
            let now = DurationToken {
                at: Mention {
                    sequence,
                    text: matched.as_str().to_owned(),
                },
                end_ms,
                minutes: &c[2] == "분",
                digits: c[1].to_owned(),
                time_context,
            };
            if let Some(prev) = self.durations.iter().find(|prev| {
                if prev.at.sequence == sequence
                    || now.minutes == prev.minutes
                    || end_ms.abs_diff(prev.end_ms) > 30_000
                    || !(time_context || prev.time_context)
                {
                    return false;
                }
                // Spoken "이 57분" may be merged as "257부". Show both verbatim.
                let (good, odd) = if now.minutes {
                    (&now, &**prev)
                } else {
                    (&**prev, &now)
                };
                good.digits == odd.digits
                    || (good.digits.len() >= 2
                        && odd.digits.strip_prefix('2') == Some(&good.digits))
            }) {
                self.pairs.push(Comparison {
                    kind: "duration",
                    left: prev.at.clone(),
                    right: now.at.clone(),
                });
            }
            self.durations.push_front(now);
            self.durations.truncate(24);
        }
    }
    pub fn observe(&mut self, sequence: u64, end_ms: u64, text: &str) {
        let start = self.pairs.len();
        self.compare_minutes(sequence, end_ms, text);
        self.compare_labels(sequence, text);
        // Keep one example of each pair in this recording. Replaying the
        // same two readings in reverse order is not a new conflict.
        let mut i = start;
        while i < self.pairs.len() {
            let pair = &self.pairs[i];
            let (a, b) = (&pair.left.text, &pair.right.text);
            let (a, b) = if a <= b { (a, b) } else { (b, a) };
            if self.seen.insert((pair.kind, a.clone(), b.clone())) {
                i += 1;
            } else {
                self.pairs.remove(i);
            }
        }
    }
    fn compare_labels(&mut self, sequence: u64, text: &str) {
        // Require a subject + particle directly adjacent to a quantity. Different
        // named attributes and different units are never competing readings.
        static COUNT: LazyLock<Regex> = LazyLock::new(|| {
            let words = NUMERALS.iter().map(|x| x.0).collect::<Vec<_>>().join("|");
            Regex::new(&format!(
                concat!(
                    r"([가-힣]{{2,5}})(?:의\s*([가-힣]{{1,6}}))?(?:은|는|이|가)\s*",
                    r"([0-9]+(?:,[0-9]{{3}})*|{})\s*(건|개|명|대)"
                ),
                words
            ))
            .unwrap()
        });
        static ROLE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
        r"([가-힣]{2,4})\s+(팀장|매니저|과장|부장|차장|대리|이사|대표|연구원|선임|책임|교수|강사|학생|님)"
    ).unwrap()
        });
        for c in ROLE.captures_iter(text).take(8) {
            let m = c.get(0).unwrap();
            if text[..m.start()].ends_with(|ch: char| ch.is_alphanumeric() || ch == '_') {
                continue;
            }
            let tail = text[m.end()..]
                .strip_prefix('님')
                .unwrap_or(&text[m.end()..]);
            if tail.starts_with(|ch: char| ch.is_alphanumeric())
                && ![
                    "은", "는", "이", "가", "과", "와", "께", "의", "에게", "도", "을", "를",
                ]
                .iter()
                .any(|x| tail.starts_with(x))
            {
                continue;
            }
            self.compare_name(
                &c[2],
                &c[1],
                &Mention {
                    sequence,
                    text: m.as_str().into(),
                },
                None,
                None,
            );
        }
        if !comparable(text) {
            return;
        }
        for c in COUNT.captures_iter(text).take(12) {
            let m = c.get(0).unwrap();
            if text[..m.start()].ends_with(|ch: char| ch.is_alphanumeric() || ch == '_') {
                continue;
            }
            let rest = &text[m.end()..];
            if rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                || ["월", "발", "선", "의", "상", "한", "표", "중", "별", "당"]
                    .iter()
                    .any(|s| rest.starts_with(s))
            {
                continue;
            }
            let Some(v) = value(&c[3]) else { continue };
            let now = Count {
                at: Mention {
                    sequence,
                    text: m.as_str().into(),
                },
                topic: c.get(2).map(|x| x.as_str().to_string()),
                value: v,
            };
            self.compare_name(&c[4], &c[1], &now.at, Some(v), now.topic.as_deref());
            let key = (c[1].to_string(), c[4].to_string());
            let recent = self.counts.entry(key).or_default();
            // Prefer the same subject and attribute even across intervening
            // remarks. For an omitted attribute, only consider the latest one.
            let prev = match &now.topic {
                Some(_) => recent
                    .iter()
                    .find(|old| old.topic == now.topic)
                    .or_else(|| recent.front().filter(|old| old.topic.is_none())),
                None => recent.front(),
            };
            if let Some(prev) = prev.filter(|x| x.at.sequence != sequence && x.value != now.value) {
                self.pairs.push(Comparison {
                    kind: "count",
                    left: prev.at.clone(),
                    right: now.at.clone(),
                });
            }
            recent.retain(|x| x.topic != now.topic);
            recent.push_front(now);
            recent.truncate(8);
        }
    }
}
