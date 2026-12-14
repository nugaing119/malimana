//! English captions translated into Korean by Apple on device.

use regex::Regex;
use std::sync::LazyLock;

// Only a single, affirmative metric and an explicit comparison. Negations,
// ranges, inclusive limits and sentences with other numbers must pass through.
static LIMIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(?:please )?(?:keep )?(?:the |our )?(?:average )?(?<metric>[a-z ]{1,40}?) ",
        r"(?:(?:is|was|must (?:be|stay)|should (?:be|stay)) )?",
        r"(?<comparison>below|under|less than|above|more than|greater than) ",
        r"(?<value>[0-9]+(?:\.[0-9]+)?) *(?<unit>%|percent|milliseconds?|ms|seconds?|minutes?|",
        r"gigabytes?|megabytes?|(?-i:GB|MB))\.?$",
    ))
    .unwrap()
});

static TRANSLATED_LIMIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:평균 )?(?<metric>[가-힣A-Za-z ]{1,32}?)(?:이|가|을|를|은|는)? *",
        r"(?<value>[0-9]+(?:\.[0-9]+)?) *(?<unit>%|퍼센트|밀리초|ms|초|분|MB|GB|메가바이트|기가바이트) *",
        r"(?<comparison>이하|이상)(?<ending>입니다|이어야 합니다|여야 합니다|으로|로)",
        r"(?: (?:유지|설정)(?:하십시오|하세요|합니다|되어야 합니다|해야 합니다|됩니다|해 주세요))?\.?$",
    ))
    .unwrap()
});

static TIMEOUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(?:please )?(?:keep|set) the time[ -]?out (?:at|to) ",
        r"(?<value>[0-9]+(?:\.[0-9]+)?) *(?<unit>milliseconds?|ms|seconds?|minutes?)\.?$",
    ))
    .unwrap()
});
static LOST_TIMEOUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^시간을 (?<value>[0-9]+(?:\.[0-9]+)?) *(?<unit>밀리초|ms|초|분)(?:으)?로 ",
        r"(?:설정|유지)(?:하십시오|하세요|합니다|해 주세요)\.?$",
    ))
    .unwrap()
});

fn same_metric(source: &str, target: &str) -> bool {
    let target = target.replace(' ', "");
    match source.to_ascii_lowercase().as_str() {
        "error rate" => matches!(target.as_str(), "오류율" | "에러율"),
        "failure rate" => target == "실패율",
        "success rate" => target == "성공률",
        "cache hit rate" => matches!(target.as_str(), "캐시적중률" | "캐시히트율"),
        "packet loss rate" => target == "패킷손실률",
        "latency" => matches!(target.as_str(), "지연시간" | "레이턴시"),
        "response time" => target == "응답시간",
        metric => {
            let Some((device, "usage" | "utilization")) = metric.split_once(' ') else {
                return false;
            };
            let prefix = match device {
                "cpu" => "CPU",
                "memory" => "메모리",
                "disk" => "디스크",
                _ => return false,
            };
            matches!(
                target.strip_prefix(prefix),
                Some("사용량" | "사용률" | "이용률")
            )
        }
    }
}

fn same_quantity(en: &regex::Captures<'_>, ko: &regex::Captures<'_>) -> bool {
    en["value"] == ko["value"] && same_unit(&en["unit"], &ko["unit"])
}

fn same_unit(source: &str, target: &str) -> bool {
    match source.to_ascii_lowercase().as_str() {
        "%" | "percent" => matches!(target, "%" | "퍼센트"),
        "millisecond" | "milliseconds" | "ms" => matches!(target, "밀리초" | "ms"),
        "second" | "seconds" => target == "초",
        "minute" | "minutes" => target == "분",
        "gb" | "gigabyte" | "gigabytes" => matches!(target, "GB" | "기가바이트"),
        "mb" | "megabyte" | "megabytes" => matches!(target, "MB" | "메가바이트"),
        _ => false,
    }
}

pub(super) fn refine(source: &str, mut translation: String) -> String {
    if let (Some(en), Some(ko)) = (
        LIMIT.captures(source),
        TRANSLATED_LIMIT.captures(&translation),
    ) {
        if !same_metric(&en["metric"], &ko["metric"]) || !same_quantity(&en, &ko) {
            return translation;
        }
        let strict = match (
            en["comparison"].to_ascii_lowercase().as_str(),
            &ko["comparison"],
            &ko["ending"],
        ) {
            ("below" | "under" | "less than", "이하", "입니다") => "미만입니다",
            ("below" | "under" | "less than", "이하", "로") => "미만으로",
            ("above" | "more than" | "greater than", "이상", "입니다") => "초과입니다",
            ("above" | "more than" | "greater than", "이상", "으로") => "초과로",
            ("below" | "under" | "less than", "이하", "여야 합니다") => "미만이어야 합니다",
            ("above" | "more than" | "greater than", "이상", "이어야 합니다") => {
                "초과여야 합니다"
            }
            _ => return translation,
        };
        translation.replace_range(
            ko.name("comparison").unwrap().start()..ko.name("ending").unwrap().end(),
            strict,
        );
    } else if let (Some(en), Some(ko)) = (
        TIMEOUT.captures(source),
        LOST_TIMEOUT.captures(&translation),
    ) {
        if same_quantity(&en, &ko) {
            translation.replace_range(.."시간을".len(), "타임아웃을");
        }
    }
    translation
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn en_ko_preserves_strict_thresholds_and_korean_particles() {
        for (source, translation, expected) in [
            (
                "The error rate is below 0.5%.",
                "오류율이 0.5% 이하입니다.",
                "오류율이 0.5% 미만입니다.",
            ),
            (
                "Keep CPU usage under 80%.",
                "CPU 사용량을 80% 이하로 유지하십시오.",
                "CPU 사용량을 80% 미만으로 유지하십시오.",
            ),
            (
                "The cache hit rate is above 95%.",
                "캐시 적중률은 95% 이상입니다.",
                "캐시 적중률은 95% 초과입니다.",
            ),
            (
                "The latency is below 150 milliseconds.",
                "지연 시간은 150밀리초 이하입니다.",
                "지연 시간은 150밀리초 미만입니다.",
            ),
            (
                "Memory usage must stay below 8 GB.",
                "메모리 사용량은 8GB 이하로 유지되어야 합니다.",
                "메모리 사용량은 8GB 미만으로 유지되어야 합니다.",
            ),
        ] {
            assert_eq!(refine(source, translation.into()), expected, "{source}");
        }
    }

    #[test]
    fn en_ko_requires_the_same_metric_and_preserves_mandatory_limits() {
        for (source, target, expected) in [
            (
                "CPU usage must be above 85%.",
                "CPU 사용률은 85% 이상이어야 합니다.",
                "CPU 사용률은 85% 초과여야 합니다.",
            ),
            (
                "Memory usage must be below 8 GB.",
                "메모리 사용량은 8GB 이하여야 합니다.",
                "메모리 사용량은 8GB 미만이어야 합니다.",
            ),
            (
                "The error rate is below 2%.",
                "성공률은 2% 이하입니다.",
                "성공률은 2% 이하입니다.",
            ),
            (
                "CPU usage is above 85%.",
                "디스크 사용률은 85% 이상입니다.",
                "디스크 사용률은 85% 이상입니다.",
            ),
            (
                "The latency is below 20 ms.",
                "응답 시간은 20밀리초 이하입니다.",
                "응답 시간은 20밀리초 이하입니다.",
            ),
        ] {
            assert_eq!(refine(source, target.into()), expected);
        }
    }

    #[test]
    fn en_ko_respects_inclusive_negated_and_uncertain_comparisons() {
        for (source, translation) in [
            (
                "The error rate is at most 0.5%.",
                "오류율은 0.5% 이하입니다.",
            ),
            (
                "The success rate is at least 99%.",
                "성공률은 99% 이상입니다.",
            ),
            (
                "The traffic is not below 70%.",
                "트래픽이 70% 이하가 아닙니다.",
            ),
            ("The rate is no more than 3%.", "요금이 3% 이하입니다."),
            (
                "Latency is below 150 ms.",
                "지연 시간은 15밀리초 이하입니다.",
            ),
            ("Latency is below 150 ms.", "지연 시간은 150초 이하입니다."),
            (
                "The rate is below 2% or above 5%.",
                "비율이 2% 이하이거나 5% 이상입니다.",
            ),
            ("The rate is below 2%.", "비율이 2% 이상입니다."),
            ("Use the ports below 80.", "아래 80개 포트를 사용하세요."),
            ("The error rate is below 2%.", "오류율은 -2% 이하입니다."),
            (
                "The error rate is below 2%.",
                "오류율은 2% 이하로 유지하지 않습니다.",
            ),
            (
                "Keep CPU usage below 5%.",
                "CPU 사용량을 5% 이하로 유지하지 마세요.",
            ),
            (
                "Memory usage is below 8 Gb.",
                "메모리 사용량이 8GB 이하입니다.",
            ),
            ("The price is below 5%.", "가격이 5% 이하입니다."),
            ("The error rate is below 2%.", "오류율은 2% 미만입니다."),
        ] {
            assert_eq!(refine(source, translation.into()), translation, "{source}");
        }
    }

    #[test]
    fn en_ko_restores_timeout_only_for_an_explicit_duration_setting() {
        for sentence in [
            "Keep the time out at 30 seconds.",
            "Set the timeout to 30 seconds.",
        ] {
            assert_eq!(
                refine(sentence, "시간을 30초로 설정하십시오.".into()),
                "타임아웃을 30초로 설정하십시오."
            );
        }
        let negative = "시간을 30초로 설정하지 마십시오.";
        assert_eq!(
            refine("Set the timeout to 30 seconds.", negative.into()),
            negative
        );
        for source in [
            "Take some time out for 30 seconds.",
            "Keep the time out at 30 minutes.",
            "Set the timeout to 3 seconds.",
        ] {
            let target = "시간을 30초로 설정하십시오.";
            assert_eq!(refine(source, target.into()), target);
        }
    }
}
