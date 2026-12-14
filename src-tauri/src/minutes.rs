//! On-disk types used by existing meeting archives, manual review and exports.
use serde::{Deserialize, Serialize};
pub mod export;
pub mod review;
mod rules;
pub(crate) mod technical;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(unix, derive(rmcp::schemars::JsonSchema))]
#[cfg_attr(unix, schemars(crate = "rmcp::schemars"))]
pub enum Kind {
    Summary,
    Decision,
    Action,
    Open,
    Change,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    pub segment_id: String,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub line: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related_sequences: Vec<u64>,
    pub kind: Kind,
    pub segment_id: String,
    pub text: String,
    pub owner: Option<Fact>,
    pub due: Option<Fact>,
    pub replaces: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support: Option<Fact>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Draft {
    pub model: String,
    pub model_sha256: String,
    pub prompt_sha256: String,
    pub runtime_version: String,
    pub items: Vec<Item>,
    #[serde(default)]
    pub missed: Vec<Missed>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pass {
    Records,
    Actions,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Missed {
    pub first: String,
    pub last: String,
    pub pass: Pass,
    #[serde(default)]
    pub reason: String,
}
