use regex::{Match, Regex, RegexBuilder};
use std::{collections::HashMap, ops::Range, sync::LazyLock};

use super::language::has_unexpected_script;

const MAX_TERMS: usize = 40;
pub(super) const MAX_PROMPT_BYTES: usize = 512;
static WORD_CHARACTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\w$").unwrap());
// Only registered Hangul names of at least three syllables tolerate ASR
// spacing. Never eat punctuation, line breaks or spaces in technical IDs.
fn surface_pattern(surface: &str) -> (String, String) {
    let compact = surface.replace(' ', "");
    if compact.chars().count() >= 3 && compact.chars().all(|c| ('가'..='힣').contains(&c)) {
        let pattern = compact
            .chars()
            .map(|ch| ch.to_string())
            .collect::<Vec<_>>()
            .join(" *");
        (compact, pattern)
    } else {
        (surface.to_lowercase(), regex::escape(surface))
    }
}

type MatchedTerm<'text, 'glossary> = (Match<'text>, &'glossary Term, &'static str);

pub(crate) struct Term {
    korean: String,
    english: String,
}

impl Term {
    pub(crate) fn form(&self, language: &str) -> &str {
        if language == "ko" {
            &self.korean
        } else {
            &self.english
        }
    }
}

#[derive(Default)]
pub(crate) struct LiveGlossary {
    pub(super) suppress_prompt: bool,
    terms: Vec<Term>,
    aliases: Vec<(Regex, usize)>,
}

impl LiveGlossary {
    pub(super) fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        if text.len() > 12_000 {
            return Err("용어집 내용이 너무 깁니다.".into());
        }
        let mut glossary = Self::default();
        let mut names = HashMap::new();
        for (line, entry) in text.lines().enumerate() {
            if entry.trim().is_empty() {
                continue;
            }
            if glossary.terms.len() == MAX_TERMS {
                return Err(format!(
                    "용어집에는 최대 {MAX_TERMS}개까지 등록할 수 있습니다."
                ));
            }
            let invalid = || {
                format!(
                    "{}번째 줄에 한국어 | 영어 | 별칭 순서로 용어를 입력해 주세요.",
                    line + 1
                )
            };
            let fields: Vec<_> = entry.split('|').map(str::trim).collect();
            let (korean, english, aliases) = match fields.as_slice() {
                [ko, en] => (*ko, *en, ""),
                [ko, en, aliases] => (*ko, *en, *aliases),
                _ => return Err(invalid()),
            };
            if has_unexpected_script(english, false) {
                return Err(invalid());
            }
            let index = glossary.terms.len();
            for surface in [korean, english].into_iter().chain(
                aliases
                    .split(',')
                    .map(str::trim)
                    .filter(|alias| !alias.is_empty()),
            ) {
                if surface.chars().count() > 48
                    || surface.chars().any(char::is_control)
                    || !surface.chars().any(char::is_alphanumeric)
                    || has_unexpected_script(surface, true)
                {
                    return Err(invalid());
                }
                let (key, pattern) = surface_pattern(surface);
                match names.insert(key, index) {
                    Some(previous) if previous != index => {
                        return Err(format!(
                            "{}번째 줄에 다른 용어와 겹치는 표기가 있습니다.",
                            line + 1
                        ));
                    }
                    Some(_) => continue,
                    None => {}
                }
                if glossary.aliases.len() == 160 {
                    return Err("용어집에 등록한 별칭이 너무 많습니다.".into());
                }
                let pattern = RegexBuilder::new(&pattern)
                    .case_insensitive(true)
                    .build()
                    .map_err(|_| invalid())?;
                glossary.aliases.push((pattern, index));
            }
            glossary.terms.push(Term {
                korean: korean.into(),
                english: english.into(),
            });
        }
        Ok(glossary)
    }

    pub(super) fn prompt(&self, language: &str) -> Option<String> {
        if self.suppress_prompt || self.terms.is_empty() {
            return None;
        }
        let prompt = self
            .terms
            .iter()
            .map(|term| term.form(language))
            .collect::<Vec<_>>()
            .join(", ");
        // Long books still apply after decoding. Never truncate a term or send an oversized Whisper prompt.
        (prompt.len() <= MAX_PROMPT_BYTES).then_some(prompt)
    }

    pub(super) fn term_spans(&self, text: &str, language: &str) -> Vec<Range<usize>> {
        self.matches(text, language, None)
            .into_iter()
            .map(|(word, _, particle)| word.start()..word.end() + particle.len())
            .collect()
    }

    pub(super) fn matching_terms(
        &self,
        text: &str,
        language: &str,
        allowed: Option<&[&Term]>,
    ) -> Vec<(Range<usize>, &Term)> {
        self.matches(text, language, allowed)
            .into_iter()
            .map(|(word, term, _)| (word.start()..word.end(), term))
            .collect()
    }

    pub(super) fn attests(&self, text: &str, language: &str, aliases: &[String]) -> bool {
        let matched: Vec<_> = self
            .matches(text, language, None)
            .into_iter()
            .map(|(word, _, _)| word.as_str().to_lowercase())
            .collect();
        !matched.is_empty()
            && aliases
                .iter()
                .all(|alias| matched.contains(&alias.to_lowercase()))
    }
    fn matches<'a, 'text>(
        &'a self,
        text: &'text str,
        language: &str,
        allowed: Option<&[&Term]>,
    ) -> Vec<MatchedTerm<'text, 'a>> {
        let mut candidates = Vec::new();
        for (pattern, index) in &self.aliases {
            let term = &self.terms[*index];
            if allowed.is_some_and(|allowed| !allowed.iter().any(|item| std::ptr::eq(*item, term)))
            {
                continue;
            }
            for word in pattern.find_iter(text) {
                if text[..word.start()]
                    .chars()
                    .next_back()
                    .is_some_and(word_character)
                {
                    continue;
                }
                let after = &text[word.end()..];
                let particle = word_ending(after, language).or_else(|| {
                    (language == "ko"
                        && pronunciation(term.form("ko")).is_some()
                        && after
                            .strip_prefix('나')
                            .is_some_and(|tail| !tail.starts_with(word_character)))
                    .then_some("나")
                });
                if let Some(particle) = particle {
                    candidates.push((word, term, particle));
                }
            }
        }
        candidates.sort_by_key(|(word, _, _)| (word.start(), std::cmp::Reverse(word.len())));
        let mut cursor = 0;
        candidates.retain(|(word, _, particle)| {
            if word.start() < cursor {
                return false;
            }
            cursor = word.end() + particle.len();
            true
        });
        candidates
    }

    pub(crate) fn apply<'a>(
        &'a self,
        text: &str,
        language: &str,
        allowed: Option<&[&Term]>,
    ) -> (String, Vec<&'a Term>) {
        self.apply_where(text, language, allowed, |_, _| true)
    }

    pub(super) fn apply_where<'a>(
        &'a self,
        text: &str,
        language: &str,
        allowed: Option<&[&Term]>,
        include: impl Fn(&Term, Range<usize>) -> bool,
    ) -> (String, Vec<&'a Term>) {
        let mut result = String::with_capacity(text.len());
        let mut matched: Vec<&Term> = Vec::new();
        let mut cursor = 0;
        for (word, term, particle) in self.matches(text, language, allowed) {
            if !include(term, word.start()..word.end()) {
                continue;
            }
            let form = term.form(language);
            result.push_str(&text[cursor..word.start()]);
            result.push_str(form);
            result.push_str(if let Some(spoken) = pronunciation(form) {
                agree_particle(spoken, particle)
            } else if word.as_str() == form {
                particle
            } else {
                agree_particle(form, particle)
            });
            cursor = word.end() + particle.len();
            if !matched.iter().any(|item| std::ptr::eq(*item, term)) {
                matched.push(term);
            }
        }
        result.push_str(&text[cursor..]);
        (result, matched)
    }
}

fn word_character(ch: char) -> bool {
    WORD_CHARACTER.is_match(ch.encode_utf8(&mut [0; 4]))
}

fn word_ending(after: &str, language: &str) -> Option<&'static str> {
    let boundary = |tail: &str| !tail.chars().next().is_some_and(word_character);
    if boundary(after) {
        return Some("");
    }
    if language != "ko" {
        return None;
    }
    const PARTICLES: &[&str] = &[
        "이라는",
        "라는",
        "라고",
        "이라고",
        "이나",
        "에서",
        "에게",
        "까지",
        "부터",
        "으로",
        "처럼",
        "보다",
        "이랑",
        "은",
        "는",
        "이",
        "가",
        "을",
        "를",
        "와",
        "과",
        "도",
        "에",
        "의",
        "로",
        "만",
    ];
    PARTICLES.iter().copied().find(|&particle| {
        after.strip_prefix(particle).is_some_and(|tail| {
            boundary(tail)
                || ["는", "도", "만"]
                    .iter()
                    .any(|suffix| tail.strip_prefix(suffix).is_some_and(boundary))
        })
    })
}

// Only known pronunciations determine a Korean particle for a Latin
// spelling. Preserve unknown names, version suffixes and units verbatim.
fn pronunciation(form: &str) -> Option<&'static str> {
    match form {
        "Azure" => Some("애저"),
        "Entra ID" => Some("엔트라 아이디"),
        "IdP" => Some("아이디피"),
        "OCI" => Some("오시아이"),
        "SQL" | "SQLcl" | "PL/SQL" | "MySQL" => Some("에스큐엘"),
        "Keycloak" => Some("키클록"),
        "IAM" => Some("아이에이엠"),
        "Oracle" => Some("오라클"),
        "SAML" => Some("새멀"),
        "APEX" => Some("에이펙스"),
        "DB" => Some("디비"),
        "ADB" => Some("에이디비"),
        "MCP" => Some("엠씨피"),
        "VPD" => Some("브이피디"),
        "SSO" => Some("에스에스오"),
        "OIDC" => Some("오아이디씨"),
        "DBA" => Some("디비에이"),
        "MFA" => Some("엠에프에이"),
        "DeepSeek" => Some("딥시크"),
        "DGX Spark" => Some("디지엑스 스파크"),
        "Redis" => Some("레디스"),
        "Kubernetes" => Some("쿠버네티스"),
        "Docker" => Some("도커"),
        "GitHub" => Some("깃허브"),
        "Whisper" => Some("위스퍼"),
        "PostgreSQL" => Some("포스트그레스큐엘"),
        "GPU" => Some("지피유"),
        "VRAM" => Some("브이램"),
        "API" => Some("에이피아이"),
        _ => None,
    }
}

fn agree_particle(form: &str, particle: &'static str) -> &'static str {
    let Some(ch) = form
        .chars()
        .next_back()
        .filter(|ch| ('가'..='힣').contains(ch))
    else {
        return particle;
    };
    let final_consonant = (ch as u32 - '가' as u32) % 28;
    let (consonant, vowel) = match particle {
        "이나" | "나" => ("이나", "나"),
        "이라고" | "라고" => ("이라고", "라고"),
        "이라는" | "라는" => ("이라는", "라는"),
        "은" | "는" => ("은", "는"),
        "이" | "가" => ("이", "가"),
        "을" | "를" => ("을", "를"),
        "과" | "와" => ("과", "와"),
        "으로" | "로" => {
            return if [0, 8].contains(&final_consonant) {
                "로"
            } else {
                "으로"
            }
        }
        _ => return particle,
    };
    if final_consonant == 0 {
        vowel
    } else {
        consonant
    }
}

impl LiveGlossary {
    pub(crate) fn verify_refinement(
        &self,
        source: &str,
        value: &str,
        from: &str,
        to: &str,
    ) -> (String, Option<String>) {
        let (_, terms) = self.apply(source, from, None);
        let (output, found) = self.apply(value, to, Some(&terms));
        let (source_schedule, plain_source) = super::schedule::Schedule::read(source, from);
        let (target_schedule, plain_target) = super::schedule::Schedule::read(&output, to);
        let (plain_source, plain_target) =
            super::translation_check::match_monthly_rate(plain_source, plain_target, from);
        let source_facts = super::translation_check::normalize_money(&plain_source);
        let target_facts = super::translation_check::normalize_money(&plain_target);
        let check = super::translation_check::Verification::for_route(
            &source_facts,
            from,
            to,
            Some(self),
            &terms,
            true,
        );
        let report = check.review(&target_facts);
        if output.trim().is_empty() || has_unexpected_script(&output, to == "ko") {
            return (output, Some("번역 언어 확인".into()));
        }
        let mut warnings = Vec::new();
        let missing: Vec<_> = terms
            .iter()
            .filter(|expected| !found.iter().any(|actual| std::ptr::eq(**expected, *actual)))
            .map(|term| term.form(to))
            .take(4)
            .collect();
        if !missing.is_empty() {
            warnings.push(format!("등록 용어 확인 · {}", missing.join(", ")));
        }
        if let Some(id) = self.missing_identifier(source, &output, from) {
            warnings.push(format!("기술 표기 확인 · {id}"));
        }
        if let Some(warn) = crate::meeting_facts::refinement_warning(source, &output, from) {
            warnings.push(warn.to_owned());
        }
        if let Some(reason) = super::polarity::conflict(source, &output, from) {
            warnings.push(format!("{reason} 확인"));
        } else if check.meaning_repair(&report).is_some() {
            warnings.push("부정 또는 승인 조건 확인".into());
        }
        warnings.extend(
            source_schedule
                .warnings(&target_schedule)
                .into_iter()
                .map(str::to_owned),
        );
        // Unsupported rates and unit conversions cannot be verified by literal counts.
        if super::translation_check::comparable_units(&source_facts)
            && super::translation_check::comparable_units(&target_facts)
        {
            if check.refinement_currency_changed(&report) {
                warnings.push("금액·통화 확인".into());
            } else if check.refinement_numbers_changed(&report) {
                warnings.push("숫자·단위 확인".into());
            }
        }
        (output, (!warnings.is_empty()).then(|| warnings.join(" · ")))
    }

    // Only flag stable identifiers, and let a registered translation override the spelling.
    fn missing_identifier<'a>(&self, source: &'a str, output: &str, from: &str) -> Option<&'a str> {
        static ID: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            r"(?-u:\b)(?:API|SDK|JSON|PDF|USB|HTTPS?|SQL|GPU|CPU|RAM|HTML|CSV|XML|[vV][0-9]+(?:\.[0-9]+){1,4}|[A-Z]{1,8}-?[0-9]{1,6}[A-Z]?)(?-u:\b)"
        ).unwrap()
        });
        let mut ids = ID.find_iter(source).peekable();
        ids.peek()?;
        let registered = self.term_spans(source, from);
        let target = output.to_ascii_lowercase();
        for id in ids {
            if registered
                .iter()
                .any(|span| span.start <= id.start() && id.end() <= span.end)
            {
                continue;
            }
            let name = id.as_str().to_ascii_lowercase();
            let name = name
                .strip_prefix('v')
                .filter(|word| word.contains('.'))
                .unwrap_or(&name);
            let present = target.match_indices(name).any(|(i, _)| {
                let before = &target[..i];
                let left = if name.contains('.') {
                    before.strip_suffix('v').unwrap_or(before)
                } else {
                    before
                };
                let after = &target[i + name.len()..];
                !left.ends_with(|c: char| c.is_ascii_alphanumeric())
                    && !after.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && !(name.contains('.')
                        && after
                            .strip_prefix('.')
                            .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit())))
            });
            if !present {
                return Some(id.as_str());
            }
        }
        None
    }
}
