//! A4 print plan shared by Word and macOS. Each saved entry is printed once.
//! File exports never infer a deadline, owner, quotation or approval.
use super::{charts, stamp, Block, MeetingReport, ParagraphStyle};
use crate::{
    minutes::Kind,
    transcript_store::{DocumentType, NoteEntry, NoteSection, NoteVersion},
};
use serde::Serialize;

const INK: &str = "172D4A";
const BLUE: &str = "1657C1";
const MUTED: &str = "495F76";
const GREEN: &str = "076354";
const W: u16 = 507;
const EVIDENCE: u16 = 109;
const AMBER: &str = "95420D";
const INDEX: u16 = 74;

#[derive(Serialize)]
pub(super) struct Text {
    pub text: String,
    pub size: u8,
    pub color: &'static str,
    pub bold: bool,
}
fn text(s: impl Into<String>, size: u8, color: &'static str, bold: bool) -> Text {
    Text {
        text: s.into(),
        size,
        color,
        bold,
    }
}
#[derive(Serialize)]
pub(super) struct Cell {
    pub width: u16,
    pub lines: Vec<Text>,
}
fn cell(width: u16, line: Text) -> Cell {
    Cell {
        width,
        lines: vec![line],
    }
}
#[derive(Default, Serialize)]
pub(super) struct Row {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chart: Option<charts::Chart>,
    pub cells: Vec<Cell>,
    pub group: &'static str,
    pub fill: &'static str,
    pub stripe: &'static str,
    pub inset: u16,
    pub side_pad: u16,
    pub before: u16,
    pub after: u16,
    pub pad: u16,
    pub header: bool,
    pub align_top: bool,
    pub keep: bool,
    pub style: &'static str,
}
impl Row {
    fn single(style: &'static str, line: Text, before: u16, after: u16, keep: bool) -> Self {
        Self {
            style,
            cells: vec![cell(W, line)],
            before,
            after,
            keep,
            ..Self::default()
        }
    }
    fn chart(chart: charts::Chart) -> Self {
        Self {
            chart: Some(chart),
            before: 6,
            after: 3,
            ..Self::default()
        }
    }
    fn heading(title: impl Into<String>) -> Self {
        Self::colored_heading(title, INK)
    }
    fn colored_heading(title: impl Into<String>, accent: &'static str) -> Self {
        Self::single("Heading1", text(title, 15, accent, true), 15, 6, true)
    }
    // Keep the section name in the table so it repeats with the evidence label.
    fn section(
        title: &str,
        group: &'static str,
        accent: &'static str,
        index: Option<&str>,
    ) -> Self {
        let mut cells = vec![];
        let label = text(title, 14, accent, true);
        if let Some(description) = index {
            cells.push(cell(INDEX, label));
            cells.push(cell(
                W - INDEX - EVIDENCE,
                text(description, 10, MUTED, true),
            ));
        } else {
            cells.push(cell(W - EVIDENCE, label));
        }
        cells.push(cell(EVIDENCE, text("근거 발언", 10, MUTED, true)));
        Self {
            cells,
            group,
            header: true,
            keep: true,
            before: 10,
            pad: 5,
            style: "Heading1",
            fill: "FFFFFF",
            ..Self::default()
        }
    }
    fn meta(label: impl Into<String>) -> Self {
        Self::single("Caption", text(label, 10, MUTED, false), 1, 5, false)
    }
    fn paragraph(block: Block) -> Self {
        use ParagraphStyle::*;
        let s = block.text;
        match block.style {
            Title => Self::single("Title", text(s, 22, INK, true), 0, 9, true),
            Heading1 => Self::heading(s),
            SpeakerLine | ImportantSpeaker => {
                Self::single("Caption", text(s, 10, BLUE, true), 5, 2, true)
            }
            Caption => Self::meta(s),
            _ => Self::single("Normal", text(s, 11, INK, false), 0, 4, false),
        }
    }
}
fn evidence(
    note: &NoteVersion,
    entry: &NoteEntry,
    times: &std::collections::HashMap<u64, u64>,
    accent: &'static str,
) -> Cell {
    let mut lines = vec![];
    if let Some(id) = entry.sequence {
        if let Some(ms) = times.get(&id) {
            let mut label = stamp(*ms);
            if entry.evidence().any(|n| note.bookmarks.contains(&n)) {
                label.push_str("    ★");
            }
            lines.push(text(label, 10, accent, true));
        }
        let ids = std::iter::once(id)
            .chain(entry.related_sequences.iter().copied())
            .map(|seq| seq.to_string())
            .collect::<Vec<_>>();
        lines.push(text(format!("발언 {}", ids.join(", ")), 9, MUTED, false));
        for seq in entry.evidence() {
            if let Some(name) = note.speakers.get(&seq) {
                lines.push(text(format!("발언 {seq}  {name}"), 9, MUTED, false));
            }
        }
    } else {
        lines.push(text("근거 미지정", 9, MUTED, false));
    }
    Cell {
        width: EVIDENCE,
        lines,
    }
}
fn statement(entry: &NoteEntry, lead: bool, accent: &'static str) -> Cell {
    let mut c = cell(
        W - EVIDENCE,
        text(
            &entry.text,
            if lead { 14 } else { 11 },
            if lead { accent } else { INK },
            lead,
        ),
    );
    if entry.section == Some(NoteSection::Qa) {
        // Preserve all words. Only explicit question boundaries get a new line.
        if let Some((question, answer)) = entry.text.split_once("? ") {
            if !question.trim().is_empty() && !answer.trim().is_empty() {
                c.lines = vec![
                    text(format!("{question}?"), 11, accent, true),
                    text(answer, 11, INK, false),
                ];
            }
        }
    }
    for (key, value) in [("담당", &entry.owner), ("기한", &entry.due)] {
        if !value.is_empty() {
            c.lines
                .push(text(format!("{key}  {value}"), 10, GREEN, true));
        }
    }
    c
}
const TASKS: [(&str, u16); 4] = [
    ("할 일", 207),
    ("담당자", 87),
    ("기한 또는 시점", 111),
    ("근거 발언", 102),
];

fn task(entry: &NoteEntry, mut refs: Cell, alternate: bool) -> Row {
    let who = if entry.owner.trim().is_empty() {
        text("미지정", 10, AMBER, true)
    } else {
        text(&entry.owner, 10, INK, true)
    };
    let when = if entry.due.trim().is_empty() {
        text("미정", 10, AMBER, true)
    } else {
        text(&entry.due, 10, GREEN, true)
    };
    refs.width = TASKS[3].1;
    Row {
        group: "tasks",
        pad: 6,
        align_top: true,
        fill: if alternate { "F0F7F5" } else { "FFFFFF" },
        cells: vec![
            cell(TASKS[0].1, text(&entry.text, 11, INK, false)),
            cell(TASKS[1].1, who),
            cell(TASKS[2].1, when),
            refs,
        ],
        ..Row::default()
    }
}
// Opt-in label from the minutes author. Never extract figures from prose
// (targets, estimates, ranges and negations need their surrounding context).
pub(super) fn reading(entry: &NoteEntry) -> Option<(&str, &str)> {
    static MEASURE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
        r"^실측 ([^\r\n]{1,26}) ([0-9]+(?:\.[0-9]+)?(?:ms|s|%|GB|MB|초|분|건|명|개|배|원|회))\z"
    ).unwrap()
    });
    if entry.kind != Kind::Summary || !entry.owner.is_empty() || !entry.due.is_empty() {
        return None;
    }
    let parts = MEASURE.captures(&entry.text)?;
    let name = parts.get(1)?.as_str();
    let value = parts.get(2)?.as_str();
    static LABEL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^(?:(?:[0-9]{1,2}백분위|[pP][0-9]{1,2}) )?[\p{L} ]+\z").unwrap()
    });
    static QUALIFIER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)목표|예상|통과|조건|기준|이상|이하|초과|미만|미측정|미확인|추정|예측|근사|약|최소|최대|범위|미정|가정|오차|한도|아님|부정|아니|대략|예정|target|limit|threshold|forecast|approx|estimate"
    ).unwrap()
    });
    if value.len() > 12
        || name.trim().is_empty()
        || !LABEL.is_match(name)
        || QUALIFIER.is_match(name)
    {
        return None;
    }
    Some((name, value))
}
fn add_measurements(
    rows: &mut Vec<Row>,
    entries: &[NoteEntry],
    refs: &impl Fn(&NoteEntry) -> Cell,
    featured: &mut std::collections::HashSet<usize>,
) {
    let mut measurements = Vec::new();

    for (i, entry) in entries.iter().enumerate() {
        if let Some((name, value)) = reading(entry) {
            let size = if value.chars().count() > 10 { 16 } else { 19 };
            let mut lines = vec![text(name, 11, INK, true), text(value, size, BLUE, true)];
            lines.extend(refs(entry).lines);
            measurements.push(Cell { width: 0, lines });
            featured.insert(i);
        }
    }
    if !measurements.is_empty() {
        rows.push(Row::heading("주요 실측값"));
        let mut remaining = measurements.into_iter();
        while remaining.len() > 0 {
            let n = remaining.len().min(3);
            let mut cells = remaining.by_ref().take(n).collect::<Vec<_>>();
            for c in &mut cells {
                c.width = W / n as u16;
            }
            cells[n - 1].width += W % n as u16;
            rows.push(Row {
                group: if n == 3 { "metrics" } else { "remaining" },
                align_top: true,
                cells,
                pad: 9,
                fill: "ECF4FF",
                ..Row::default()
            });
        }
    }
}

fn add_tasks(
    rows: &mut Vec<Row>,
    entries: &[NoteEntry],
    refs: &impl Fn(&NoteEntry) -> Cell,
    tasks: &[usize],
    kind: DocumentType,
) {
    if !tasks.is_empty() {
        let mut labels = TASKS;
        if kind == DocumentType::Education {
            labels[0].0 = "과제";
            labels[1].0 = "대상";
        }
        rows.push(Row::heading(format!(
            "{} {}건",
            kind.task_label(),
            tasks.len()
        )));
        rows.push(Row {
            group: "tasks",
            header: true,
            keep: true,
            pad: 6,
            fill: "10453C",
            cells: labels
                .iter()
                .map(|&(s, w)| cell(w, text(s, 10, "FFFFFF", true)))
                .collect(),
            ..Row::default()
        });
        for (i, &idx) in tasks.iter().enumerate() {
            let e = &entries[idx];
            let mut row = task(e, refs(e), i % 2 == 1);
            // Start with two tasks when possible. A long list can flow at any later row.
            row.keep = i == 0 && tasks.len() > 1;
            rows.push(row);
        }
    }
}

fn title_size(title: &str) -> u8 {
    // Keep a short last word with its title when a modest reduction suffices.
    let units: usize = title
        .chars()
        .map(|c| if c.is_ascii() { 6 } else { 10 })
        .sum();
    (usize::from(W) * 10 / units.max(1)).clamp(18, 22) as u8
}

impl MeetingReport {
    pub(super) fn paper(&self, include_charts: bool) -> Vec<Row> {
        let Some(note) = &self.minutes else {
            return self.paragraphs().into_iter().map(Row::paragraph).collect();
        };
        let mut rows = vec![];
        let source = super::evidence_source(note);
        let kind = note.body.document_type;
        let accent = match kind {
            DocumentType::Meeting => BLUE,
            DocumentType::Education => GREEN,
            DocumentType::Lecture => "963F24",
        };
        let mut label = format!("Malimana      {}", kind.label());
        if !note.body.date.is_empty() {
            label.push_str(&format!("         {}", note.body.date));
        }
        rows.push(Row::single(
            "Normal",
            text(label, 11, accent, true),
            0,
            5,
            true,
        ));
        rows.push(Row::single(
            "Title",
            text(&note.body.title, title_size(&note.body.title), INK, true),
            0,
            6,
            true,
        ));
        let star = if note.bookmarks.is_empty() {
            ""
        } else {
            "     ★ 중요"
        };
        rows.push(Row::meta(format!(
            "보관함 #{:04}     자막 버전 {}     {} 버전 {}     {}     근거 {}     시각은 대표 발언 종료 기준{star}",
            self.number, self.revision,kind.label(), note.edition, note.origin, source
        )));
        if !note.body.attendees.is_empty() {
            rows.push(Row::meta(format!("참석자   {}", note.body.attendees)));
        }
        if note.missed > 0 {
            rows.push(Row {
                cells: vec![cell(
                    W,
                    text(
                        format!("생성 당시 확인이 필요했던 구간 {}개", note.missed),
                        11,
                        AMBER,
                        true,
                    ),
                )],
                group: "warning",
                fill: "FFF5E8",
                stripe: AMBER,
                inset: 5,
                pad: 7,
                keep: !note.unverified.is_empty(),
                before: 6,
                ..Row::default()
            });
            for range in &note.unverified {
                let pass = super::pass_label(range.pass);
                rows.push(Row::meta(format!(
                    "{pass}    발언 {}~{}    {}",
                    range.first, range.last, range.reason
                )));
            }
        }
        if kind.is_meeting() {
            self.meeting_rows(&mut rows, note, include_charts);
        } else {
            self.note_rows(&mut rows, note, accent, include_charts);
        }
        // Horizontal padding is shared by both renderers. Vertical padding
        // stays independent so the reference column aligns on every row.
        for row in &mut rows {
            if !row.group.is_empty() {
                row.side_pad = 6;
            }
        }
        let mut captions = vec![];
        self.append_captions(&mut captions);
        rows.extend(captions.into_iter().map(Row::paragraph));
        rows
    }
    fn note_rows(
        &self,
        rows: &mut Vec<Row>,
        note: &NoteVersion,
        accent: &'static str,
        include_charts: bool,
    ) {
        let entries = &note.body.entries;
        let refs = |e: &NoteEntry| evidence(note, e, &self.evidence_times, accent);
        let kind = note.body.document_type;
        let pale = if kind == DocumentType::Education {
            "EAF6F1"
        } else {
            "FBF0E9"
        };
        for section in &self
            .outline
            .as_ref()
            .expect("saved document outline")
            .sections
        {
            let Some(&first_index) = section.entries.first() else {
                continue;
            };
            let first = &entries[first_index];
            if first.kind == Kind::Action {
                add_tasks(rows, entries, &refs, &section.entries, kind);
                continue;
            }
            let topic = first.section;
            let ink = if topic == Some(NoteSection::Limit) {
                AMBER
            } else {
                accent
            };
            let index = match topic {
                Some(NoteSection::Practice) => Some(("실습", "진행 내용")),
                Some(NoteSection::Case) => Some(("사례", "주요 내용")),
                _ => None,
            };
            rows.push(Row::section(
                &section.title,
                "note",
                ink,
                index.map(|(_, label)| label),
            ));
            for (position, &idx) in section.entries.iter().enumerate() {
                let item = &entries[idx];
                let lead = matches!(topic, Some(NoteSection::Goal | NoteSection::Thesis));
                let mut body = statement(item, lead, ink);
                let mut cells = Vec::new();
                if let Some((label, _)) = index {
                    body.width -= INDEX;
                    cells.push(cell(
                        INDEX,
                        text(format!("{label} {}", position + 1), 10, ink, true),
                    ));
                }
                cells.extend([body, refs(item)]);
                let (fill, stripe) = match topic {
                    Some(NoteSection::Goal | NoteSection::Thesis) => (pale, ink),
                    Some(NoteSection::Limit) => ("FFF7EA", AMBER),
                    Some(NoteSection::Result | NoteSection::Insight) => (pale, ""),
                    Some(NoteSection::Practice | NoteSection::Case) if position % 2 == 1 => {
                        ("F6F8FB", "")
                    }
                    _ => ("FFFFFF", ""),
                };
                rows.push(Row {
                    group: "note",
                    cells,
                    pad: if lead { 10 } else { 7 },
                    keep: section.entries.len() <= 3 && position + 1 < section.entries.len(),
                    align_top: true,
                    fill,
                    stripe,
                    inset: if stripe.is_empty() { 0 } else { 5 },
                    ..Row::default()
                });
            }
            if include_charts && matches!(topic, Some(NoteSection::Result | NoteSection::Case)) {
                if let Some(chart) = section
                    .entries
                    .iter()
                    .find_map(|&i| charts::example(&entries[i], accent))
                {
                    rows.push(Row::chart(chart));
                }
            }
        }
    }
    fn meeting_rows(&self, rows: &mut Vec<Row>, note: &NoteVersion, include_charts: bool) {
        let entries = &note.body.entries;
        let indices = |kind| {
            entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| (e.kind == kind).then_some(i))
                .collect::<Vec<_>>()
        };
        let refs = |e: &NoteEntry| evidence(note, e, &self.evidence_times, BLUE);
        let decisions = indices(Kind::Decision);
        let tasks = indices(Kind::Action);
        let changes = indices(Kind::Change);
        // Context fragments have their own section and are not open items.
        let unresolved: Vec<_> = indices(Kind::Open)
            .into_iter()
            .filter(|&i| !crate::minutes::technical::fragment(&entries[i].text))
            .collect();
        let unassigned = tasks
            .iter()
            .filter(|&&i| entries[i].owner.trim().is_empty())
            .count();
        let mut totals = Vec::new();
        for (name, count) in [
            ("결정", decisions.len()),
            ("후속 작업", tasks.len()),
            ("담당 미지정", unassigned),
            ("변경", changes.len()),
            ("미결", unresolved.len()),
        ] {
            if count > 0 {
                totals.push(format!("{name} {count}건"));
            }
        }
        if !totals.is_empty() {
            rows.push(Row::single(
                "Normal",
                text(totals.join("       "), 11, BLUE, true),
                3,
                1,
                true,
            ));
        }
        let add_entries =
            |rows: &mut Vec<Row>, title: &str, group: &'static str, indices: &[usize]| {
                if indices.is_empty() {
                    return;
                }
                let ink = match group {
                    "open" => AMBER,
                    "decision" => BLUE,
                    _ => INK,
                };
                rows.push(Row::section(title, group, ink, None));
                for (i, &idx) in indices.iter().enumerate() {
                    let e = &entries[idx];
                    let lead = group == "decision" && i == 0;
                    let (fill, stripe) = match group {
                        "decision" if lead => ("ECF4FF", BLUE),
                        "open" => ("FFFAF2", AMBER),
                        _ => ("FFFFFF", ""),
                    };
                    rows.push(Row {
                        group,
                        pad: if lead { 9 } else { 5 },
                        align_top: true,
                        inset: if stripe.is_empty() { 0 } else { 5 },
                        stripe,
                        fill,
                        cells: vec![statement(e, lead, BLUE), refs(e)],
                        ..Row::default()
                    });
                }
            };
        add_entries(rows, "결정 사항", "decision", &decisions);
        add_entries(rows, "변경 사항", "change", &changes);
        add_tasks(rows, entries, &refs, &tasks, DocumentType::Meeting);
        let mut featured = std::collections::HashSet::new();
        add_measurements(rows, entries, &refs, &mut featured);
        if include_charts {
            if let Some(chart) = charts::meeting(entries, BLUE) {
                rows.push(Row::chart(chart));
            }
        }
        add_entries(rows, "미결 사항", "open", &unresolved);
        featured.extend(unresolved);
        if let Some(outline) = &self.outline {
            for section in &outline.sections {
                let summaries: Vec<_> = section
                    .entries
                    .iter()
                    .copied()
                    .filter(|&i| {
                        matches!(entries[i].kind, Kind::Summary | Kind::Open)
                            && !featured.contains(&i)
                    })
                    .collect();
                add_entries(rows, &section.title, "discussion", &summaries);
            }
        }
    }
}
