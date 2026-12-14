use crate::Direction;
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

// Restrict matching to explicit units and keep product versions and unqualified
// digits out of this check. Korean particles can attach directly to the unit.
static KOREAN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?ix)(?P<number>",
        r"[-+−]?(?:[0-9]+(?:,[0-9]{3})*(?:\.[0-9]+)?|[0-9영공일이삼사오육칠팔구십백천]+)",
        r"(?:[\x20\t]*[만억조](?:[\x20\t]*(?:[0-9]+(?:,[0-9]{3})+|[0-9일이삼사오육칠팔구십백천]+))?)*",
        r"|[만억조]|(?:스물|스무|서른|마흔|쉰|예순|일흔|여든|아흔|열)(?:[\x20\t]*(?:한|두|세|네|다섯|여섯|일곱|여덟|아홉))?",
        r"|한|두|세|네|다섯|여섯|일곱|여덟|아홉)",
        r"[\x20\t]*(?P<unit>원|달러|유로|대)"
    )).unwrap()
});
static ENGLISH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?ix)(?:(?P<prefix>₩|\$|€|\bKRW\b|\bUSD\b|\bEUR\b)[\x20\t]*)?",
        r"(?P<number>[-+−]?[0-9]+(?:,[0-9]{3})*(?:\.[0-9]+)?",
        r"|(?:ninety|eighty|seventy|sixty|fifty|forty|thirty|twenty)(?:[-\x20](?:one|two|three|four|five|six|seven|eight|nine))?",
        r"|(?:nineteen|eighteen|seventeen|sixteen|fifteen|fourteen|thirteen|twelve|eleven|ten|nine|eight|seven|six|five|four|three|two|one))",
        r"(?:[\x20\t]+(?P<scale>thousand|million|billion|trillion)\b)?",
        r"(?:[\x20\t]*(?P<unit>won\b|krw\b|(?:us[\x20\t]+)?dollars?\b|usd\b|euros?\b|eur\b|",
        r"units?\b|devices?\b|machines?\b|computers?\b|servers?\b))?"
    )).unwrap()
});
static KOREAN_PARTICLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:가량|정도|이상|이하|짜리|입니다|이에요|예요|이었다|이다|이고|이라서|이라고|이며|이면|이라|은|는|이|가|을|를|으로|로|씩|까지|부터|에서|에|의|도|만|와|과|하고|보다)(?:$|[^가-힣])").unwrap()
});
static EQUIPMENT_NOUN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:장비|기기|서버|컴퓨터|스튜디오|노트북|스파크|spark|맥스|gpu)[ \t]*$")
        .unwrap()
});
static ENGLISH_COUNT_NOUN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[ \t]+(?:(?:[A-Z][A-Za-z0-9-]*[ \t]+){0,2}[A-Z][A-Za-z0-9-]*s\b|of them\b)")
        .unwrap()
});
static ENGLISH_NUMBER_TAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:hundred|thousand|million|billion|trillion|point)(?:[ \t]+and)?[ \t]+$")
        .unwrap()
});
static KOREAN_RANGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?P<num>[-+−]?(?:[0-9]+(?:,[0-9]{3})*(?:\.[0-9]+)?|[영공일이삼사오육칠팔구십백천]+)[ \t]*[만억조]?)[ \t]*(?:에서|부터|–|~|～)[ \t]*$").unwrap()
});
static ENGLISH_RANGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?P<num>[-+−]?[0-9]+(?:,[0-9]{3})*(?:\.[0-9]+)?)(?:[ \t]+(?P<scale>thousand|million|billion|trillion))?[ \t]*(?:\bto\b|–|~|-)[ \t]*$").unwrap()
});

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Number(i128, u32);

impl Number {
    fn digits(raw: &str, factor: i128) -> Option<Self> {
        let (coefficient, decimals) = crate::translation::scaled_decimal(raw, factor)?;
        Some(Self(coefficient, decimals.try_into().ok()?))
    }

    fn display(self) -> String {
        let digits = self.0.unsigned_abs().to_string();
        let mut padded = format!("{digits:0>width$}", width = self.1 as usize + 1);
        let integer_end = padded.len() - self.1 as usize;
        if self.1 > 0 {
            padded.insert(integer_end, '.');
        }
        for at in (1..integer_end)
            .rev()
            .filter(|at| (integer_end - at) % 3 == 0)
        {
            padded.insert(at, ',');
        }
        if self.0 < 0 {
            padded.insert(0, '-');
        }
        padded
    }

    fn compare(self, other: Self) -> Option<std::cmp::Ordering> {
        let decimals = self.1.max(other.1);
        let left = self.0.checked_mul(10i128.checked_pow(decimals - self.1)?)?;
        let right = other
            .0
            .checked_mul(10i128.checked_pow(decimals - other.1)?)?;
        Some(left.cmp(&right))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Won,
    Dollar,
    Euro,
    Equipment,
}

impl Unit {
    fn parse(raw: &str) -> Option<Self> {
        Some(match raw.to_ascii_lowercase().as_str() {
            "원" | "₩" | "won" | "krw" => Self::Won,
            "달러" | "$" | "usd" | "dollar" | "dollars" | "us dollar" | "us dollars" => {
                Self::Dollar
            }
            "유로" | "€" | "eur" | "euro" | "euros" => Self::Euro,
            "대" | "unit" | "units" | "device" | "devices" | "machine" | "machines"
            | "computer" | "computers" | "server" | "servers" => Self::Equipment,
            _ => return None,
        })
    }

    fn display(self, korean: bool, singular: bool) -> &'static str {
        match (self, korean, singular) {
            (Self::Won, true, _) => "원",
            (Self::Won, false, _) => " won",
            (Self::Dollar, true, _) => "달러",
            (Self::Dollar, false, true) => " US dollar",
            (Self::Dollar, false, false) => " US dollars",
            (Self::Euro, true, _) => "유로",
            (Self::Euro, false, true) => " euro",
            (Self::Euro, false, false) => " euros",
            (Self::Equipment, true, _) => "대",
            (Self::Equipment, false, true) => " unit",
            (Self::Equipment, false, false) => " units",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Quantity(Number, Unit);

impl Quantity {
    fn display(self, korean: bool) -> String {
        format!(
            "{}{}",
            self.0.display(),
            self.1.display(korean, self.0 == Number(1, 0))
        )
    }
}

struct Match {
    range: Range<usize>,
    value: Quantity,
}

fn korean_number(raw: &str) -> Option<Number> {
    let last = raw.chars().next_back()?;
    let scale = match last {
        '만' => 10_000,
        '억' => 100_000_000,
        '조' => 1_000_000_000_000,
        _ => 1,
    };
    let coefficient = if scale > 1 {
        raw[..raw.len() - last.len_utf8()].trim_end()
    } else {
        raw
    };
    if let Some(number) = Number::digits(coefficient, scale) {
        return Some(number);
    }
    if let Some(number) = native_korean(coefficient) {
        return Some(Number(i128::from(number) * scale, 0));
    }
    let mut total = 0i128;
    let mut group = 0i128;
    let mut digit = None;
    let mut last_large = i128::MAX;
    let mut last_small = 10_000;
    for c in raw.chars().filter(|c| !c.is_whitespace() && *c != ',') {
        if let Some(d) = c.to_digit(10) {
            digit = Some(
                digit
                    .unwrap_or(0i128)
                    .checked_mul(10)?
                    .checked_add(i128::from(d))?,
            );
            continue;
        }
        if let Some(d) = "영일이삼사오육칠팔구"
            .chars()
            .position(|x| x == c)
            .or((c == '공').then_some(0))
        {
            if digit.is_some() {
                return None;
            }
            digit = Some(d as i128);
            continue;
        }
        let multiplier = match c {
            '십' => 10,
            '백' => 100,
            '천' => 1_000,
            '만' => 10_000,
            '억' => 100_000_000,
            '조' => 1_000_000_000_000,
            _ => return None,
        };
        if multiplier < 10_000 {
            if multiplier >= last_small {
                return None;
            }
            group = group.checked_add(digit.take().unwrap_or(1).checked_mul(multiplier)?)?;
            last_small = multiplier;
        } else {
            if multiplier >= last_large {
                return None;
            }
            let section = group.checked_add(digit.take().unwrap_or(i128::from(group == 0)))?;
            total = total.checked_add(section.checked_mul(multiplier)?)?;
            group = 0;
            last_large = multiplier;
            last_small = 10_000;
        }
    }
    Some(Number(
        total.checked_add(group)?.checked_add(digit.unwrap_or(0))?,
        0,
    ))
}

fn native_korean(raw: &str) -> Option<u8> {
    let digits = [
        "한", "두", "세", "네", "다섯", "여섯", "일곱", "여덟", "아홉",
    ];
    if let Some(digit) = digits.iter().position(|digit| raw == *digit) {
        return Some(digit as u8 + 1);
    }
    let tens = [
        "열", "스물", "서른", "마흔", "쉰", "예순", "일흔", "여든", "아흔",
    ];
    if raw == "스무" {
        return Some(20);
    }
    let (position, last) = tens
        .iter()
        .enumerate()
        .find_map(|(i, prefix)| raw.strip_prefix(prefix).map(|last| (i, last.trim_start())))?;
    let ones = if last.is_empty() {
        0
    } else {
        digits.iter().position(|digit| last == *digit)? as u8 + 1
    };
    Some((position as u8 + 1) * 10 + ones)
}

fn english_number(raw: &str, scale: Option<&str>) -> Option<Number> {
    let factor = match scale.map(str::to_ascii_lowercase).as_deref() {
        None => 1,
        Some("thousand") => 1_000,
        Some("million") => 1_000_000,
        Some("billion") => 1_000_000_000,
        Some("trillion") => 1_000_000_000_000,
        _ => return None,
    };
    if let Some(number) = Number::digits(raw, factor) {
        return Some(number);
    }
    let words = raw.to_ascii_lowercase();
    let ones = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    let tens = [
        "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    let lookup = |word| ones.iter().position(|one| *one == word).map(|n| n as i128);
    let number = if let Some(number) = lookup(words.as_str()) {
        number
    } else {
        let (prefix, suffix) = words.split_once(['-', ' ']).unwrap_or((&words, ""));
        let base = tens.iter().position(|ten| *ten == prefix)? as i128 * 10 + 20;
        base + if suffix.is_empty() {
            0
        } else {
            lookup(suffix)?
        }
    };
    Some(Number(number * factor, 0))
}

fn standalone(text: &str, range: &Range<usize>, korean: bool) -> bool {
    let before = text[..range.start].chars().next_back();
    if before.is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ','))
        || korean && before.is_some_and(|c| ('가'..='힣').contains(&c))
    {
        return false;
    }
    let following = &text[range.end..];
    !following.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && (!korean
            || !following.starts_with(|c: char| ('가'..='힣').contains(&c))
            || KOREAN_PARTICLE.is_match(following))
}

fn matches(text: &str, korean: bool, is_source: bool) -> Vec<Match> {
    if korean {
        KOREAN
            .captures_iter(text)
            .filter_map(|part| {
                let range = part.get(0)?.range();
                if !standalone(text, &range, true) {
                    return None;
                }
                let unit = Unit::parse(&part["unit"])?;
                if is_source
                    && unit == Unit::Equipment
                    && !part[0].ends_with(" 대")
                    && !part[0].ends_with("\t대")
                    && !EQUIPMENT_NOUN.is_match(&text[..range.start])
                {
                    return None;
                }
                Some(Match {
                    range,
                    value: Quantity(korean_number(&part["number"])?, unit),
                })
            })
            .collect()
    } else {
        ENGLISH
            .captures_iter(text)
            .filter_map(|part| {
                let mut range = part.get(0)?.range();
                if !standalone(text, &range, false)
                    || ENGLISH_NUMBER_TAIL.is_match(&text[..range.start])
                {
                    return None;
                }
                let prefix = part.name("prefix").and_then(|m| Unit::parse(m.as_str()));
                let suffix = part.name("unit").and_then(|m| Unit::parse(m.as_str()));
                if matches!((prefix, suffix), (Some(a), Some(b)) if a != b) {
                    return None;
                }
                let unit = if let Some(unit) = prefix.or(suffix) {
                    unit
                } else {
                    if is_source || part.name("scale").is_some() {
                        return None;
                    }
                    let noun = ENGLISH_COUNT_NOUN.find(&text[range.end..])?;
                    range.end += noun.end();
                    Unit::Equipment
                };
                let number =
                    english_number(&part["number"], part.name("scale").map(|m| m.as_str()))?;
                Some(Match {
                    range,
                    value: Quantity(number, unit),
                })
            })
            .collect()
    }
}

fn range_lower(text: &str, upper: &Match, korean: bool, recent: &[Quantity]) -> Option<Match> {
    let Quantity(top, unit) = upper.value;
    if unit == Unit::Equipment {
        return None;
    }
    let before = &text[..upper.range.start];
    let number = if korean {
        &*KOREAN_RANGE
    } else {
        &*ENGLISH_RANGE
    };
    let parts = number.captures(before)?;
    let raw = parts.name("num")?;
    let range = raw.range();
    if !standalone(text, &range, korean) && !korean {
        return None;
    }
    if korean
        && before[..range.start]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric())
    {
        return None;
    }
    let lower = if korean {
        let raw = raw.as_str().trim_end();
        if raw.ends_with(['만', '억', '조']) {
            korean_number(raw)?
        } else {
            // A bare Korean lower bound can abbreviate a prior amount. Restore
            // the omitted scale only when a nearby explicit price confirms it.
            let upper_raw = KOREAN.captures(&text[upper.range.clone()])?;
            let scale = upper_raw["number"].chars().next_back()?;
            if !matches!(scale, '만' | '억' | '조') {
                return None;
            }
            let expanded = korean_number(&format!("{raw}{scale}"))?;
            recent
                .contains(&Quantity(expanded, unit))
                .then_some(expanded)?
        }
    } else {
        let explicit_scale = parts.name("scale");
        let mut value = english_number(raw.as_str(), explicit_scale.map(|s| s.as_str()))?;
        if explicit_scale.is_none() {
            if let Some(upper_scale) = ENGLISH
                .captures(&text[upper.range.clone()])
                .and_then(|p| p.name("scale"))
            {
                let scaled = english_number(raw.as_str(), Some(upper_scale.as_str()))?;
                if scaled.compare(top)?.is_le() {
                    value = scaled;
                }
            }
        }
        value
    };
    lower.compare(top)?.is_le().then_some(Match {
        range,
        value: Quantity(lower, unit),
    })
}

fn include_ranges(
    text: &str,
    korean: bool,
    primary: Vec<Match>,
    recent: &[Quantity],
) -> Vec<Match> {
    let mut values = Vec::new();
    for upper in primary {
        if let Some(lower) = range_lower(text, &upper, korean, recent) {
            if values
                .last()
                .is_none_or(|previous: &Match| previous.range.end <= lower.range.start)
            {
                values.push(lower);
            }
        }
        values.push(upper);
    }
    values
}

pub(super) struct SourceQuantities<'a> {
    source: &'a str,
    source_korean: bool,
    values: Vec<Match>,
}

impl<'a> SourceQuantities<'a> {
    pub(super) fn new(source: &'a str, direction: Direction) -> Self {
        Self::with_recent(source, direction, [])
    }

    pub(super) fn with_recent(
        source: &'a str,
        direction: Direction,
        recent: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        let source_korean = matches!(direction, Direction::KoreanToEnglish);
        let primary = matches(source, source_korean, true);
        let recent: Vec<_> = if source_korean && !primary.is_empty() {
            recent
                .into_iter()
                .flat_map(|text| {
                    matches(text, true, true)
                        .into_iter()
                        .map(|found| found.value)
                })
                .collect()
        } else {
            Vec::new()
        };
        Self {
            source,
            source_korean,
            values: include_ranges(source, source_korean, primary, &recent),
        }
    }

    pub(super) fn accepts(&self, translation: &str) -> bool {
        self.values.is_empty()
            || include_ranges(
                translation,
                !self.source_korean,
                matches(translation, !self.source_korean, false),
                &[],
            )
            .into_iter()
            .map(|m| m.value)
            .eq(self.values.iter().map(|m| m.value))
    }

    pub(super) fn normalized(&self) -> std::borrow::Cow<'a, str> {
        if self.values.is_empty() {
            return self.source.into();
        }
        self.rewrite(|_, value| value.display(self.source_korean))
            .into()
    }

    pub(super) fn protected(&self) -> (String, Vec<(String, String)>) {
        // Pick a delimiter absent from the source so a literal token cannot be
        // mistaken for a value inserted by the app.
        let mut prefix = "⟦Q".to_owned();
        while self.source.contains(&prefix) {
            prefix.push('Q');
        }
        let mut tokens = Vec::new();
        let masked = self.rewrite(|index, value| {
            let key = format!("{prefix}{}⟧", index + 1);
            tokens.push((key.clone(), value.display(!self.source_korean)));
            key
        });
        (masked, tokens)
    }

    fn rewrite(&self, render: impl FnMut(usize, Quantity) -> String) -> String {
        let mut render = render;
        let mut text = String::new();
        let mut start = 0;
        for (index, found) in self.values.iter().enumerate() {
            text.push_str(&self.source[start..found.range.start]);
            text.push_str(&render(index, found.value));
            start = found.range.end;
        }
        text.push_str(&self.source[start..]);
        text
    }
}
