//! Compare explicit meeting facts. Never synthesize a missing number or fix a name by guessing.
use regex::Regex;
use std::sync::LazyLock;

fn pattern(s: &str) -> Regex {
    Regex::new(&format!("(?i){s}")).unwrap()
}

static PLACES: LazyLock<Vec<(Regex, Regex)>> = LazyLock::new(|| {
    let names = [
        (r"전라남도|전남", r"jeonnam|jeollanam|south[ -]jeolla"),
        (
            r"전북특별자치도|전라북도|전북",
            r"jeonbuk|jeollabuk|north[ -]jeolla",
        ),
        (
            r"경상남도|경남",
            r"gyeongnam|gyeongsangnam|south[ -]gyeongsang",
        ),
        (
            r"경상북도|경북",
            r"gyeongbuk|gyeongsangbuk|north[ -]gyeongsang",
        ),
        (
            r"충청남도|충남",
            r"chungnam|chungcheongnam|south[ -]chungcheong",
        ),
        (
            r"충청북도|충북",
            r"chungbuk|chungcheongbuk|north[ -]chungcheong",
        ),
        (r"경기도", r"gyeonggi"),
        (r"강원도|강원특별자치도", r"gangwon"),
        (r"제주도|제주특별자치도", r"jeju"),
        (r"서울시|서울특별시|서울", r"seoul"),
        (r"부산시|부산광역시|부산", r"busan"),
        (r"대전시|대전광역시|대전", r"daejeon"),
        (r"인천시|인천광역시|인천", r"incheon"),
        (r"광주시|광주광역시|광주", r"gwangju"),
        (r"대구시|대구광역시|대구", r"daegu"),
        (r"울산시|울산광역시|울산", r"ulsan"),
        (r"세종시|세종특별자치시|세종", r"sejong"),
    ];
    names.into_iter().map(|(ko,en)| {
    let korean=pattern(&format!(r"(?:^|[^가-힣])(?:{ko})(?:$|[^가-힣]|도청|의회|교육|청|에서|에|의|와|과|이|가|은|는|을|를|로|도|도지사|지사|시청|시장)"));
    let english=pattern(&format!(r"\b(?:{en})(?:[ -]?do)?\b"));
    (korean,english)
 }).collect()
});

pub(crate) fn has_place(text: &str, language: &str) -> bool {
    PLACES.iter().any(|(ko, en)| {
        if language == "ko" {
            ko.is_match(text)
        } else {
            en.is_match(text)
        }
    })
}

// Use typed labels rather than comparing a bag of numbers: 38 for and 1 against
// is not interchangeable with 1 for and 38 against.
static VOTES: LazyLock<[(Regex, Regex); 3]> = LazyLock::new(|| {
    [
        (
            pattern(r"찬성(?:은|이|자|표)?\s*([0-9][0-9,]*)\s*[명표]"),
            pattern(
                r"\b([0-9][0-9,]*)\s+(?:(?:members?|votes?|people)\s+)?(?:in\s+favou?r|ayes?|yeas?|yes\s+votes?)\b",
            ),
        ),
        (
            pattern(r"반대(?:는|가|자|표)?\s*([0-9][0-9,]*)\s*[명표]"),
            pattern(
                r"\b([0-9][0-9,]*)\s+(?:(?:members?|votes?|people)\s+)?(?:against|opposed|nays?|no\s+votes?)\b",
            ),
        ),
        (
            pattern(r"기권(?:은|이|자|표)?\s*([0-9][0-9,]*)\s*[명표]"),
            pattern(
                r"\b([0-9][0-9,]*)\s+(?:(?:members?|votes?|people)\s+)?(?:abstentions?|abstained|abstaining)\b",
            ),
        ),
    ]
});
pub(crate) static AGENDA: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?:의사\s*일정\s*)?제\s*(\d+)\s*(?:항|호\s*안건)|\bagenda\s+item\s*(?:no\.?\s*)?(\d+)\b|\bitem\s+(\d+)\s+of\s+the\s+agenda\b",
    )
});
static AGENDA_ITEM_EN: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\bitems?\s+(?:no\.?\s*)?(\d+)\b"));
static AGENDA_RANGE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"제\s*(\d+)\s*항부터\s*제?\s*(\d+)\s*항"));
static ATTENDING_KO: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"재석\s*(?:의원|은|자)?\s*(\d[\d,]*)\s*명"));
static ATTENDING_EN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"(?:\bout of\s+(\d[\d,]*)|\b(\d[\d,]*)\s+(?:members?\s+)?present\b)")
});
fn agenda_mismatch(ko: &str, en: &str) -> bool {
    if !ko.contains("의사일정") {
        return false;
    }
    if !en.to_ascii_lowercase().contains("agenda") {
        return true;
    }
    let mut items = AGENDA_ITEM_EN.captures_iter(en);
    if let Some(range) = AGENDA_RANGE.captures(ko) {
        return items.next().is_none_or(|m| m[1] != range[1])
            || items.next().is_none_or(|m| m[1] != range[2]);
    }
    agenda(ko).is_some_and(|id| items.next().is_none_or(|m| &m[1] != id))
}
static CHAIR_ERROR: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?:제석원|재석원|제석은)\s*\d+\s*명"));
static PASSED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\b(?:passed|approved|adopted|carried)\b"));
static REJECTED: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"\b(?:failed|defeated|rejected|not\s+(?:passed|adopted|approved))\b")
});
static PROSPECT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\b(?:look(?:s|ing)? forward to|expected to|will be|hope(?:s)? (?:to|that)|would be|might be|could be)\b",
    )
});
static KO_PASSED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"가결|(?:안건|의안|법안|동의안|조례안).{0,24}통과"));
static KO_NEGATIVE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?:가결|부결|통과).{0,8}(?:않|못|아니)|(?:미|불)가결"));
static EN_NEGATIVE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\b(?:wasn't|isn't|hasn't been|not|never|didn't)\s+(?:been\s+)?(?:pass(?:ed)?|approved|adopted|rejected|defeated)\b",
    )
});
static APOLOGY: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(?:sorry|apologize|apologise)\b"));
static KO_APOLOGY: LazyLock<Regex> = LazyLock::new(|| pattern("죄송|미안|사과|유감"));

fn values(re: &Regex, text: &str) -> Vec<String> {
    let mut found: Vec<_> = re
        .captures_iter(text)
        .map(|c| c[1].replace(',', ""))
        .collect();
    found.sort();
    found
}
pub(crate) fn agenda(text: &str) -> Option<&str> {
    let caps = AGENDA.captures(text)?;
    (1..=3).find_map(|i| caps.get(i).map(|v| v.as_str()))
}

pub(crate) fn refinement_warning(source: &str, output: &str, from: &str) -> Option<&'static str> {
    let (ko, en) = if from == "ko" {
        (source, output)
    } else {
        (output, source)
    };
    if PLACES.iter().any(|(k, e)| {
        (k.is_match(ko) && !e.is_match(en)) || (from == "en" && e.is_match(en) && !k.is_match(ko))
    }) {
        return Some("지명 확인");
    }
    if CHAIR_ERROR.is_match(ko) {
        return Some("재석 인원 원문 확인");
    }
    if VOTES.iter().any(|(k, e)| values(k, ko) != values(e, en)) {
        return Some("찬성·반대·기권 수 확인");
    }
    let positive = KO_PASSED.is_match(ko);
    let negative = ko.contains("부결");
    if (positive || negative)
        && (PROSPECT.is_match(en)
            || KO_NEGATIVE.is_match(ko) != EN_NEGATIVE.is_match(en)
            || positive && (!PASSED.is_match(en) || REJECTED.is_match(en))
            || negative && (!REJECTED.is_match(en) || PASSED.is_match(en)))
    {
        return Some("표결 결과 확인");
    }
    if let Some(count) = ATTENDING_KO.captures(ko) {
        let total = count[1].replace(',', "");
        if !ATTENDING_EN.captures_iter(en).any(|m| {
            m.get(1)
                .or_else(|| m.get(2))
                .is_some_and(|v| v.as_str().replace(',', "") == total)
        }) {
            return Some("재석 인원 확인");
        }
    }
    if agenda_mismatch(ko, en) {
        return Some("의사일정·안건 번호 확인");
    }
    if from == "ko" && APOLOGY.is_match(en) && !KO_APOLOGY.is_match(ko) {
        return Some("원문에 없는 사과 표현 확인");
    }
    None
}

// A partial breakdown is common. Only flag contradictions, never fill a blank
// with an inferred zero or assign a stray number to attendance.
static PRESENT: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?:재석\s*(?:의원|은|자)?\s*(\d[\d,]*)\s*명|(\d[\d,]*)\s*명\s*중)"));
pub(crate) fn inconsistent_tally(text: &str) -> bool {
    let korean = PRESENT.captures(text);
    let is_korean = korean.is_some();
    let Some(present) = korean.or_else(|| ATTENDING_EN.captures(text)) else {
        return false;
    };
    let Some(total) = present
        .get(1)
        .or_else(|| present.get(2))
        .and_then(|m| m.as_str().replace(',', "").parse::<u64>().ok())
    else {
        return true;
    };
    let mut reported = 0;
    let mut sum = 0u64;
    for (ko, en) in VOTES.iter() {
        let counts = values(if is_korean { ko } else { en }, text);
        if counts.len() > 1 {
            return true;
        }
        if let Some(value) = counts.first() {
            let Some(next) = value.parse::<u64>().ok().and_then(|n| sum.checked_add(n)) else {
                return true;
            };
            sum = next;
            reported += 1;
        }
    }
    sum > total || (reported == 3 && sum != total)
}
