//! Post-session checks only. Hide recognized dates and clocks from generic
//! number comparisons so e.g. 3월 12일 and March 12 compare as one fact.
use regex::{Captures, Regex};
use std::{borrow::Cow, sync::LazyLock};

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const HOURS: [&str; 12] = [
    "한", "두", "세", "네", "다섯", "여섯", "일곱", "여덟", "아홉", "열", "열한", "열두",
];
const DAYS: [(&str, &str); 7] = [
    ("월요일", "monday"),
    ("화요일", "tuesday"),
    ("수요일", "wednesday"),
    ("목요일", "thursday"),
    ("금요일", "friday"),
    ("토요일", "saturday"),
    ("일요일", "sunday"),
];

fn pattern(raw: &str) -> Regex {
    Regex::new(raw).unwrap()
}

static ISO: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?-u:\b)(?<year>[12][0-9]{3})[-./](?<month>[01]?[0-9])[-./](?<day>[0-3]?[0-9])(?-u:\b)",
    )
});
static KO_DATE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?-u:\b)(?:(?<year>[12][0-9]{3})\s*년\s*)?(?<month>[01]?[0-9])\s*월\s*(?<day>[0-3]?[0-9])\s*일",
    )
});
static EN_DATE: LazyLock<[Regex; 2]> = LazyLock::new(|| {
    let month = r"(?<month>Jan(?:uary)?|Feb(?:ruary)?|Mar(?:ch)?|Apr(?:il)?|May|Jun(?:e)?|Jul(?:y)?|Aug(?:ust)?|Sep(?:t(?:ember)?)?|Oct(?:ober)?|Nov(?:ember)?|Dec(?:ember)?)\.?";
    let day = r"(?<day>[0-3]?[0-9])(?:st|nd|rd|th)?";
    let year = r"(?:,?\s+(?<year>[12][0-9]{3}))?\b";
    [
        pattern(&format!(r"(?i)\b{month}\s+{day}{year}")),
        pattern(&format!(r"(?i)\b{day}\s+(?:of\s+)?{month}{year}")),
    ]
});
static DAY_NAME: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)[월화수목금토일]요일|\b(?:Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Sunday)\b",
    )
});
static CLOCK: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)(?:오전\s*|오후\s*)?(?-u:\b)(?<hour>[0-2]?[0-9]):(?<minute>[0-5][0-9])(?-u:\b)(?:\s*(?<ap>[ap]\.?m\b\.?))?",
    )
});
// Speech engines sometimes write 2.30pm. Without a meridiem the dot
// could just as well be a price or decimal, so do not treat it as a clock.
static DOT_CLOCK: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"(?i)\b(?<hour>1[0-2]|0?[1-9])\.(?<minute>[0-5][0-9])\s*(?<ap>[ap]\.?m\b\.?)")
});
static EN_HOUR: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\b(?<hour>1[0-2]|0?[1-9])\s*(?<ap>[ap]\.?m\b\.?)"));
static KO_HOUR: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?:오전\s*|오후\s*)?(?<hour>[0-2]?[0-9]|열두|열한|열|아홉|여덟|일곱|여섯|다섯|네|세|두|한)\s*시(?:\s*(?:(?<minute>[0-5]?[0-9])\s*분|(?<half>반)))?",
    )
});
static TIME_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^(?:에|은|는|이|가|쯤|부터|까지|경|로|로부터|입니다|예요|입니다만|쯤에|에도|에는|으로|이고|와|다|야|였다|였다가|라는|라서|께|정도|이면)(?:[^가-힣]|$)",
    )
});

#[derive(Ord, PartialOrd, Eq, PartialEq)]
struct Clock {
    hour: u8,
    minute: u8,
    explicit_half_day: bool,
}

impl Clock {
    fn disagrees(&self, other: &Self) -> bool {
        self.minute != other.minute
            || if self.explicit_half_day && other.explicit_half_day {
                self.hour != other.hour
            } else {
                self.hour % 12 != other.hour % 12
            }
    }
}

#[derive(Default)]
pub(super) struct Schedule {
    dates: Vec<(Option<u16>, u8, u8)>,
    clocks: Vec<Clock>,
    weekdays: Vec<usize>,
}

fn date(c: &Captures<'_>) -> Option<(Option<u16>, u8, u8)> {
    let m = c.name("month")?.as_str();
    let month = m.parse::<u8>().ok().or_else(|| {
        MONTHS
            .iter()
            .position(|s| m.get(..3).is_some_and(|m| m.eq_ignore_ascii_case(s)))
            .map(|i| (i + 1) as u8)
    })?;
    let day = c.name("day")?.as_str().parse().ok()?;
    let year = c.name("year").and_then(|v| v.as_str().parse().ok());
    ((1..=12).contains(&month) && (1..=31).contains(&day)).then_some((year, month, day))
}

fn clock(c: &Captures<'_>) -> Option<Clock> {
    let h = c.name("hour")?.as_str();
    let mut hour = h
        .parse::<u8>()
        .ok()
        .or_else(|| HOURS.iter().position(|s| *s == h).map(|i| (i + 1) as u8))?;
    let minute = c
        .name("minute")
        .and_then(|v| v.as_str().parse().ok())
        .unwrap_or(if c.name("half").is_some() { 30 } else { 0 });
    let ap = c
        .name("ap")
        .map(|ap| ap.as_str().to_ascii_lowercase().starts_with('p'))
        .or_else(|| c[0].starts_with("오전").then_some(false))
        .or_else(|| c[0].starts_with("오후").then_some(true));
    let explicit = ap.is_some() || !(1..=12).contains(&hour);
    if let Some(pm) = ap {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + if pm { 12 } else { 0 };
    }
    (hour < 24).then_some(Clock {
        hour,
        minute,
        explicit_half_day: explicit,
    })
}

impl Schedule {
    pub(super) fn read<'a>(text: &'a str, language: &str) -> (Self, Cow<'a, str>) {
        let mut result = Self::default();
        let mut dates = vec![];
        let mut clocks = vec![];
        let mut spans = vec![];
        let ko = language == "ko";
        let mut take = |c: &Captures<'_>, korean_hour: bool| {
            let span = c.get(0).unwrap().range();
            if spans
                .iter()
                .any(|s: &std::ops::Range<usize>| s.start < span.end && span.start < s.end)
            {
                return;
            }
            if korean_hour {
                let next = &text[span.end..];
                let prev = &text[..span.start];
                if next.starts_with(|c: char| ('가'..='힣').contains(&c))
                    && !TIME_SUFFIX.is_match(next)
                {
                    return;
                }
                if prev.ends_with(|c: char| c.is_alphanumeric())
                    && !c[0].starts_with("오전")
                    && !c[0].starts_with("오후")
                {
                    return;
                }
            }
            if c.name("month").is_some() {
                let Some(d) = date(c) else { return };
                dates.push((span.start, d));
            } else {
                let Some(t) = clock(c) else { return };
                clocks.push((span.start, t));
            }
            spans.push(span);
        };
        for c in ISO.captures_iter(text) {
            take(&c, false);
        }
        if ko {
            for c in KO_DATE.captures_iter(text) {
                take(&c, false);
            }
        } else {
            for c in DOT_CLOCK.captures_iter(text) {
                take(&c, false);
            }
            for re in EN_DATE.iter() {
                for c in re.captures_iter(text) {
                    take(&c, false);
                }
            }
        }
        for c in CLOCK.captures_iter(text) {
            take(&c, false);
        }
        let standalone = if ko { &*KO_HOUR } else { &*EN_HOUR };
        for c in standalone.captures_iter(text) {
            take(&c, ko);
        }
        dates.sort_unstable();
        clocks.sort_unstable();
        result.dates = dates.into_iter().map(|d| d.1).collect();
        result.clocks = clocks.into_iter().map(|d| d.1).collect();
        for day in DAY_NAME.find_iter(text) {
            if let Some(i) = DAYS
                .iter()
                .position(|(a, b)| *a == day.as_str() || b.eq_ignore_ascii_case(day.as_str()))
            {
                result.weekdays.push(i);
            }
        }
        if spans.is_empty() {
            return (result, Cow::Borrowed(text));
        }
        spans.sort_by_key(|r| r.start);
        let mut masked = String::with_capacity(text.len());
        let mut last = 0;
        for span in spans {
            masked.push_str(&text[last..span.start]);
            masked.push(' ');
            last = span.end;
        }
        masked.push_str(&text[last..]);
        (result, Cow::Owned(masked))
    }

    pub(super) fn warnings(&self, other: &Self) -> Vec<&'static str> {
        let mut result = Vec::new();
        if self.dates != other.dates {
            result.push("날짜 확인");
        }
        if self.weekdays != other.weekdays {
            result.push("요일 확인");
        }
        if self.clocks.len() != other.clocks.len()
            || self
                .clocks
                .iter()
                .zip(&other.clocks)
                .any(|(a, b)| a.disagrees(b))
        {
            result.push("시각·오전/오후 확인");
        }
        result
    }
}
