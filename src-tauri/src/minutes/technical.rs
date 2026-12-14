//! Labels for technical discussion use the speaker's own words. An
//! observed symptom alone cannot establish its cause or a deployment plan.
use regex::Regex;
use std::sync::LazyLock;

static UNKNOWN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"원인[^!?。]{0,100}(?:미확인|미상|불명|(?:확인|파악|분석|조사|검토|규명|추적)\s*중|(?:파악|규명|확인)(?:되|하)지\s*(?:않았|못했|못하였)|모르겠|알\s*수\s*없)(?:입니다|습니다|이에요|어요|다)?[.!。！]?\s*$"
).unwrap()
});
static DIAGNOSIS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:원인(?:은|이|으로|도|입니다|이었다|이었)|때문(?:입니다|이었)|에\s*의한\s*장애)")
        .unwrap()
});
static INCIDENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(?:장애|오류|에러|실패|타임아웃|시간\s*초과|메모리\s*누수|중단|지연|병목|접속\s*불가|오작동|timeout|5\d\d\s*응답)(?:이|가|을|를|은|는)?\s*(?:발생|확인|반복|재현|계속|지속|늘었|생겼|됐|되고|입니다|이었)|(?:문제점|문제|병목)(?:는|은|가\s*지금)"
).unwrap()
});
static REMEDY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"해결\s*(?:방안|방법|책)|완화\s*(?:방안|책)|개선\s*방안|대안(?:은|으로)|우회\s*(?:방법|방안)|복구\s*방안|방안을\s*제안|(?:자고|을|를|도록|로)\s*제안(?:합니다|드립니다|했습니다|해요)"
).unwrap()
});
pub(crate) fn unknown_cause(s: &str) -> bool {
    UNKNOWN.is_match(s)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Topic {
    Problem,
    Cause,
    Hypothesis,
    Remedy,
}
pub(crate) fn topic(s: &str) -> Option<Topic> {
    if s.contains(['?', '？'])
        || unknown_cause(s)
        || [
            "발생하지 않",
            "없습니다",
            "아닙니다",
            "아니었",
            "만약",
            "예를 들어",
        ]
        .iter()
        .any(|t| s.contains(t))
    {
        return None;
    }
    if REMEDY.is_match(s) {
        return Some(Topic::Remedy);
    }
    if DIAGNOSIS.is_match(s) {
        // A rejected earlier hypothesis can precede a separate, confirmed diagnosis.
        // Keep all other qualifiers, including a second, still open hypothesis.
        static REJECTED: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?:가설|가능성)(?:은|이|을)\s*배제(?:(?:되었|됐|했)(?:으며|고|다|습니다)|하고)",
            )
            .unwrap()
        });
        let assessment = REJECTED.replace_all(s, "");
        if [
            "추정",
            "가능성",
            "같",
            "의심",
            "수도",
            "보입니다",
            "예상",
            "유력",
            "후보",
            "가설",
        ]
        .iter()
        .any(|v| assessment.contains(v))
        {
            return Some(Topic::Hypothesis);
        }
        let ending = s.trim_end_matches(['.', '。', '!', '！', ' ']);
        if ending.ends_with("원인으로 확인했다") || ending.ends_with("원인으로 확인했습니다")
        {
            return Some(Topic::Cause);
        }
        if [
            "확인됐",
            "확인되었",
            "밝혀졌",
            "때문입니다",
            "원인입니다",
            "파악됐",
            "원인이었",
        ]
        .iter()
        .any(|v| s.contains(v))
        {
            return Some(Topic::Cause);
        }
    }
    if INCIDENT.is_match(s) && !s.contains("발생하면") && !s.contains("경우") {
        return Some(Topic::Problem);
    }
    None
}

pub(crate) fn is_reading(text: &str) -> bool {
    super::rules::observed_metric(text)
}

pub(crate) fn duration_estimate(text: &str) -> bool {
    static ESTIMATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?:소요|시간|지연|레이턴시|처리|프리필|빌드|컴파일|배포).{0,100}\d+(?:\.\d+)?\s*(?:초|분|시간|밀리초|ms).{0,40}(?:걸릴|예상|추정|것\s*같)"
    ).unwrap()
    });
    ESTIMATE.is_match(text) && !text.contains(['?', '？'])
}
pub(crate) fn fragment(text: &str) -> bool {
    if !super::rules::contains_korean(text) || text.ends_with(['.', '!', '?', '。', '！', '？'])
    {
        return false;
    }
    if text.chars().last().is_some_and(|ch| ch.is_ascii_digit()) {
        return true;
    }
    [
        "는데",
        "이지",
        "은",
        "는",
        "을",
        "를",
        "에서",
        "하기로",
        "모델로",
        "일 때",
        "하고",
        "기도",
        "다는",
        "라서",
        "하는",
        "적인",
        "했던",
        "이런",
        "그런",
        "아서",
        "어서",
        "하지만",
        "으며",
        "이며",
        "려고",
        "거나",
        "면서",
        "으로",
        "까지",
        "그리고",
        "처럼",
        "때문에",
        " 및",
        " 또는",
        " 제가",
        ",",
    ]
    .iter()
    .any(|end| text.ends_with(end))
}

#[cfg(test)]
mod tests {
    use super::{topic, Topic};
    #[test]
    fn a_ruled_out_hypothesis_is_not_the_confirmed_cause() {
        assert_ne!(
            topic("Redis를 원인으로 확인했다는 보고는 잘못됐다."),
            Some(Topic::Cause)
        );
        assert_ne!(
            topic("Redis를 원인으로 확인했다. 이후 이 보고는 철회됐다."),
            Some(Topic::Cause)
        );
        assert_eq!(topic("로그를 대조한 결과 읽기 지연 가능성을 배제하고 Redis 연결 풀 고갈을 원인으로 확인했다."),Some(Topic::Cause));
        assert_eq!(
            topic(
                "로그를 대조해 읽기 지연 가능성을 배제하고 다른 원인으로 서버 과부하를 추정했다."
            ),
            Some(Topic::Hypothesis)
        );
        assert_ne!(
            topic("지연 가능성을 배제하지 못했고 원인으로 확인하지 않았다."),
            Some(Topic::Cause)
        );
        assert_eq!(
            topic("데이터베이스 읽기 지연 가설은 배제됐으며, 오류 원인은 Redis 연결 풀 고갈로 확인됐다."),
            Some(Topic::Cause)
        );
        assert_eq!(
            topic("원인은 네트워크 지연이라는 가설이 있습니다."),
            Some(Topic::Hypothesis)
        );
        assert_eq!(
            topic("첫 가설은 배제됐고, 원인은 메모리 부족으로 추정된다."),
            Some(Topic::Hypothesis)
        );
        assert_ne!(
            topic("지연 가설은 배제됐으나 원인은 미확인입니다."),
            Some(Topic::Cause)
        );
    }
}
