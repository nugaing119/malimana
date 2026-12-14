//! Conservative, export-only comparisons. The source entries stay in the
//! document and supply the labels, displayed values and evidence references.
use super::paper::reading;
use crate::transcript_store::NoteEntry;
use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;

#[derive(Serialize)]
pub(super) struct Chart {
    title: String,
    source: String,
    #[serde(skip)]
    full_source: String,
    bars: Vec<Bar>,
    pub height: u16,
    stacked: bool,
    accent: &'static str,
}

#[derive(Serialize)]
struct Bar {
    label: String,
    value: String,
    ratio: f64,
}

struct Point<'a> {
    label: &'a str,
    value: &'a str,
    amount: f64,
    unit: &'a str,
    entry: &'a NoteEntry,
}

impl<'a> Point<'a> {
    fn parse(label: &'a str, value: &'a str, entry: &'a NoteEntry) -> Option<Self> {
        static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"^([0-9]{1,9}(?:\.[0-9]{1,6})?)(ms|s|%|GB|MB|초|분|시간|건|명|개|배|원|회)$",
            )
            .unwrap()
        });
        let parts = NUMBER.captures(value)?;
        let amount = parts[1].parse::<f64>().ok()?;
        let unit = parts.get(2)?.as_str();
        let label = label.trim();
        if (unit == "%" && amount > 100.0)
            || label.is_empty()
            || label.chars().count() > 18
            || value.chars().count() > 12
        {
            return None;
        }
        Some(Self {
            label,
            value,
            amount,
            unit,
            entry,
        })
    }
}

impl Chart {
    fn comparison(title: String, points: &[Point], accent: &'static str) -> Option<Self> {
        if !(2..=5).contains(&points.len()) || title.chars().count() > 34 {
            return None;
        }
        let mut sources = Vec::new();
        let mut bars: Vec<Bar> = Vec::new();
        let mut max = 0.0_f64;
        for p in points {
            if p.unit != points[0].unit || bars.iter().any(|bar| bar.label == p.label) {
                return None;
            }
            for id in
                std::iter::once(p.entry.sequence?).chain(p.entry.related_sequences.iter().copied())
            {
                if !sources.contains(&id) {
                    sources.push(id);
                }
            }
            max = max.max(p.amount);
            bars.push(Bar {
                label: p.label.into(),
                value: p.value.into(),
                ratio: p.amount,
            });
        }
        if max == 0.0 || bars.iter().all(|bar| bar.ratio == max) {
            return None;
        }
        for bar in &mut bars {
            bar.ratio /= max;
        }
        let ids = sources
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        // The printed header has a 148 pt source column. Keep the full
        // citation list in the entry text and Word's accessible description.
        let full_source = format!("근거 발언 {ids}");
        let source = if ids.len() <= 20 {
            full_source.clone()
        } else {
            format!("발언 {} 외 {}건", sources[0], sources.len() - 1)
        };
        Some(Self {
            title,
            source,
            full_source,
            height: 34 + bars.len() as u16 * 23,
            stacked: false,
            bars,
            accent,
        })
    }

    pub fn description(&self) -> String {
        let mut fields = vec![self.title.clone()];
        fields.extend(self.bars.iter().map(|b| format!("{} {}", b.label, b.value)));
        fields.push(self.full_source.clone());
        fields.join(", ")
    }
}

// Only adjacent, author-marked observations of the same metric on one scale.
// Different metrics with the same unit (e.g. all alerts and duplicate alerts)
// are not necessarily independent or comparable.
pub(super) fn meeting(entries: &[NoteEntry], accent: &'static str) -> Option<Chart> {
    static STAT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(평균|중앙값|[1-9][0-9]?백분위|[pP][1-9][0-9]?) (.+)$").unwrap()
    });
    let mut series = Vec::new();
    let mut metric = "";
    let mut unit = "";
    for entry in entries {
        let observation = (|| {
            let (name, value) = reading(entry)?;
            let captures = STAT.captures(name)?;
            let label = captures.get(1)?.as_str();
            let key = captures.get(2)?.as_str();
            let point = Point::parse(label, value, entry)?;
            Some((key, point.unit, point))
        })();
        if !matches!(&observation, Some((key,u,_)) if *key==metric && *u==unit) {
            if let Some(chart) = Chart::comparison(format!("{metric} 실측 비교"), &series, accent)
            {
                return Some(chart);
            }
            series.clear();
        }
        if let Some((key, u, point)) = observation {
            metric = key;
            unit = u;
            series.push(point);
        } else if let Some(chart) = example(entry, accent) {
            return Some(chart);
        }
    }
    Chart::comparison(format!("{metric} 실측 비교"), &series, accent)
}

// A complete, affirmative observation must be present in the same saved
// summary. Never combine numbers from different sentences by proximity.
pub(super) fn example(entry: &NoteEntry, accent: &'static str) -> Option<Chart> {
    use crate::{minutes::Kind, transcript_store::NoteSection};
    static UNCERTAIN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)통과|기준|조건|상한|하한|최솟값|최댓값|목표|target|limit|threshold|estimate|forecast|예상(?:[^과]|$)|추정|가정|제안|철회|정정|한도|이상|이하|미만|초과|계획|예측|미확인|최소|최대|범위|가설|근사|미측정|하지 *않|되지 *않|아니|않았다고|거짓|오류였|아님|틀렸|잘못|부정확|오인식|취소|불확실|무효|잠정|가상|모의|근삿값|예정|약 |대략|[?？~≈<>]").unwrap()
    });
    let content = entry.text.trim();
    let content = content
        .strip_prefix("같은 조건에서 ")
        .or_else(|| content.strip_prefix("동일한 조건에서 "))
        .unwrap_or(content);
    if entry.kind != Kind::Summary
        || entry.sequence.is_none()
        || !entry.owner.is_empty()
        || !entry.due.is_empty()
        || entry.text.len() > 2400
        || UNCERTAIN.is_match(content)
    {
        return None;
    }
    // A titled comparison ties short category labels to one metric.
    static COMPARISON: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:(?:수강생들이 |참가자들이 )?(?:동일한|같은) [\p{L} ]{1,18}에서 )?",
            r"(?:실측 )?([\p{L} ]{1,18}?)(?: 비교|[을를] 비교한) 결과는 ",
            r"(.+?)(?:이었다|였다|이다|다)\.$",
        ))
        .unwrap()
    });
    if let Some(parts) = COMPARISON.captures(content) {
        let points = labelled_values(&parts[2], entry)?;
        return Chart::comparison(format!("{} 비교", &parts[1]), &points, accent);
    }
    match entry.section {
        Some(NoteSection::Result) => count_comparison(content, entry, accent),
        Some(NoteSection::Case) => time_breakdown(content, entry, accent),
        _ => None,
    }
}

fn labelled_values<'a>(values: &'a str, entry: &'a NoteEntry) -> Option<Vec<Point<'a>>> {
    static LABEL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:[0-9]{1,3}차(?: [\p{L} ]+)?|[\p{L}][\p{L} ()_./-]{0,17})$").unwrap()
    });
    values
        .split(", ")
        .map(|pair| {
            let (label, value) = pair.rsplit_once(' ')?;
            if !LABEL.is_match(label) {
                return None;
            }
            Point::parse(label, value, entry)
        })
        .collect()
}

fn count_comparison(content: &str, entry: &NoteEntry, accent: &'static str) -> Option<Chart> {
    static COUNTS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^([\p{L}\p{N}]{1,10})[은는] ([\p{L}\p{N} _().*]{1,16}?)(?:으로|로) ([0-9]+건), ([\p{L}\p{N} _().*]{1,15}?)[을를] 세면 ([0-9]+건)(?:이다|다)$"
    ).unwrap()
    });
    let mut pairs = content
        .split(". ")
        .filter_map(|s| COUNTS.captures(s.trim_end_matches('.')));
    let parts = pairs.next()?;
    if pairs.next().is_some() {
        return None;
    }
    Chart::comparison(
        format!("{} 집계 결과 비교", &parts[1]),
        &[
            Point::parse(&parts[2], &parts[3], entry)?,
            Point::parse(&parts[4], &parts[5], entry)?,
        ],
        accent,
    )
}

fn time_breakdown(content: &str, entry: &NoteEntry, accent: &'static str) -> Option<Chart> {
    static TOTAL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:^| )([0-9]{1,8})(시간|분|초)(?:이|가) 걸렸다\.").unwrap());
    static STAGES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(.+?)(?:은|는) (?:서로 )?겹치지 않았다$").unwrap());
    // Reject a partial match on just the last unit of a compound duration.
    static COMPOUND: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[0-9]\s*(?:시간|분|초|일)\s*(?:또는|에서|과|및)?\s*[0-9]").unwrap()
    });
    if COMPOUND.is_match(content) {
        return None;
    }
    let mut totals = TOTAL.captures_iter(content);
    let total = totals.next()?;
    if totals.next().is_some() {
        return None;
    }
    let mut groups = content
        .split(". ")
        .filter_map(|s| STAGES.captures(s.trim_end_matches('.')));
    let stages = groups.next()?;
    if groups.next().is_some() {
        return None;
    }
    let points = labelled_values(&stages[1], entry)?;
    if !(2..=4).contains(&points.len()) {
        return None;
    }
    let elapsed = total[1].parse::<u64>().ok()?;
    if points.iter().any(|point| {
        point.unit != &total[2]
            || point.amount == 0.0
            || point.value.contains('.')
            || point.label.chars().count() > 12
    }) {
        return None;
    }
    let sum: u64 = points.iter().map(|p| p.amount as u64).sum();
    if sum != elapsed {
        return None;
    }
    let title = format!("구간별 소요 시간    총 {}{}", &total[1], &total[2]);
    let mut chart = Chart::comparison(title, &points, accent)?;
    for (bar, point) in chart.bars.iter_mut().zip(points) {
        bar.ratio = point.amount / elapsed as f64;
    }
    chart.stacked = true;
    chart.height = 89;
    Some(chart)
}
