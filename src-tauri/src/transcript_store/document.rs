//! Presentation metadata belongs to an immutable note edition, not to the
//! recording. Older editions have no type field and remain meeting minutes.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(unix, derive(rmcp::schemars::JsonSchema))]
#[cfg_attr(unix, schemars(crate = "rmcp::schemars"))]
pub enum DocumentType {
    #[default]
    Meeting,
    Education,
    Lecture,
}

impl DocumentType {
    pub(super) fn is_meeting(&self) -> bool {
        *self == Self::Meeting
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Meeting => "회의록",
            Self::Education => "교육 노트",
            Self::Lecture => "강연 노트",
        }
    }
    pub(super) fn date_label(self) -> &'static str {
        match self {
            Self::Meeting => "회의일",
            Self::Education => "교육일",
            Self::Lecture => "강연일",
        }
    }
    pub(super) fn task_label(self) -> &'static str {
        if self == Self::Education {
            "복습 과제"
        } else {
            "후속 작업"
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(unix, derive(rmcp::schemars::JsonSchema))]
#[cfg_attr(unix, schemars(crate = "rmcp::schemars"))]
pub enum NoteSection {
    Goal,
    Concept,
    Practice,
    Result,
    Thesis,
    Case,
    Limit,
    Insight,
    Qa,
}
impl NoteSection {
    pub(super) fn valid_for(self, kind: DocumentType) -> bool {
        use NoteSection::*;
        match self {
            Goal | Concept | Practice | Result => kind == DocumentType::Education,
            Thesis | Case | Limit | Insight => kind == DocumentType::Lecture,
            Qa => !kind.is_meeting(),
        }
    }
    pub(super) fn label(self) -> &'static str {
        use NoteSection::*;
        match self {
            Goal => "학습 목표",
            Concept => "핵심 개념",
            Practice => "실습",
            Result => "결과 확인",
            Thesis => "핵심 주장",
            Case => "주요 사례",
            Limit => "사례의 한계",
            Insight => "시사점",
            Qa => "질의응답",
        }
    }
}
