//! Compare explicit source facts before replacing a live translation.
use super::{
    glossary::{LiveGlossary, Term},
    translation_meaning::Meaning,
};
use crate::translation::LiveMeaningRepair;
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[-+−]?(?:[0-9]+(?:,[0-9]{3})*(?:\.[0-9]+)?|\.[0-9]+)").unwrap());
static COMPOUND_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)[0-9]+(?:\s*(?:[-:/–—−~〜～]|\bto\b|\bthrough\b)\s*[0-9]+)+|[0-9]+(?:\.[0-9]+){2,}",
    )
    .unwrap()
});
static MAGNITUDE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(만|억|조|천|백|thousand\b|million\b|billion\b|trillion\b)").unwrap()
});
static PRECEDING_SCALE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[0-9][,0-9]*\s*[만억조천백]\s*$").unwrap());
static CONTINUED_AMOUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:[0-9,]+|[일이삼사오육칠팔구십백천]+)\s*[만억조천백원]").unwrap()
});
static ENGLISH_COUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(single|one|two|three|four|five|six|seven|eight|nine|ten)\b").unwrap()
});
static KOREAN_COUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[^가-힣])(한|두|세|네|다섯|여섯|일곱|여덟|아홉|열)\s*(?:대|개|명|번)")
        .unwrap()
});
static UNSUPPORTED_UNIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:°|℃|℉|degrees?\b|lbs?\b|pounds?\b|miles?\b|mph\b|feet\b|ft\b|inches\b|온스|파운드|마일|피트|인치)").unwrap()
});
static COMPOSITE_RATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)/\s*[a-z가-힣]+|\b(?:a|an)\s+(?:second|minute|hour|day|week|month|year)\b|(?:초|분|시간|일|주|개월|년|명|킬로그램|kg|킬로미터|km)\s*당").unwrap()
});
static UNSUPPORTED_MEASURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:celsius|fahrenheit|kelvin|square|cubic)\b|[°℃℉⁰¹²³⁴⁵⁶⁷⁸⁹㎠㎢㎡㎣㎤㎥]|[＾\^]\s*[0-9]|섭씨|화씨|제곱").unwrap()
});
static PER_UNIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bper\s+([a-z]+)").unwrap());
static KO_UNIT_END: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:입니다|이에요|예요|이었다|이다|이고|이라서|이라고|이라|이며|이면|입니다만|은|는|이|가|을|를|으로|로|씩|까지|부터|에서|에|의|도|만|당)(?:[^가-힣]|$)").unwrap()
});
static UNIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^\s*(%p|percentage\s+points?(?-u:\b)|퍼센트\s*포인트|%|percent(?-u:\b)|per\s+cent(?-u:\b)|퍼센트|",
        r"euros?(?-u:\b)|eur(?-u:\b)|유로|(?:us\s+)?dollars?(?-u:\b)|usd(?-u:\b)|달러|won(?-u:\b)|krw(?-u:\b)|원|",
        r"gbp(?-u:\b)|yen(?-u:\b)|jpy(?-u:\b)|엔화|",
        r"milligrams?(?-u:\b)|mg(?-u:\b)|밀리그램|kilograms?(?-u:\b)|kg(?-u:\b)|킬로그램|grams?(?-u:\b)|g(?-u:\b)|그램|",
        r"millimet(?:er|re)s?(?-u:\b)|mm(?-u:\b)|밀리미터|centimet(?:er|re)s?(?-u:\b)|cm(?-u:\b)|센티미터|",
        r"kilomet(?:er|re)s?(?-u:\b)|km(?-u:\b)|킬로미터|met(?:er|re)s?(?-u:\b)|m(?-u:\b)|미터|",
        r"millilit(?:er|re)s?(?-u:\b)|ml(?-u:\b)|밀리리터|lit(?:er|re)s?(?-u:\b)|l(?-u:\b)|리터|",
        r"seconds?(?-u:\b)|secs?(?-u:\b)|초|minutes?(?-u:\b)|mins?(?-u:\b)|분|hours?(?-u:\b)|hrs?(?-u:\b)|시간)"
    ))
    .unwrap()
});

#[derive(Debug, Clone, PartialEq, Eq, Ord, PartialOrd)]
struct Value {
    unit: &'static str,
    coefficient: i128,
    decimals: usize,
}

impl Value {
    fn family(&self) -> &'static str {
        match self.unit {
            "eur" | "usd" | "gbp" | "krw" | "jpy" => "currency",
            unit => unit,
        }
    }
}

struct Quantity {
    span: Range<usize>,
    value: Value,
}

pub(super) struct Verification<'a> {
    source: &'a str,
    quantities: Vec<Quantity>,
    glossary: Option<&'a LiveGlossary>,
    names: &'a [&'a Term],
    target_language: &'a str,
    meaning: Meaning,
    scaled_currency: bool,
}

pub(super) struct Review {
    values: Vec<Value>,
    anchors: Vec<(Fact, usize)>,
    missing_names: usize,
    body: String,
    meaning: Meaning,
    // Literal numbers outside supported unit expressions must survive a meaning-only repair.
    other_numbers: Vec<String>,
}

#[derive(PartialEq, Eq)]
enum Fact {
    Quantity,
    Name(usize),
}

impl<'a> Verification<'a> {
    #[cfg(test)]
    pub(super) fn new(
        source: &'a str,
        source_language: &str,
        target_language: &'a str,
        glossary: Option<&'a LiveGlossary>,
        names: &'a [&'a Term],
    ) -> Self {
        Self::for_route(
            source,
            source_language,
            target_language,
            glossary,
            names,
            true,
        )
    }

    pub(super) fn for_route(
        source: &'a str,
        source_language: &str,
        target_language: &'a str,
        glossary: Option<&'a LiveGlossary>,
        names: &'a [&'a Term],
        scaled_currency: bool,
    ) -> Self {
        let names_in_source = glossary.map_or_else(Vec::new, |glossary| {
            glossary.matching_terms(source, source_language, Some(names))
        });
        let quantities = quantities(source, &names_in_source, scaled_currency);
        Self {
            source,
            quantities,
            glossary,
            names,
            target_language,
            meaning: Meaning::read(source, source_language),
            scaled_currency,
        }
    }

    pub(super) fn review(&self, text: &str) -> Review {
        let names = self.glossary.map_or_else(Vec::new, |glossary| {
            glossary.matching_terms(text, self.target_language, Some(self.names))
        });
        let quantities = quantities(text, &names, self.scaled_currency);
        let missing_names = self
            .names
            .iter()
            .filter(|expected| {
                !names
                    .iter()
                    .any(|(_, actual)| std::ptr::eq(*actual, **expected))
            })
            .count();
        let mut spans: Vec<_> = names
            .into_iter()
            .filter_map(|(span, term)| {
                self.names
                    .iter()
                    .position(|name| std::ptr::eq(*name, term))
                    .map(|id| (span, Fact::Name(id)))
            })
            .chain(
                quantities
                    .iter()
                    .map(|quantity| (quantity.span.clone(), Fact::Quantity)),
            )
            .collect();
        spans.sort_by_key(|(span, _)| span.start);
        let mut body = String::new();
        let mut anchors = Vec::new();
        let mut start = 0;
        for (span, fact) in spans {
            push_body(&mut body, &text[start..span.start]);
            anchors.push((fact, body.trim_end().len()));
            start = span.end;
        }
        push_body(&mut body, &text[start..]);
        let mut other_numbers: Vec<_> = NUMBER
            .find_iter(text)
            .filter(|number| {
                !quantities
                    .iter()
                    .any(|quantity| quantity.span.contains(&number.start()))
            })
            .map(|number| (number.start(), number.as_str().replace(',', "")))
            .collect();
        let (pattern, words): (&Regex, &[&str]) = match self.target_language {
            "ko" => (
                &KOREAN_COUNT,
                &[
                    "한", "두", "세", "네", "다섯", "여섯", "일곱", "여덟", "아홉", "열",
                ],
            ),
            _ => (
                &ENGLISH_COUNT,
                &[
                    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
                ],
            ),
        };
        for word in pattern
            .captures_iter(text)
            .filter_map(|captures| captures.get(1))
        {
            let lower = word.as_str().to_ascii_lowercase();
            let spelling = if lower == "single" {
                "one"
            } else {
                lower.as_str()
            };
            if let Some(value) = words.iter().position(|word| *word == spelling) {
                other_numbers.push((word.start(), (value + 1).to_string()));
            }
        }
        other_numbers.sort_by_key(|entry| entry.0);
        Review {
            meaning: Meaning::read(text, self.target_language),
            other_numbers: other_numbers
                .into_iter()
                .map(|(_, number)| number)
                .collect(),
            values: quantities
                .into_iter()
                .map(|quantity| quantity.value)
                .collect(),
            missing_names,
            anchors,
            body: body.trim_end().to_owned(),
        }
    }

    // Offline comparison is advisory: flag even a missing quantity. Live
    // repairs remain more conservative because they can replace a displayed line.
    pub(super) fn refinement_numbers_changed(&self, draft: &Review) -> bool {
        sorted_values(self.quantities.iter().map(|q| &q.value))
            != sorted_values(draft.values.iter())
    }

    pub(super) fn refinement_currency_changed(&self, draft: &Review) -> bool {
        let currency = |value: &&Value| value.family() == "currency";
        sorted_values(self.quantities.iter().map(|q| &q.value).filter(currency))
            != sorted_values(draft.values.iter().filter(currency))
    }

    pub(super) fn needs_revision(&self, first: &Review) -> bool {
        first.missing_names == 1 || first.missing_names == 0 && self.numeric_mismatch(first)
    }

    fn same_quantities(&self, first: &Review, revised: &Review) -> bool {
        if self.numeric_mismatch(first) {
            let candidate = sorted_values(revised.values.iter());
            let expected = sorted_values(self.quantities.iter().map(|quantity| &quantity.value));
            candidate == expected
                && (first.values.len() == 1
                    || revised
                        .values
                        .iter()
                        .map(Value::family)
                        .eq(first.values.iter().map(Value::family)))
        } else {
            first.values == revised.values
        }
    }

    pub(super) fn meaning_repair(&self, first: &Review) -> Option<LiveMeaningRepair> {
        self.meaning.repair(&first.meaning)
    }

    pub(super) fn accepts_meaning(&self, first: &Review, revised: &Review) -> bool {
        let mut revised_names = revised
            .anchors
            .iter()
            .filter(|(fact, _)| matches!(fact, Fact::Name(_)));
        let first_words = first.body.to_ascii_lowercase();
        let revised_words = revised.body.to_ascii_lowercase();
        let has_word = |body: &str, word: &str| {
            body.split(|c: char| !c.is_ascii_alphanumeric())
                .any(|part| part == word)
        };
        let source_words_preserved = self
            .source
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| word.len() > 1 && word.bytes().any(|byte| byte.is_ascii_alphabetic()))
            .map(str::to_ascii_lowercase)
            .all(|word| !has_word(&first_words, &word) || has_word(&revised_words, &word));
        self.meaning.restored_by(&first.meaning, &revised.meaning)
            && (self.target_language != "en" || source_words_preserved)
            && revised.missing_names == 0
            && first
                .anchors
                .iter()
                .filter(|(fact, _)| matches!(fact, Fact::Name(_)))
                .all(|(name, _)| {
                    revised_names
                        .by_ref()
                        .any(|(revised_name, _)| name == revised_name)
                })
            && self.same_quantities(first, revised)
            && first.other_numbers == revised.other_numbers
    }

    pub(super) fn accepts(&self, first: &Review, revised: &Review) -> bool {
        let mut revised_anchors = revised.anchors.iter();
        revised.missing_names == 0
            && self.same_quantities(first, revised)
            && revised.body == first.body
            && revised.anchors.len() == first.anchors.len() + first.missing_names
            && first
                .anchors
                .iter()
                .all(|anchor| revised_anchors.by_ref().any(|revised| revised == anchor))
    }

    pub(super) fn required_quantities(&self, first: &Review) -> Vec<&str> {
        if !self.numeric_mismatch(first) {
            return Vec::new();
        }
        self.quantities
            .iter()
            .map(|quantity| &self.source[quantity.span.clone()])
            .collect()
    }

    fn numeric_mismatch(&self, review: &Review) -> bool {
        // A number expressed in words, or an unsupported format, may be correct.
        // Require explicit comparable quantities on both sides before retrying numerals.
        let source = sorted_values(self.quantities.iter().map(|quantity| &quantity.value));
        if source.is_empty() || source.len() != review.values.len() {
            return false;
        }
        let target = sorted_values(review.values.iter());
        let mut source_families: Vec<_> = source.iter().map(|value| value.family()).collect();
        let mut target_families: Vec<_> = target.iter().map(|value| value.family()).collect();
        source_families.sort_unstable();
        target_families.sort_unstable();
        // Pair multiple quantities only when every dimension is independently identifiable.
        let comparable = source_families == target_families
            && (source.len() == 1 || source_families.iter().all(|unit| !unit.is_empty()))
            && source_families.windows(2).all(|pair| pair[0] != pair[1]);
        comparable && source != target
    }
}

fn sorted_values<'a>(values: impl Iterator<Item = &'a Value>) -> Vec<&'a Value> {
    let mut values: Vec<_> = values.collect();
    values.sort_unstable();
    values
}

fn push_body(body: &mut String, text: &str) {
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !body.is_empty() && !body.ends_with(' ') {
                body.push(' ');
            }
        } else {
            if matches!(ch, '.' | ',' | '?' | '!' | ':' | ';') && body.ends_with(' ') {
                body.pop();
            }
            body.push(ch);
        }
    }
}

pub(super) fn comparable_units(text: &str) -> bool {
    !UNSUPPORTED_MEASURE.is_match(text)
        && !COMPOSITE_RATE.is_match(text)
        && !PER_UNIT
            .captures_iter(text)
            .any(|part| !part[1].eq_ignore_ascii_case("cent"))
}

fn quantities(text: &str, names: &[(Range<usize>, &Term)], scaled_currency: bool) -> Vec<Quantity> {
    if !comparable_units(text) {
        return Vec::new();
    }
    let compounds: Vec<_> = COMPOUND_NUMBER
        .find_iter(text)
        .map(|span| span.range())
        .collect();
    let mut quantities = Vec::new();
    for number in NUMBER.find_iter(text) {
        if compounds
            .iter()
            .any(|span| span.start < number.end() && number.start() < span.end)
        {
            continue;
        }
        let before = &text[..number.start()];
        let after = &text[number.end()..];
        if before
            .strip_suffix(',')
            .and_then(|part| part.chars().next_back())
            .is_some_and(|ch| ch.is_ascii_digit())
            || after
                .strip_prefix(',')
                .and_then(|part| part.chars().next())
                .is_some_and(|ch| ch.is_ascii_digit())
        {
            continue;
        }
        let magnitude = MAGNITUDE
            .captures(after)
            .and_then(|captures| captures.get(1));
        if magnitude.is_some() && !scaled_currency {
            continue;
        }
        let scale_end = magnitude.map_or(0, |m| m.end());
        let unit_text = &after[scale_end..];
        if UNSUPPORTED_UNIT.is_match(unit_text) {
            continue;
        }
        let left = before.trim_end();
        let currency = left
            .chars()
            .next_back()
            .and_then(|symbol| Some((symbol_unit(symbol)?, symbol.len_utf8())));
        let unit_found = UNIT.captures(unit_text).and_then(|m| m.get(1));
        let suffix = unit_found
            .filter(|m| {
                let trailing = &unit_text[m.end()..];
                !m.as_str().chars().last().is_some_and(korean_letter)
                    || !trailing.chars().next().is_some_and(korean_letter)
                    || KO_UNIT_END.is_match(trailing)
            })
            .and_then(|m| unit(m.as_str()).map(|u| (u, m.end())));
        if before.chars().next_back().is_some_and(identifier_character)
            || suffix.is_none() && after.chars().next().is_some_and(identifier_character)
        {
            continue;
        }
        let (unit, factor) = match (currency, suffix) {
            (Some((prefix, _)), Some(((suffix, _), _))) if prefix != suffix => continue,
            (Some((prefix, _)), _) => (prefix, 1),
            (None, Some((value, _))) => value,
            (None, None) => ("", 1),
        };
        if scaled_currency
            && unit == "krw"
            && (PRECEDING_SCALE.is_match(before)
                || magnitude.is_some() && CONTINUED_AMOUNT.is_match(unit_text))
        {
            continue;
        }
        // A magnitude may also be part of a model name or a unit-less number.
        // Interpret scales only for explicitly denominated money.
        let factor = if let Some(magnitude) = magnitude {
            if !matches!(unit, "eur" | "usd" | "gbp" | "krw" | "jpy") {
                continue;
            }
            let multiplier = match magnitude.as_str().to_ascii_lowercase().as_str() {
                "백" => 100,
                "천" | "thousand" => 1_000,
                "만" => 10_000,
                "million" => 1_000_000,
                "억" => 100_000_000,
                "billion" => 1_000_000_000,
                "조" | "trillion" => 1_000_000_000_000,
                _ => continue,
            };
            factor * multiplier
        } else {
            factor
        };
        let start = currency.map_or(number.start(), |(_, size)| left.len() - size);
        if currency.is_some() && text[..start].trim_end().ends_with(['-', '+', '−']) {
            continue;
        }
        let end = number.end() + scale_end + suffix.map_or(0, |(_, size)| size);
        if names
            .iter()
            .any(|(span, _)| span.start < end && start < span.end)
        {
            continue;
        }
        if let Some(value) = value(number.as_str(), unit, factor) {
            quantities.push(Quantity {
                span: start..end,
                value,
            });
        }
    }
    quantities
}

fn korean_letter(ch: char) -> bool {
    ('가'..='힣').contains(&ch)
}

fn identifier_character(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn value(number: &str, unit: &'static str, factor: i128) -> Option<Value> {
    let (coefficient, decimals) = crate::translation::scaled_decimal(number, factor)?;
    Some(Value {
        unit,
        coefficient,
        decimals,
    })
}

fn symbol_unit(symbol: char) -> Option<&'static str> {
    match symbol {
        '$' => Some("usd"),
        '€' => Some("eur"),
        '₩' => Some("krw"),
        '£' => Some("gbp"),
        _ => None,
    }
}

fn unit(raw: &str) -> Option<(&'static str, i128)> {
    let raw = raw.to_lowercase();
    let raw = raw.trim_end_matches('s');
    Some(match raw {
        "%p" | "percentage point" | "퍼센트포인트" | "퍼센트 포인트" => {
            ("percentage_point", 1)
        }
        "%" | "percent" | "per cent" | "퍼센트" => ("percent", 1),
        "eur" | "euro" | "유로" => ("eur", 1),
        "usd" | "dollar" | "us dollar" | "달러" => ("usd", 1),
        "krw" | "won" | "원" => ("krw", 1),
        "gbp" => ("gbp", 1),
        "jpy" | "yen" | "엔화" => ("jpy", 1),
        "mg" | "milligram" | "밀리그램" => ("mg", 1),
        "g" | "gram" | "그램" => ("mg", 1_000),
        "kg" | "kilogram" | "킬로그램" => ("mg", 1_000_000),
        "mm" | "millimeter" | "millimetre" | "밀리미터" => ("mm", 1),
        "cm" | "centimeter" | "centimetre" | "센티미터" => ("mm", 10),
        "m" | "meter" | "metre" | "미터" => ("mm", 1_000),
        "km" | "kilometer" | "kilometre" | "킬로미터" => ("mm", 1_000_000),
        "ml" | "milliliter" | "millilitre" | "밀리리터" => ("ml", 1),
        "l" | "liter" | "litre" | "리터" => ("ml", 1_000),
        "sec" | "second" | "초" => ("second", 1),
        "min" | "minute" | "분" => ("second", 60),
        "hr" | "hour" | "시간" => ("second", 3_600),
        _ => return None,
    })
}

/// Compare explicit currency codes and compound won amounts after capture.
/// Rewriting the input of a live repair would break its original byte offsets.
pub(super) fn normalize_money(text: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    static PREFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(USD|KRW|GBP|EUR)\s*([0-9])").unwrap());
    static WON: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?-u:\b)(?:[0-9]+(?:,[0-9]{3})*\s*(?:천만|백만|십만|억|만|천|백|조)\s*)+(?:[0-9]+(?:,[0-9]{3})*\s*)?원"
    ).unwrap()
    });
    static PIECE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"([0-9]+(?:,[0-9]{3})*)\s*(천만|백만|십만|억|만|천|백|조)?").unwrap()
    });
    fn won(raw: &str) -> Option<i128> {
        let mut total = 0i128;
        let mut previous = i128::MAX;
        for part in PIECE.captures_iter(raw) {
            let scale = match part.get(2).map(|m| m.as_str()) {
                Some("조") => 1_000_000_000_000,
                Some("억") => 100_000_000,
                Some("천만") => 10_000_000,
                Some("백만") => 1_000_000,
                Some("십만") => 100_000,
                Some("만") => 10_000,
                Some("천") => 1000,
                Some("백") => 100,
                _ => 1,
            };
            let amount = crate::translation::scaled_decimal(&part[1], scale)?.0;
            if scale >= previous || amount >= previous {
                return None;
            }
            previous = scale;
            total = total.checked_add(amount)?;
        }
        Some(total)
    }
    let coded = PREFIX.replace_all(text, |c: &regex::Captures<'_>| {
        let symbol = match c[1].to_ascii_uppercase().as_str() {
            "USD" => "$",
            "KRW" => "₩",
            "GBP" => "£",
            _ => "€",
        };
        format!("{symbol}{}", &c[2])
    });
    if !coded.contains('원') {
        return coded;
    }
    let result = WON.replace_all(&coded, |c: &regex::Captures<'_>| {
        let start = c.get(0).unwrap().start();
        if coded[..start].ends_with(['.', ',']) {
            return c[0].to_owned();
        }
        won(&c[0])
            .map(|v| format!("{v}원"))
            .unwrap_or_else(|| c[0].to_owned())
    });
    match result {
        Cow::Borrowed(_) => coded,
        Cow::Owned(s) => Cow::Owned(s),
    }
}

/// A known matching monthly denominator can be removed before comparing
/// prices. Keep the general guard for other rates and unit conversions.
pub(super) fn match_monthly_rate<'a>(
    mut source: std::borrow::Cow<'a, str>,
    mut target: std::borrow::Cow<'a, str>,
    from: &str,
) -> (std::borrow::Cow<'a, str>, std::borrow::Cow<'a, str>) {
    static MONTHLY_KO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:^|\s)(?:매달|매월|월간|월)\s*[₩$€£]?[0-9]|(?:원|달러|유로)\s*/\s*월")
            .unwrap()
    });
    static MONTHLY_EN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(?:a|per|each)\s+month\b").unwrap());
    let (ko, en) = if from == "ko" {
        (&mut source, &mut target)
    } else {
        (&mut target, &mut source)
    };
    if MONTHLY_KO.is_match(ko) && MONTHLY_EN.is_match(en) {
        *en = std::borrow::Cow::Owned(MONTHLY_EN.replace_all(en, "monthly").into_owned());
    }
    (source, target)
}

/// Surface money for manual comparison even when an ASR error was faithfully
/// translated. This hint neither declares a mismatch nor triggers a retry.
pub(crate) fn mentions_money(text: &str) -> bool {
    static MONEY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?i)(?:[$€£₩¥]\s*[-+−]?\s*[0-9]|(?:USD|EUR|KRW|GBP|JPY)\s*[0-9]|",
        r"[0-9][0-9.,]*\s*(?:천만|백만|십만|억|만|천|백|조)?\s*(?:원|달러|유로|엔화|파운드)|",
        r"(?:[0-9]|\b(?:hundred|thousand|million|billion|trillion))\s*(?:USD|EUR|KRW|GBP|JPY|dollars?|won|euros?|yen|pounds?)\b)"
    )).unwrap()
    });
    MONEY.is_match(text)
}
