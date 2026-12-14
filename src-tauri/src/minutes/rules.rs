//! Classify measurements and fragments for the outline of stored notes.
//! Preserve the distinctions between expected work, estimates and observations.
use regex::Regex;
use std::sync::LazyLock;

const WORK_VERBS: &str = "work|do|prepare|send|check|verify|review|deliver|design|test|provide|own|handle|implement|document|write|update|schedule|audit|draft|submit|contact|share|finish|build|coordinate|collect|complete|lead|publish|sign|organize|organise|reconcile";
static EN_ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"(?ix)^\s*(?:(?:and|then|also|so|okay|uh|um|the)\s+)*(?P<actor>[\p{{Latin}}][\p{{Latin}}'’-]*(?:\s+[\p{{Latin}}][\p{{Latin}}'’-]*){{0,4}}?)\s+(?:(?:will|shall|must|agreed\s+to|is\s+going\s+to|is\s+to)\s+(?:{WORK_VERBS})\b|is\s+(?:responsible\s+for|doing|coming\s+up\s+with|preparing|handling|leading)\b)")).unwrap()
});
static ROLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:engineer|lead|designer|manager|coordinator|director|specialist|expert|analyst|team|officer|editor|reviewer|owner|producer|developer|supervisor|technician|department|operator|architect|administrator|treasurer|chair|secretary|counsel|accountant)s?$").unwrap()
});
const KO_TITLES: &str =
    "매니저|팀장|실장|부장|차장|과장|대리|주임|이사|담당자|책임자|위원|연구원|엔지니어|디자이너|선생님|님|씨";
static KO_ACTOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"^\s*(?:(?:그리고|다음으로|그러면|그럼|이번에는)\s+)?(?P<actor>[가-힣A-Za-z·]{{2,16}}(?:\s+(?:{KO_TITLES}|팀|파트))?)(?:께서|이|가)\s+")).unwrap()
});
static KO_TITLED_SUBJECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?:^|\s)(?P<name>[가-힣]{{2,5}}?)\s*(?:{KO_TITLES})(?:님)?(?:께서|이|가)\s*"
    ))
    .unwrap()
});
static KO_WORK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:검토|점검|검수|작성|발송|제출|전송|공유|준비|설계|구현|제작|배포|조사|확인|정리|예약|검증|테스트|수정|관리|제공|납품|담당|취합|수집)(?:합니다|하겠습니다|할\s*(?:예정|계획|겁니다|것입니다)|하기로\s*(?:했|하였)|을?\s*맡(?:습니다|겠습니다))|(?:보내|맡)(?:겠습니다|기로\s*했)|보냅니다|맡습니다").unwrap()
});
static NON_AGENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:document|report|proposal|checklist|draft|deadline|budget|system|product|price|file|project|meeting|release|software|plan|schedule|task|review|we|you|they|it|he|she|i|who|that|this|there|someone|nobody|our|my)\b|\b(?:monday|tuesday|wednesday|thursday|friday|saturday|sunday|today|tomorrow|yesterday|also|then|however|again|okay|ok|everyone|everybody|anyone|finally|thanks|sorry|guys|folks|all|me|us|them|her|him|tbd|unassigned|unknown)\b|^(?:저|제|나|내|그|그분|누군가|미정|사장|차장|부장|팀장|실장|대리|담당자|고객|손님|친구|자료|안건|회의|오늘|어제|사람|분|제품|견적서)$|보고서|검토서|점검표|체크리스트|제안서|요청서|기한|마감|문서|시스템|프로젝트|일정|우리|내일|이번|최종|그것|누구|가격|예산").unwrap()
});
static UNCERTAIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\?|\b(?:maybe|might|perhaps|tentative|hopefully|if|would|could|should\s+we|not|never|no\s+(?:need|longer)|rather\s+than|instead\s+of|cancel\w*|withdraw\w*)\b|n['’]t\b|아니|아닌|아닙|아닐|말고|않|못하|취소|철회|어떨|할까요|검토\s*중|가정|대신|보류|마세요|면\s*좋겠|필요(?:가|는)?\s*없|(?:^|\s)안\s*(?:해도|하기|하기로|할|합니다|된다)").unwrap()
});
static REQUESTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)달라고\s*(?:하|했)|말씀하셨|요청(?:했|하셨|합니|하였|한|하신)|부탁(?:했|하셨|드렸|한|하신)|지시(?:했|하셨|한|하신)|제안(?:했|하셨)|\b(?:asked|requested|suggested|told)\b").unwrap()
});
static DEADLINE: LazyLock<Regex> = LazyLock::new(|| {
    let day_ko = r"(?:(?:(?:이번|다음|금)\s*주\s*)?[월화수목금토일]요일|오늘|내일|모레|월말|분기말|(?:(?:이달|이\s*달|이번\s*달|다음\s*달|\d{1,2}월)\s*)?\d{1,2}일)";
    let time_ko = r"(?:(?:오전|오후|저녁|새벽)(?:\s*(?:\d{1,2}|한|두|세|네|다섯|여섯|일곱|여덟|아홉|열(?:한|두)?)\s*시)?|정오|자정|\d{1,2}\s*시)(?:\s*(?:반|\d{1,2}분))?";
    let weekday_en =
        r"(?:(?:next|this)\s+)?(?:Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Sunday)";
    let dated_weekday_en = format!(r"{weekday_en}\s+(?:the\s+)?\d{{1,2}}(?:st|nd|rd|th)");
    let day_en = format!(
        r"(?:{weekday_en}|today|tonight|tomorrow|(?:the\s+)?\d{{1,2}}(?:st|nd|rd|th)|(?:January|February|March|April|May|June|July|August|September|October|November|December)\s+\d{{1,2}}(?:st|nd|rd|th)?|\d{{4}}-\d{{2}}-\d{{2}})"
    );
    let time_en = r"(?:noon|midnight|morning|afternoon|evening|close\s+of\s+business|end\s+of\s+day|\d{1,2}(?::\d{2}(?:\s*[ap]\.?m\.?)?|\s*[ap]\.?m\.?))(?:\s*(?:UTC|GMT))?";
    Regex::new(&format!(r"(?ix)(?:{day_ko}(?:\s*{time_ko})?|{time_ko})\s*(?:중으로|까지)|(?:{day_ko}\s*)?{time_ko}\s*전\s*까지|\b(?:by|before|no\s+later\s+than)\s+(?:{dated_weekday_en}\s+(?:at\s+)?{time_en}|{day_en}(?:\s+(?:at\s+)?{time_en})?|{time_en}(?:\s+(?:on\s+)?(?:{dated_weekday_en}|{day_en}))?|(?:the\s+)?end\s+of\s+(?:the\s+)?(?:day|week)|the\s+next\s+meeting)\b|\bwhen\s+we\s+(?:return|reconvene|come\s+back)\b")).unwrap()
});
fn tentative(s: &str) -> bool {
    UNCERTAIN.is_match(s)
}
static METRIC_CONTEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)부하\s*(?:시험|테스트)|동시\s*(?:접속|사용)|응답\s*(?:시간|속도)|지연\s*시간|레이턴시|처리량|오류율|에러율|실패율|성공률|메모리|CPU|GPU|P(?:50|90|95|99)\b|백분위").unwrap()
});
static METRIC_READING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?ix)\d[\d,]*(?:\.\d+)?\s*",
        r"(?:ms|[µμu]s|밀리초|초|[kmgt]i?b(?:/s)?|%|퍼센트|명|건|[rtq]ps)",
        r"\s*(?:입니다|이다|(?:이었|였|나왔|[을를]?\s*기록했|(?:으?로|가|이)?\s*(?:측정|관측|확인)(?:되었|됐|했|하였))(?:습니다|어요|다|음))",
        r"\s*[.!。！]?\s*$",
    )).unwrap()
});
pub(super) fn observed_metric(s: &str) -> bool {
    METRIC_CONTEXT.is_match(s)
        && METRIC_READING.is_match(s)
        && !tentative(s)
        && !s.contains(['?', '？'])
        && ![
            "예상", "예측", "목표", "추정", "것 같", "만약", "가정", "계획",
        ]
        .iter()
        .any(|w| s.contains(w))
        && !has_work_evidence(s)
        && !request(s)
}
pub(super) fn contains_korean(s: &str) -> bool {
    s.chars().any(|c| matches!(c, '가'..='힣'))
}
fn has_work_evidence(s: &str) -> bool {
    actor(s).is_some() || expected_work(s) || obligation(s)
}
fn plausible_actor(actor: &str) -> bool {
    !NON_AGENT.is_match(actor)
        && (ROLE.is_match(actor)
            || actor
                .split_whitespace()
                .all(|w| w == "and" || w.starts_with(char::is_uppercase)))
}
static RELATIVE_WORK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:[가-힣]+(?:했던|하신|한)|보낸|주신|준|만든|쓴|올린|보내신)\s+(?:[^,.?!;]{0,45}(?:을|를|은|는)\s)|(?:수\s*있(?:게|도록)|셨고|했고|하셨는데)",
    )
    .unwrap()
});
fn conflicting_subject(s: &str) -> bool {
    REQUESTER.is_match(s)
        || KO_ACTOR.is_match(s)
        || KO_TITLED_SUBJECT.is_match(s)
        || RELATIVE_WORK.is_match(s)
}
fn actor(s: &str) -> Option<&str> {
    if tentative(s) || REQUESTER.is_match(s) {
        return None;
    }
    if let Some(c) = EN_ASSIGN.captures(s) {
        let a = c.name("actor")?.as_str();
        return plausible_actor(a).then_some(a);
    }
    // A topic or date can precede the grammatical subject. Only consider a
    // nominative subject whose remaining clause contains a committed work verb.
    let (_, source) = s
        .split_once(char::is_whitespace)
        .filter(|(topic, _)| topic.ends_with(['은', '는']))
        .unwrap_or(("", s));
    let c = KO_ACTOR.captures(source)?;
    let a = c.name("actor")?.as_str();
    let rest = &source[c.get(0)?.end()..];
    (KO_WORK.is_match(rest)
        && !conflicting_subject(rest)
        && !NON_AGENT.is_match(a)
        && !rest.contains("주세요")
        && !rest.contains("부탁"))
    .then_some(a)
}
static EVENT_SUBJECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:the\s+)?(?:next\s+)?(?:meeting|visit|check-in|appointment)\s+(?:is|starts?|ends?|will)\b|(?:회의|방문|미팅|약속|워크숍|출장|휴가)(?:은|는|이|가)\s").unwrap()
});
static CLAUSE_BREAK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[,;]|\s(?:and|but|because|while|whereas|그리고|그런데|하지만)\s|(?:으니|는데|했고|했고요)\s+").unwrap()
});
static OTHER_EVENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:출장|휴가|워크숍|연수|방문|회의|예정인\s*회의)(?:이|인|라|예|입|였|$)")
        .unwrap()
});
fn deadline_in_task(text: &str, start: usize, end: usize) -> bool {
    let before = CLAUSE_BREAK.split(&text[..start]).last().unwrap_or("");
    !EVENT_SUBJECT.is_match(before)
        && !OTHER_EVENT.is_match(&text[end..])
        && !before
            .split_once("주세요")
            .is_some_and(|(_, rest)| !rest.trim().is_empty())
}
fn deadline_span(s: &str) -> Option<regex::Match<'_>> {
    if tentative(s) {
        return None;
    }
    let mut dates = DEADLINE.find_iter(s);
    let date = dates.next()?;
    (dates.next().is_none() && deadline_in_task(s, date.start(), date.end())).then_some(date)
}
fn due(s: &str) -> Option<&str> {
    let task = s
        .trim()
        .trim_start_matches("Okay, ")
        .trim_start_matches("So, ")
        .trim_start_matches("so, ");
    // Vocatives can introduce the task after a comma.
    let task = task.rsplit_once(", please ").map_or(task, |(_, task)| task);
    if task.contains([',', ';']) || tentative(s) {
        return None;
    }
    deadline_span(task).map(|m| m.as_str())
}
static OBLIGATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:작성|제출|준비|공유|정리|납품|검토|배포|확인|완료)해야\s*(?:합니다|해요|한다|됩니다)",
    )
    .unwrap()
});
fn obligation(s: &str) -> bool {
    !tentative(s) && OBLIGATION.is_match(s)
}
fn expected_work(s: &str) -> bool {
    let lower = s.to_lowercase();
    !tentative(s)
        && !denies_work(s)
        && !REQUESTER.is_match(s)
        && due(s).is_some()
        && [
            "looking for ",
            "expect ",
            "need ",
            "주세요",
            "해줘",
            "부탁해",
        ]
        .iter()
        .any(|p| lower.contains(p))
}
fn request(s: &str) -> bool {
    s.contains("주세요")
        || s.contains("해줘")
        || s.contains("해 줘")
        || s.contains("부탁해")
        || s.to_lowercase().starts_with("please ")
}
static NO_TASK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:할|갈|보낼)\s*필요(?:가|는)?\s*없|하지\s*마세|지\s*마세요|하면\s*좋겠|이미\s*완료|완료했").unwrap()
});
fn denies_work(s: &str) -> bool {
    let lower = s.to_lowercase();
    if NO_TASK.is_match(s) {
        return true;
    }
    [
        "필요 없어",
        "필요가 없어",
        "필요 없습니다",
        "필요가 없습니다",
        "안 해도",
        "no need to",
        "do not need to",
        "no longer need to",
        "does not need to",
        "need not",
    ]
    .iter()
    .any(|p| lower.contains(p))
}
