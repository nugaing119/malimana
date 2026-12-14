use super::{Draft, Fact, Item, Kind};
use crate::history::HistoryError;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewState {
    Draft,
    Edited,
    Final,
}

impl ReviewState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Draft => "초안",
            Self::Edited => "수정본",
            Self::Final => "확정본",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewFact {
    pub text: String,
    /// None is a human-entered value with no quoted source.
    pub segment_id: Option<String>,
}
impl From<&Fact> for ReviewFact {
    fn from(f: &Fact) -> Self {
        Self {
            text: f.text.clone(),
            segment_id: Some(f.segment_id.clone()),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewItem {
    pub id: String,
    pub kind: Kind,
    pub segment_id: String,
    pub text: String,
    pub owner: Option<ReviewFact>,
    pub due: Option<ReviewFact>,
    pub replaces: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support: Option<Fact>,
}

fn generated_id(item: &Item) -> String {
    let kind = match item.kind {
        Kind::Summary => "summary",
        Kind::Decision => "decision",
        Kind::Action => "action",
        Kind::Open => "open",
        Kind::Change => "change",
    };
    format!("{kind}-{}", item.line)
}

pub(crate) fn generated_items(draft: &Draft) -> Vec<ReviewItem> {
    let mut targets = HashMap::new();
    for item in &draft.items {
        if matches!(item.kind, Kind::Decision | Kind::Action) {
            targets
                .entry(item.line)
                .or_insert_with(|| generated_id(item));
        }
    }
    draft
        .items
        .iter()
        .map(|item| ReviewItem {
            id: generated_id(item),
            kind: item.kind,
            segment_id: item.segment_id.clone(),
            text: item.text.clone(),
            owner: item.owner.as_ref().map(ReviewFact::from),
            due: item.due.as_ref().map(ReviewFact::from),
            support: item.support.clone(),
            replaces: item.replaces.and_then(|line| targets.get(&line).cloned()),
        })
        .collect()
}

pub(crate) fn validate(items: &[ReviewItem], original: &[ReviewItem]) -> Result<(), HistoryError> {
    let originals: HashMap<_, _> = original.iter().map(|i| (i.id.as_str(), i)).collect();
    let targets: HashSet<_> = items
        .iter()
        .filter(|i| matches!(i.kind, Kind::Decision | Kind::Action))
        .map(|i| i.id.as_str())
        .collect();
    let mut ids = HashSet::new();
    for item in items {
        if !ids.insert(&item.id)
            || (!originals.contains_key(item.id.as_str())
                && uuid::Uuid::parse_str(&item.id).is_err())
            || item.support.as_ref().is_some_and(|fact| {
                originals.get(item.id.as_str()).is_none_or(|original| {
                    original.support.as_ref() != Some(fact)
                        || original.segment_id != item.segment_id
                })
            })
            || item.text.trim().is_empty()
            || item.segment_id.is_empty()
            || (item.kind != Kind::Action && (item.owner.is_some() || item.due.is_some()))
            || [&item.owner, &item.due].into_iter().flatten().any(|f| {
                f.text.trim().is_empty() || f.segment_id.as_ref().is_some_and(String::is_empty)
            })
            || item.replaces.as_ref().is_some_and(|target| {
                item.kind != Kind::Change || !targets.contains(target.as_str())
            })
        {
            return Err(HistoryError::Invalid);
        }
    }
    Ok(())
}
