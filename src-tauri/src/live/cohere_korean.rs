//! Korean-only Cohere captions. Keep the ASR request and user glossary unchanged.
use super::glossary::LiveGlossary;
use regex::Regex;
use std::sync::LazyLock;

const ENTRA_ID: &str = "Entra ID";

// Prefer whole phrases. Never alias OS, IM, MC, a bare number or a cloud noun.
static TERMS: LazyLock<LiveGlossary> = LazyLock::new(|| {
    LiveGlossary::parse(&format!(
        "액세스 토큰 | Access Token | 억세 토큰, 억세스 토큰, 엑세스 토큰, 업셋 토큰, 엑세 토큰
Authorization Code | Authorization Code | 오소리제이션 코드, 어소리제이션 코드, 오써리제이션 코드
Authorization URL | Authorization URL | 오소리제이션 URL, 어소리제이션 URL, 어솔케이션 URL
OAuth 2.0 | OAuth 2.0 | 오스 2.0, 오쓰 2.0, OS 2.0
OAuth 2.0 토큰 | OAuth 2.0 Token | OS 2.0 토크
OCI IAM | OCI IAM | OCIM, OCI IM, OCI 아이에이엠
IAM 그룹 | IAM 그룹 | IM 그룹, 아이엠 그룹, IM 구름
IAM 정책 | IAM Policy | IAM 팔리시, IAM 폴리시
SQLcl | SQLcl | SQL CL, 에스큐엘 씨엘
온프레미스 | On-premises | 온프레임, 온프렘, 온프레미쓰
{ENTRA_ID} | {ENTRA_ID} | 애트라 아이디, 엔트러 ID
MCP 서버 | MCP server | 엠씨피 서버, 엠시피 서버
MCP 클라이언트 | MCP client | 엠씨피 클라이언트, 엠시피 클라이언트
SSO 방식 | SSO method | 에셀소 방식, 에스에스오 방식
엔드 유저 | End user | 엔두 유저, 앤드 유저"
    ))
    .expect("valid Cohere transcription terms")
});

static AUTH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(?:토큰|로그인|인증|권한|액세스|오소리제이션|그룹 매핑|데이터 롤|\b(?:IAM|OAuth|IDP|MCP|CLI|token)\b)"
).unwrap()
});
static OCI_AUTH_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|\s)(?:OCI IAM|OCIM|OCI IM)(?:에 있는|의)? $").unwrap());
static AZURE_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|\s)(?:Azure|애저|애져|아주어)(?:와|하고|랑|의|에서)?\s+$").unwrap()
});
static DATABASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:데이터베이스|클라우드|접속|서버|쿼리|(?:^|\s)(?:DB|OCI|ADB|MCP)(?:\b|[가-힣]))",
    )
    .unwrap()
});

pub(super) fn display(text: &str, custom: Option<&LiveGlossary>) -> String {
    let normalized = normalize(text, custom);
    match custom.filter(|g| !g.is_empty()) {
        Some(terms) => terms.apply(&normalized, "ko", None).0,
        None => normalized,
    }
}

fn normalize(text: &str, custom: Option<&LiveGlossary>) -> String {
    if text.is_empty() {
        return String::new();
    }
    let protected = custom
        .filter(|g| !g.is_empty())
        .map(|g| g.term_spans(text, "ko"))
        .unwrap_or_default();
    TERMS
        .apply_where(text, "ko", None, |term, span| {
            if protected
                .iter()
                .any(|p| p.start < span.end && span.start < p.end)
            {
                return false;
            }
            let before = &text[..span.start];
            let after = &text[span.end..];
            let surface = &text[span];
            if surface == term.form("ko")
                || (term.form("ko") != term.form("en")
                    && surface.eq_ignore_ascii_case(term.form("en")))
            {
                return false;
            }
            // Preserve identifiers, paths, URLs and version suffixes.
            if before.ends_with(['-', '/', '.', '@', '#', ':', '+'])
                || after.starts_with(['-', '/', '@', '#', '+'])
                || after
                    .strip_prefix('.')
                    .is_some_and(|s| s.starts_with(char::is_alphanumeric))
            {
                return false;
            }
            if term.form("ko") == ENTRA_ID {
                return AZURE_PREFIX.is_match(before);
            }
            if term.form("ko") == term.form("en") && surface.eq_ignore_ascii_case(term.form("ko")) {
                return true;
            }
            let clause_start = before
                .rsplit_once(['!', '?', '。', '\n'])
                .map_or(before, |(_, s)| s);
            let clause_end = after.split(['!', '?', '。', '\n']).next().unwrap_or(after);
            let left = clause_start
                .rsplit_once(". ")
                .map_or(clause_start, |(_, s)| s);
            let right = clause_end.split(". ").next().unwrap_or(clause_end);
            let auth = || AUTH.is_match(left) || AUTH.is_match(right);
            match term.form("ko") {
                "OAuth 2.0 토큰" => OCI_AUTH_PREFIX.is_match(left),
                "OAuth 2.0" if surface.eq_ignore_ascii_case("OS 2.0") => {
                    OCI_AUTH_PREFIX.is_match(left)
                        && (left.ends_with("에 있는 ")
                            || right.starts_with(" 토큰")
                            || right.starts_with(" 인증"))
                }
                "OAuth 2.0" => auth() && !right.starts_with(" 토큰화"),
                "OCI IAM" => {
                    auth()
                        || right.starts_with(" 그룹")
                        || right.starts_with(" 정책")
                        || right.starts_with(" OS 2.0 토크")
                        || right.starts_with("에 있는 OS 2.0")
                }
                "IAM 그룹" => auth() || right.starts_with(" 네임"),
                "Authorization URL" if surface == "어솔케이션 URL" => {
                    auth() || left.contains("코드")
                }
                "SQLcl" | "온프레미스" => DATABASE.is_match(left) || DATABASE.is_match(right),
                _ => true,
            }
        })
        .0
}

// A preview can identify where the transcript stopped advancing. Never copy
// its words into the saved caption. Use the same display glossary on both sides.
pub(super) fn overlap_start(
    preview: &super::Preview,
    sequence: u64,
    raw: &str,
    glossary: Option<&LiveGlossary>,
    clip: &super::Utterance,
) -> Option<usize> {
    if !(raw.ends_with("니다.") || raw.ends_with("세요.")) || raw.split_whitespace().count() < 3
    {
        return None;
    }
    let end = preview.unchanged_since(sequence, &display(raw, glossary))?;
    if end < 2 * super::speech::RATE {
        return None;
    }
    clip.sustained_tail(end)?;
    Some(end)
}

pub(super) trait TailReader {
    fn read_tail(
        &mut self,
        audio: &[i16],
    ) -> impl std::future::Future<Output = Option<String>> + Send;
}

impl TailReader for super::CohereRecognizer {
    async fn read_tail(&mut self, audio: &[i16]) -> Option<String> {
        self.recognize(audio, 0, None).await.ok().map(|r| r.text)
    }
}

// Bound all optional reads together, never queue them in parallel. The
// original final remains valid when the model is busy or a read fails.
pub(super) async fn recover_overlap(
    pcm: &[i16],
    end: usize,
    raw: &str,
    idle: impl Fn() -> bool,
    reader: &mut impl TailReader,
) -> Option<String> {
    use super::speech::RATE;
    let window = |lead_ms: usize| pcm.get(end.checked_sub(lead_ms * (RATE / 1000))?..);
    let attempt = async {
        if !idle() {
            return None;
        }
        let mut first = reader.read_tail(window(2000)?).await?;
        if !idle() || first.is_empty() || super::has_unexpected_script(&first, true) {
            return None;
        }
        // The wider context may still be dominated by the first speaker.
        // Only their repeated ending permits moving both starts forward.
        let second_lead = if exact_ending(raw, &first) {
            first = reader.read_tail(window(600)?).await?;
            400
        } else {
            1800
        };
        if !idle() || first.is_empty() {
            return None;
        }
        let second = reader.read_tail(window(second_lead)?).await?;
        if !idle() {
            return None;
        }
        confirmed_overlap(raw, &first, &second).map(str::to_owned)
    };
    tokio::time::timeout(std::time::Duration::from_millis(500), attempt)
        .await
        .ok()
        .flatten()
}

pub(super) fn adds_new_words(raw: &str, extra: &str, glossary: Option<&LiveGlossary>) -> bool {
    let before = super::continuity::comparison_key(&display(raw, glossary));
    let after = super::continuity::comparison_key(&display(extra, glossary));
    !before.contains(&after) && !after.contains(&before)
}

// Require the entire repeated fragment at a word boundary, including any
// quantity or negation before the verb. Matching the last two words alone
// can hide a contradiction.
fn exact_ending(raw: &str, fragment: &str) -> bool {
    fragment.split_whitespace().count() >= 2
        && raw
            .strip_suffix(fragment)
            .is_some_and(|left| left.is_empty() || left.ends_with(char::is_whitespace))
}

fn new_sentence<'a>(raw: &str, read: &'a str) -> Option<&'a str> {
    if let Some((prefix, rest)) = read.split_once(". ") {
        return exact_ending(raw, &read[..=prefix.len()]).then_some(rest);
    }
    Some(read)
}

pub(super) fn confirmed_overlap<'a>(raw: &str, first: &'a str, second: &str) -> Option<&'a str> {
    let next = super::confirmed_tail(raw, new_sentence(raw, first)?, new_sentence(raw, second)?)?;
    if next.split_whitespace().count() < 3 {
        return None;
    }
    // Re-decoding part of the first sentence with a changed amount or
    // polarity is not evidence of another statement.
    let first_word = next.split_whitespace().next()?;
    if raw.split_whitespace().any(|s| s == first_word) {
        return None;
    }
    Some(next)
}

// Only a dangling particle or verb ending may be clipped. Require literal
// agreement on the following Korean words, never fuzzy-match names or numbers.
pub(super) enum Suffix {
    Different,
    Repeated,
    Review,
}

pub(super) fn clipped_suffix(left: &str, right: &str) -> Suffix {
    let Some((whole, previous)) = left.split_once(char::is_whitespace) else {
        return Suffix::Different;
    };
    let Some((fragment, rest)) = right.split_once(char::is_whitespace) else {
        return Suffix::Different;
    };
    if !matches!(
        fragment,
        "은" | "는"
            | "도"
            | "나"
            | "로"
            | "만"
            | "에"
            | "면"
            | "고"
            | "을"
            | "를"
            | "가"
            | "에서"
            | "하고"
            | "오고"
            | "되고"
            | "해서"
            | "하면"
            | "하는"
            | "하고서"
            | "는데"
            | "니까"
    ) {
        return Suffix::Different;
    }
    let hangul = |c: char| ('가'..='힣').contains(&c);
    let previous = previous.trim_end_matches(['.', ',', '!', '?', '。', '！', '？']);
    let rest = rest.trim_end_matches(['.', ',', '!', '?', '。', '！', '？']);
    let letters = |c: char| hangul(c) || c.is_ascii_alphabetic();
    if whole.len() <= fragment.len()
        || !(whole.ends_with(fragment) || (fragment == "를" && whole.ends_with("걸")))
        || previous != rest
        || rest.chars().filter(|c| !c.is_whitespace()).count() < 4
    {
        return Suffix::Different;
    }
    // A dangling 만 could change the order of magnitude of a Korean amount.
    // A clipped verb can invert a negation even if the remaining words match.
    if fragment == "만"
        || !whole.chars().all(letters)
        || !rest.chars().all(|c| c == ' ' || letters(c))
        || [
            "안",
            "못",
            "않",
            "없",
            "금지",
            "미승인",
            "취소",
            "불가",
            "제외",
            "비활성",
            "중단",
            "반대",
            "조건",
        ]
        .iter()
        .any(|s| whole.contains(s))
    {
        return Suffix::Review;
    }
    Suffix::Repeated
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::speech::RATE;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    struct Reads<'a> {
        calls: &'a AtomicUsize,
        answers: &'a [&'a str],
        delay: Duration,
        last_length: usize,
    }
    impl TailReader for Reads<'_> {
        async fn read_tail(&mut self, audio: &[i16]) -> Option<String> {
            assert!(audio.len() < self.last_length);
            self.last_length = audio.len();
            let n = self.calls.fetch_add(1, Ordering::Relaxed);
            if !self.delay.is_zero() {
                tokio::time::sleep(self.delay).await;
            }
            self.answers.get(n).map(|a| a.to_string())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn overlap_tail_checks_activity_between_reads_and_obeys_a_total_deadline() {
        let original = "보안 정책을 확인하세요.";
        let next = "방화벽 설정은 유지합니다.";
        let pcm = vec![0; 6 * RATE];
        let end = pcm.len() / 2;
        for (stop_at, expected, delay) in [(0, 0, 0), (1, 1, 0), (2, 2, 0), (3, 2, 0), (3, 2, 320)]
        {
            let calls = AtomicUsize::new(0);
            let mut reads = Reads {
                calls: &calls,
                answers: &[next, next],
                delay: Duration::from_millis(delay),
                last_length: pcm.len(),
            };
            let result = recover_overlap(
                &pcm,
                end,
                original,
                || calls.load(Ordering::Relaxed) < stop_at,
                &mut reads,
            )
            .await;
            assert_eq!(calls.load(Ordering::Relaxed), expected);
            assert_eq!(
                result.as_deref(),
                (stop_at > 2 && delay == 0).then_some(next)
            );
        }
    }

    #[tokio::test]
    async fn overlap_tail_uses_shorter_context_only_for_a_repeated_ending() {
        let raw = "기존 정책을 변경하지 않습니다.";
        let next = "다섯 대가 아니라 열다섯 대입니다.";
        let pcm = vec![0; 6 * RATE];
        for (probe, expected) in [
            ("정책을 변경하지 않습니다.", Some(next)),
            ("다른 정책을 변경하지 않습니다.", None),
            ("서버 세 대는 변경하지 않습니다.", None),
            ("일곱 대가 아니라 열다섯 대입니다.", None),
            ("", None),
        ] {
            let mut reads = Reads {
                calls: &AtomicUsize::new(0),
                answers: &[probe, next, next],
                delay: Duration::ZERO,
                last_length: pcm.len(),
            };
            let found = recover_overlap(&pcm, pcm.len() / 2, raw, || true, &mut reads).await;
            assert_eq!(found.as_deref(), expected);
        }
    }

    #[test]
    fn overlap_tail_checks_for_duplicates_after_glossary_normalization() {
        let book = LiveGlossary::parse("Azure AD | Azure AD | 애저 에이디").unwrap();
        assert!(!adds_new_words(
            "Azure AD 사용합니다.",
            "애저 에이디 사용합니다.",
            Some(&book)
        ));
        assert!(adds_new_words(
            "Azure AD 사용합니다.",
            "방화벽 설정은 유지합니다.",
            Some(&book)
        ));
    }

    #[test]
    fn entra_alias_requires_adjacent_azure_and_respects_custom_terms() {
        assert_eq!(
            display("오늘은 애저와 애트라 아이디를 연결합니다.", None),
            "오늘은 애저와 Entra ID를 연결합니다."
        );
        assert_eq!(
            display("Azure에서 엔트러 ID를 확인해요.", None),
            "Azure에서 Entra ID를 확인해요."
        );
        for text in [
            "애트라 아이디를 확인합니다.",
            "애저와 애트라 제품을 봅니다.",
            "애저와 애트라 아이디.example",
            "Azure. 엔트러 ID를 씁니다.",
            "NotAzure와 엔트러 ID",
            "서버는 다섯 개가 아니라 열다섯 개입니다.",
        ] {
            assert_eq!(display(text, None), text);
        }
        let custom = LiveGlossary::parse("사내 계정 | Internal account | 애트라 아이디").unwrap();
        assert_eq!(
            display("애저와 애트라 아이디를 확인합니다.", Some(&custom)),
            "애저와 사내 계정을 확인합니다."
        );
    }

    #[test]
    fn restores_spoken_technical_terms_without_changing_korean_particles() {
        assert_eq!(
            normalize(
                "db에서 sqlcl로 접속하고 oci iam의 oauth 2.0 토큰을 받습니다.",
                None
            ),
            "db에서 SQLcl로 접속하고 OCI IAM의 OAuth 2.0 토큰을 받습니다."
        );
        assert_eq!(
            normalize("OCIM OS 2.0 토크를 발급받습니다.", None),
            "OCI IAM OAuth 2.0 토큰을 발급받습니다."
        );
        assert_eq!(
            normalize("OCIM에 있는 OS 2.0을 이용했습니다.", None),
            "OCI IAM에 있는 OAuth 2.0을 이용했습니다."
        );
        assert_eq!(
            normalize("구형 OS 2.0 토큰은 유지합니다.", None),
            "구형 OS 2.0 토큰은 유지합니다."
        );
        assert_eq!(
            normalize("로봇의 OS 2.0 토크를 조정합니다.", None),
            "로봇의 OS 2.0 토크를 조정합니다."
        );
        assert_eq!(
            normalize("오스 2.0입니다. 다음은 토큰 발급입니다.", None),
            "오스 2.0입니다. 다음은 토큰 발급입니다."
        );
        assert_eq!(
            normalize(
                "억세 토큰을 받고 오소리제이션 코드와 어솔케이션 URL을 확인해요.",
                None
            ),
            "액세스 토큰을 받고 Authorization Code와 Authorization URL을 확인해요."
        );
        assert_eq!(
            normalize("OCI IM의 그룹 매핑과 오스 2.0 토큰을 점검합니다.", None),
            "OCI IAM의 그룹 매핑과 OAuth 2.0 토큰을 점검합니다."
        );
        assert_eq!(
            normalize("OCIM OS 2.0 토큰으로 접속합니다.", None),
            "OCI IAM OAuth 2.0 토큰으로 접속합니다."
        );
        assert_eq!(
            normalize("SQL CL로 DB에 연결하고 온프레임은 지원하지 않아요.", None),
            "SQLcl로 DB에 연결하고 온프레미스는 지원하지 않아요."
        );
    }

    #[test]
    fn leaves_unrelated_words_identifiers_and_registered_spellings_alone() {
        for literal in [
            "Access Token, MCP Server, End user, IAM Policy, SSO method",
            "OS 2.0을 설치하고 IM으로 전송합니다.",
            "새 OS 2.0 버전은 토큰이 필요합니다.",
            "제품 OCIM과 SQL CL을 비교하죠.",
            "구름 네임과 로컬 IM을 등록합니다.",
            "전용 업셋 토큰링",
            "test-OCIM OS 2.0-beta",
            "오스 2.01 토큰을 교체합니다.",
            "오스 2.0 토큰화",
            "주문 1건이 아니라 10건입니다.",
        ] {
            assert_eq!(normalize(literal, None), literal);
        }
        let custom = LiveGlossary::parse("허가증 | Permit | 억세 토큰").unwrap();
        let raw = display("억세 토큰은 업셋 토큰과 다릅니다.", Some(&custom));
        assert_eq!(raw, "허가증은 액세스 토큰과 다릅니다.");
    }
}
