//! One presentation plan for the library, Word, PDF and text exports.
//! Indices always point into the selected version. Never rewrite old notes.
use super::{DocumentType, NoteEntry, NoteSection, NoteVersion};
use crate::minutes::{technical, Kind};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use technical::Topic;

#[derive(Serialize)]
pub struct NoteView {
    #[serde(flatten)]
    note: NoteVersion,
    outline: NoteOutline,
}
impl From<NoteVersion> for NoteView {
    fn from(note: NoteVersion) -> Self {
        Self {
            outline: NoteOutline::new(&note),
            note,
        }
    }
}

#[derive(Serialize)]
pub(super) struct NoteOutline {
    pub highlights: Vec<Highlight>,
    pub context: Vec<u64>,
    pub sections: Vec<Section>,
}
#[derive(Serialize)]
pub(super) struct Highlight {
    pub entry: usize,
    pub label: &'static str,
    pub text: String,
}
#[derive(Serialize)]
pub(super) struct Section {
    pub title: String,
    pub entries: Vec<usize>,
}

// Declaration order is the reading order. Labels do not determine
// membership, priority, or whether a section appears in an export.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Discussion,
    Diagnostic(Topic),
    Decision,
    Change,
    Action,
    Open,
    Context,
}
impl Group {
    fn for_entry(row: &NoteEntry) -> Self {
        match row.kind {
            Kind::Summary | Kind::Open if technical::fragment(&row.text) => Self::Context,
            Kind::Summary => technical::topic(&row.text)
                .map(Self::Diagnostic)
                .unwrap_or(Self::Discussion),
            Kind::Decision => Self::Decision,
            Kind::Action => Self::Action,
            Kind::Open => Self::Open,
            Kind::Change => Self::Change,
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Discussion => "주요 논의",
            Self::Diagnostic(Topic::Problem) => "문제",
            Self::Diagnostic(Topic::Cause) => "원인",
            Self::Diagnostic(Topic::Hypothesis) => "원인 후보",
            Self::Diagnostic(Topic::Remedy) => "해결 방안",
            Self::Decision => "결정 사항",
            Self::Change => "변경 사항",
            Self::Action => "할 일",
            Self::Open => "미결 사항",
            Self::Context => "문맥 확인",
        }
    }
    fn highlight(self, text: &str) -> (u8, &'static str) {
        match self {
            Self::Decision
                if [
                    "보류하기로",
                    "보류했습니다",
                    "보류하였습니다",
                    "보류됐습니다",
                ]
                .iter()
                .any(|v| text.contains(v)) =>
            {
                (0, "보류")
            }
            Self::Decision => (0, "결정"),
            Self::Change => (0, "변경"),
            Self::Discussion if technical::is_reading(text) => (1, "측정"),
            Self::Diagnostic(Topic::Problem) => (1, self.title()),
            Self::Diagnostic(Topic::Cause | Topic::Remedy) => (2, self.title()),
            Self::Open => (3, "미결"),
            Self::Action => (4, self.title()),
            Self::Discussion if technical::duration_estimate(text) => (5, "예상"),
            _ => (5, self.title()),
        }
    }
}

// Only shorten unambiguous sentence endings. Never cut a number,
// a version, a name or a qualification to meet a character budget.
fn concise(label: &str, text: &str) -> String {
    let s = text.trim();
    let end = s.trim_end_matches(['.', '。']);
    let short = match label {
        "보류" => [
            "를 보류하기로 했습니다",
            "을 보류하기로 했습니다",
            "는 보류하기로 했습니다",
            "은 보류하기로 했습니다",
        ]
        .iter()
        .find_map(|tail| end.strip_suffix(tail).map(|t| format!("{t} 보류"))),
        "측정" => ["였습니다", "이었습니다", "입니다"]
            .iter()
            .find_map(|tail| end.strip_suffix(tail).map(str::to_owned)),
        "결정" => end.strip_suffix("하기로 결정했습니다").map(str::to_owned),
        "문제" => end
            .strip_suffix("가 발생했습니다")
            .map(|t| format!("{t} 발생")),
        "원인" => end
            .strip_prefix("원인은 ")
            .and_then(|t| {
                t.strip_suffix("으로 확인됐습니다")
                    .or_else(|| t.strip_suffix("로 확인됐습니다"))
            })
            .map(|t| format!("{t} 확인")),
        _ => None,
    };
    short
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

// Course and talk structure is explicit. Keep decision and task semantics
// when someone changes the type of an existing note without rewriting it.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum NoteGroup {
    Topic(NoteSection),
    Body,
    Decision,
    Change,
    Open,
    Action,
}
impl NoteOutline {
    fn structured(note: &NoteVersion) -> Self {
        let education = note.body.document_type == DocumentType::Education;
        let mut context = std::collections::BTreeSet::new();
        let mut groups: BTreeMap<NoteGroup, Vec<usize>> = BTreeMap::new();
        for (idx, entry) in note.body.entries.iter().enumerate() {
            if matches!(entry.kind, Kind::Summary | Kind::Open) && technical::fragment(&entry.text)
            {
                context.extend(entry.evidence());
            }
            let key = match entry.kind {
                Kind::Summary => entry
                    .section
                    .map(NoteGroup::Topic)
                    .unwrap_or(NoteGroup::Body),
                Kind::Decision => NoteGroup::Decision,
                Kind::Change => NoteGroup::Change,
                Kind::Open => NoteGroup::Open,
                Kind::Action => NoteGroup::Action,
            };
            groups.entry(key).or_default().push(idx);
        }
        let sections = groups
            .into_iter()
            .map(|(key, entries)| {
                let title = match key {
                    NoteGroup::Topic(s) => s.label(),
                    NoteGroup::Body => {
                        if education {
                            "학습 내용"
                        } else {
                            "강연 내용"
                        }
                    }
                    NoteGroup::Decision => "결정 사항",
                    NoteGroup::Change => "변경 사항",
                    NoteGroup::Open => "남은 질문",
                    NoteGroup::Action => note.body.document_type.task_label(),
                };
                Section {
                    title: title.to_owned(),
                    entries,
                }
            })
            .collect();
        Self {
            sections,
            context: context.into_iter().collect(),
            highlights: vec![],
        }
    }
    pub(super) fn new(note: &NoteVersion) -> Self {
        if !note.body.document_type.is_meeting() {
            return Self::structured(note);
        }
        let mut groups: BTreeMap<Group, Vec<usize>> = BTreeMap::new();
        let mut tasks: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut owners = Vec::new();
        let mut candidates = Vec::new();
        let mut seen = HashSet::new();
        for (entry, row) in note.body.entries.iter().enumerate() {
            let group = Group::for_entry(row);
            groups.entry(group).or_default().push(entry);
            if row.kind == Kind::Action {
                let name = row.owner.trim();
                let indices = tasks.entry(name).or_default();
                if indices.is_empty() && !name.is_empty() {
                    owners.push(name);
                }
                indices.push(entry);
            }
            let text = row.text.trim();
            if text.is_empty()
                || !seen.insert(text)
                || text.contains("원문 확인 필요")
                || technical::fragment(text)
            {
                continue;
            }
            let (priority, label) = group.highlight(text);
            let marked = row.evidence().any(|n| note.bookmarks.contains(&n));
            candidates.push((!marked, text.chars().count() > 120, priority, entry, label));
        }
        candidates.sort_unstable();
        // Prefer distinct topics, then other statements in order of importance.
        let mut highlights = Vec::new();
        let mut topics = HashSet::new();
        for fill in [false, true] {
            for &(_, _, _, entry, label) in &candidates {
                if highlights.len() == 5 {
                    break;
                }
                if !fill && !topics.insert(label) {
                    continue;
                }
                if fill && highlights.iter().any(|h: &Highlight| h.entry == entry) {
                    continue;
                }
                let row = &note.body.entries[entry];
                highlights.push(Highlight {
                    entry,
                    label,
                    text: concise(label, &row.text),
                });
            }
        }
        let context = groups
            .get(&Group::Context)
            .into_iter()
            .flatten()
            .flat_map(|&index| note.body.entries[index].evidence())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut sections = vec![];
        for (group, entries) in groups {
            if group == Group::Action {
                for &name in owners.iter().chain(std::iter::once(&"")) {
                    if let Some(entries) = tasks.remove(name) {
                        let who = if name.is_empty() {
                            "담당 미지정"
                        } else {
                            name
                        };
                        sections.push(Section {
                            title: format!("할 일 · {who}"),
                            entries,
                        });
                    }
                }
            } else {
                sections.push(Section {
                    title: group.title().into(),
                    entries,
                });
            }
        }
        Self {
            highlights,
            context,
            sections,
        }
    }
}
