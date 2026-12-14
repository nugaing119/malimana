//! Conservative cues for capability and explicit prerequisites in live captions.
use crate::translation::LiveMeaningRepair;
use regex::Regex;
use std::sync::LazyLock;

static KOREAN_CAN_RUN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:돌릴|돌아갈|실행할|구동할|동작할|작동할|배포할|사용할)\s*수\s*있|안정적으로\s*(?:돌[아리거]|실행|구동|동작|작동|배포)",
    ).unwrap()
});
static KOREAN_CANNOT_RUN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:^|[^가-힣])(?:못\s*|안\s+)(?:돌[아리려]|실행|구동|동작|작동|배포|사용)|",
        r"(?:돌릴|돌아갈|실행할|구동할|동작할|작동할|배포할|사용할)\s*수\s*(?:없|있지\s*않)|",
        r"(?:돌아가|실행되|구동되|동작하|작동하|배포되)\s*지\s*(?:않|못)"
    ))
    .unwrap()
});
static ENGLISH_CAN_RUN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(?:can|is able to|are able to)\s+(?:also\s+|even\s+)?(?:be\s+)?(?:run|work|executed?|deployed?|used?)\b|",
        r"\b(?:runs|works|operates)(?:\s+[a-z]+){0,4}\s+(?:stably|reliably|smoothly)\b"
    )).unwrap()
});
static ENGLISH_CANNOT_RUN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(?:cannot|can\s+not|can['’]t|could['’]t|does\s+not|doesn['’]t|will\s+not|won['’]t|",
        r"not\s+able\s+to|unable\s+to|fail(?:s|ed)?\s+to)\s+(?:even\s+)?(?:be\s+)?",
        r"(?:run|work|operate|executed?|deployed?|used?)\b"
    ))
    .unwrap()
});
static KOREAN_PREREQUISITE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:때|경우|조건)에?\s*만(?:$|[^가-힣])|(?:어야|아야|해야|이어야|돼야|인 경우에만)(?:만)?(?:$|[^가-힣])|필수\s*조건",
    ).unwrap()
});
static ENGLISH_PREREQUISITE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:only\s+(?:if|when|after|once|with|on condition)|if and only if|requires?|prerequisite|must\s+\S+.{0,45}\b(?:before|to)|after\s+(?:obtaining|receiving|securing|getting)\s+(?:approval|permission|authorization))\b",
    ).unwrap()
});
static KOREAN_APPROVAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"승인|허가|동의").unwrap());
static ENGLISH_APPROVAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:approval|approved|authorization|authorized|permission|consent)\b")
        .unwrap()
});
static ENGLISH_DEPLOY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bdeploy(?:s|ed|ing|ment)?\b").unwrap());
static KOREAN_NEGATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)(?:안|못)\s|지\s*않|수\s*없|비승인|거부|반려").unwrap());
static ENGLISH_NEGATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b(?:not|no|never|cannot|unless|without|den(?:y|ies|ied|ial)|reject(?:s|ed|ion)?|refus(?:e|es|ed|al)|\w+n['’]t)\b"
).unwrap()
});

#[derive(Default)]
pub(super) struct Meaning {
    capability: Option<bool>,
    approval_gate: bool,
}

impl Meaning {
    pub(super) fn read(text: &str, language: &str) -> Self {
        let (positive, negative, prerequisite) = match language {
            "ko" => (&*KOREAN_CAN_RUN, &*KOREAN_CANNOT_RUN, &*KOREAN_PREREQUISITE),
            "en" => (
                &*ENGLISH_CAN_RUN,
                &*ENGLISH_CANNOT_RUN,
                &*ENGLISH_PREREQUISITE,
            ),
            _ => return Self::default(),
        };
        let can_run = positive.find_iter(text).any(|cue| {
            let remainder = text[cue.end()..].trim_start();
            language != "ko"
                || !["지 않", "하지 않", "되지 않"]
                    .iter()
                    .any(|tail| remainder.starts_with(tail))
        });
        let capability = match (can_run, negative.is_match(text)) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            // Mixed clauses and ambiguous wording need clause-level alignment.
            _ => None,
        };
        let approval_and_deployment = match language {
            "ko" => {
                KOREAN_APPROVAL.is_match(text)
                    && text.contains("배포")
                    && !KOREAN_NEGATION.is_match(text)
            }
            "en" => {
                ENGLISH_APPROVAL.is_match(text)
                    && ENGLISH_DEPLOY.is_match(text)
                    && !ENGLISH_NEGATION.is_match(text)
            }
            _ => false,
        };
        Self {
            capability,
            approval_gate: approval_and_deployment && prerequisite.is_match(text),
        }
    }

    fn contradicts_capability(&self, draft: &Self) -> bool {
        matches!((self.capability, draft.capability), (Some(a), Some(b)) if a != b)
    }

    pub(super) fn repair(&self, draft: &Self) -> Option<LiveMeaningRepair> {
        let can_run = self
            .capability
            .filter(|_| self.contradicts_capability(draft));
        let approval_required_before_deployment =
            (self.approval_gate && !draft.approval_gate).then_some(true);
        (can_run.is_some() || approval_required_before_deployment.is_some()).then_some(
            LiveMeaningRepair {
                can_run,
                approval_required_before_deployment,
            },
        )
    }

    pub(super) fn restored_by(&self, draft: &Self, revised: &Self) -> bool {
        // A contrary result is not repaired by dropping the capability clause.
        (!self.contradicts_capability(draft) || self.capability == revised.capability)
            && (!self.approval_gate || revised.approval_gate)
            && !self.contradicts_capability(revised)
    }
}
