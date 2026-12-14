//! Rare, explicit contradictions in meeting statements. Do not infer intent
//! from a lone negator, a question, a condition, or a pair of mixed clauses.
use regex::Regex;
use std::sync::LazyLock;

struct Predicates {
    yes: Regex,
    no: Regex,
}

impl Predicates {
    fn new(yes: &str, no: &str) -> Self {
        Self {
            yes: Regex::new(yes).unwrap(),
            no: Regex::new(no).unwrap(),
        }
    }
    fn read(&self, text: &str) -> Option<bool> {
        let mut negatives = self.no.find_iter(text);
        let negative = negatives.next();
        if negatives.next().is_some() {
            return None;
        }
        let mut positives = self.yes.find_iter(text).filter(|yes| {
            !negative.is_some_and(|no| no.start() <= yes.start() && yes.end() <= no.end())
        });
        let positive = positives.next();
        match (positive, negative) {
            (Some(_), None) if positives.next().is_none() && !UNCLEAR_NEGATIVE.is_match(text) => {
                Some(true)
            }
            (None, Some(_)) => Some(false),
            _ => None,
        }
    }
}

struct Outcome {
    label: &'static str,
    korean: Predicates,
    english: Predicates,
}

impl Outcome {
    fn new(label: &'static str, ko_yes: &str, ko_no: &str, en_yes: &str, en_no: &str) -> Self {
        let en_yes = format!(r"(?i)\b(?:{en_yes})\b");
        let en_no = format!(
            r"(?i)\b(?:(?:not|never|cannot|can['’]t|\w+n['’]t)\s+(?:yet\s+)?(?:be\s+|been\s+|have\s+)?(?:yet\s+)?(?:{en_yes})|{en_no})\b"
        );
        Self {
            label,
            korean: Predicates::new(ko_yes, ko_no),
            english: Predicates::new(&en_yes, &en_no),
        }
    }
}

static OUTCOMES: LazyLock<[Outcome; 6]> = LazyLock::new(|| {
    [
        Outcome::new(
            "승인 여부",
            r"(?:승인|가결)(?:을?\s*받았|이?\s*났|했|하였|됐|되었|합니다|됩니다|된\s*상태)",
            r"(?:승인|가결)(?:을?\s*받|이?\s*나|하|되)지\s*(?:않|못)|(?:승인|가결)(?:이|은)?\s*안\s*(?:됐|되)|(?:미승인|불승인|부결|반려)(?:됐|되었|입니다|했|합니다)|승인(?:을|이)?\s*(?:거절|거부)",
            r"approv(?:e|es|ed)|authoriz(?:e|es|ed)|(?:got|received|obtained)\s+approval",
            r"unapproved|reject(?:ed|s)?|(?:approval|authorization)\s+(?:was\s+)?denied|(?:not|never|didn['’]t)\s+(?:yet\s+)?(?:get|receive|obtain)\s+approval",
        ),
        Outcome::new(
            "완료 여부",
            r"(?:완료|완성)(?:했|됐|되었|하였|입니다|된\s*상태)|끝났|마쳤",
            r"(?:완료하|완료되|끝나|마치|완성되)지\s*(?:않|못)|미완료|(?:완료|완성)(?:가)?\s*안\s*(?:됐|되)",
            r"complete(?:s|d)?|finished|done",
            r"incomplete|unfinished|undone|(?:not|didn['’]t)\s+finish",
        ),
        Outcome::new(
            "동의 여부",
            r"(?:^|[^가-힣])동의(?:했|하였|합니다|해요|한다)|찬성(?:했|합니다)",
            r"동의하지\s*(?:않|못)|반대(?:했|합니다)|동의할\s*수\s*없",
            r"agree(?:d|s)?|consented",
            r"disagree(?:d|s)?",
        ),
        Outcome::new(
            "지원 여부",
            r"지원(?:합니다|됩니다|했|해요|한다|된다|하고\s*있|할\s*수\s*있)",
            r"지원(?:하|되)지\s*(?:않|못)|지원(?:이)?\s*(?:불가능|안\s*됩)|지원할\s*수\s*없|미지원",
            r"support(?:s|ed)?",
            r"unsupported|no\s+support",
        ),
        Outcome::new(
            "취소 여부",
            r"취소(?:했|하였|됐|되었|합니다|됩니다|된\s*상태)",
            r"취소(?:하|되)지\s*(?:않|못)|취소(?:가)?\s*안\s*(?:됐|되)",
            r"cancel(?:s|led|ed)?",
            r"uncancelled|uncanceled",
        ),
        Outcome::new(
            "지급 여부",
            r"(?:지급|결제|입금|납부)(?:했|하였|됐|되었|을?\s*완료했)",
            r"(?:지급|결제|입금|납부)(?:하|되)지\s*(?:않|못)|미지급|미납(?:입니다|됐|되었)",
            r"paid|pay",
            r"unpaid|outstanding\s+payment",
        ),
    ]
});

static UNCLEAR_NEGATIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b(?:no|not|never|neither|unavailable|lacks?|lacking|cannot|\w+n['’]t)\b|지\s*(?:않|못)|못했|안\s+"
).unwrap()
});

static COMPLEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
    r"(?i)[?？]|\b(?:if|unless|whether|without|but|however|except|before|after|until|should|would|might|may\s+(?:not|be|have|approve|complete|agree|support|cancel|pay)|could|will|must|can|please|unavailable|pending|awaiting|discontinued|unclear|uncertain)\b|",
    r"\b(?:far\s+from|yet\s+to|to\s+(?:approve|complete|agree|support|cancel|pay)|not\s+(?:yet\s+)?to)\b|",
    r"\bnot\s+(?:only|necessarily|un\w+|incomplete|unsupported|rejected|denied)|\bno\s+(?:longer|need)|",
    r"지\s*않은\s*(?:것|건)|않지는|아니|않으면|(?:하|되|가|나)면|했지만|됐지만|였지만|지만\s|여부|예정|계획입니다|확인해|필요|하지\s*않을|[가-힣](?:나요|습니까|을까요|는지)\s*[.!]?$",
)).unwrap()
});

pub(super) fn conflict(source: &str, target: &str, from: &str) -> Option<&'static str> {
    let (ko, en) = if from == "ko" {
        (source, target)
    } else {
        (target, source)
    };
    if COMPLEX.is_match(ko) || COMPLEX.is_match(en) {
        return None;
    }
    for outcome in OUTCOMES.iter() {
        if let Some(yes) = outcome.korean.read(ko) {
            if outcome
                .english
                .read(en)
                .is_some_and(|translated| yes != translated)
            {
                return Some(outcome.label);
            }
        }
    }
    None
}
