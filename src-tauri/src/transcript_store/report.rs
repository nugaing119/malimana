mod charts;
mod paper;
mod word;
use super::outline::NoteOutline;
use super::{NoteVersion, TranscriptStore};
use crate::live::AudioInput;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs};

#[derive(Deserialize)]
pub struct ReportOptions {
    pub original: bool,
    pub translation: bool,
    pub minutes: Option<i64>,
    pub refinement: Option<i64>,
    pub correction: Option<i64>,
    pub input: Option<AudioInput>,
}

#[derive(Serialize)]
struct Line {
    important: bool,
    sequence: u64,
    end_ms: u64,
    input: AudioInput,
    #[serde(skip_serializing_if = "Option::is_none")]
    speaker: Option<super::Participant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    original: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    translation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    warning: Option<String>,
}

#[derive(Serialize)]
pub struct MeetingReport {
    number: i64,
    revision: i64,
    refinement: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    correction: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    minutes: Option<NoteVersion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outline: Option<NoteOutline>,
    #[serde(skip)]
    evidence_times: HashMap<u64, u64>,
    captions: Vec<Line>,
}

#[derive(Serialize, Clone, Copy)]
enum ParagraphStyle {
    Normal,
    Title,
    Heading1,
    Caption,
    SpeakerLine,
    Important,
    ImportantSpeaker,
    Statement,
}

#[derive(Serialize)]
struct Block {
    style: ParagraphStyle,
    text: String,
}

impl TranscriptStore {
    pub fn meeting_report(
        &self,
        number: i64,
        revision: i64,
        options: &ReportOptions,
    ) -> Result<MeetingReport, String> {
        if !options.original && !options.translation && options.minutes.is_none() {
            return Err("내보낼 내용을 선택하세요.".into());
        }
        let correction = options
            .correction
            .filter(|_| options.original || options.translation);
        let (session, edits) = if let Some(base) = correction {
            if base <= 0 || options.refinement.is_some() {
                return Err("자막 버전 선택을 확인하세요.".into());
            }
            self.edited_session(super::EditTarget {
                number,
                revision,
                base,
            })
            .map_err(|e| e.to_string())?
        } else {
            (
                self.live_library_snapshot(number, Some(revision))
                    .map_err(|e| e.to_string())?
                    .session,
                HashMap::new(),
            )
        };
        let minutes = options
            .minutes
            .map(|id| self.note_version(number, revision, id))
            .transpose()
            .map_err(|e| e.to_string())?;
        // Only the end time of each cited primary caption travels to print.
        let mut evidence_times = HashMap::new();
        if let Some(note) = &minutes {
            let cited: std::collections::HashSet<_> = note
                .body
                .entries
                .iter()
                .filter_map(|e| e.sequence)
                .collect();
            for row in &session.captions {
                if cited.contains(&row.sequence) {
                    evidence_times.insert(row.sequence, row.end_ms);
                }
            }
        }
        let mut captions = vec![];
        let refinement = options
            .refinement
            .filter(|_| options.translation || options.original);
        if options.translation || options.original {
            let mut versions: HashMap<_, _> = if let Some(id) = refinement {
                self.refined_lines(number, revision, id)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .map(|l| (l.sequence, l))
                    .collect()
            } else {
                HashMap::new()
            };
            let roster = self.roster(number, revision).map_err(|e| e.to_string())?;
            let by_line = roster.assigned();
            let marks: std::collections::HashSet<_> = self
                .marked_library(number, revision)
                .map_err(|e| e.to_string())?
                .into_iter()
                .collect();
            let bilingual = session.direction().translation().is_some();
            for row in session.captions {
                if options.input.is_some_and(|i| i != row.input) {
                    continue;
                }
                let refined = versions.remove(&row.sequence);
                let original = options.original.then(|| {
                    refined
                        .as_ref()
                        .and_then(|v| v.corrected.clone())
                        .unwrap_or(row.original)
                });
                let (translation, warning) = if options.translation {
                    match refined {
                        Some(v) if v.translation.is_some() => (v.translation, v.warning),
                        Some(_) => (
                            row.translation,
                            Some("정밀 번역 없음. 가능한 경우 기존 번역 사용".into()),
                        ),
                        None => {
                            let warning = edits.get(&row.sequence).and_then(|entry| {
                                if bilingual && entry.translation.is_none() {
                                    Some("교정 후 재번역 필요".into())
                                } else {
                                    entry.warning.clone()
                                }
                            });
                            (row.translation, warning)
                        }
                    }
                } else {
                    (None, None)
                };
                captions.push(Line {
                    important: marks.contains(&row.sequence),
                    sequence: row.sequence,
                    end_ms: row.end_ms,
                    input: row.input,
                    speaker: by_line.get(&row.sequence).copied().cloned(),
                    original,
                    translation,
                    warning,
                });
            }
            if captions.is_empty()
                || (options.translation
                    && !options.original
                    && captions.iter().all(|v| v.translation.is_none()))
            {
                return Err("선택한 범위에 내보낼 자막이 없습니다.".into());
            }
        }
        Ok(MeetingReport {
            number,
            revision,
            outline: minutes.as_ref().map(NoteOutline::new),
            minutes,
            evidence_times,
            captions,
            correction,
            refinement,
        })
    }
}

fn evidence_source(note: &NoteVersion) -> String {
    note.refinement
        .map(|n| format!("정밀본 {n}"))
        .or_else(|| note.correction.map(|n| format!("교정본 {n}")))
        .unwrap_or_else(|| "원문".into())
}

fn pass_label(pass: crate::minutes::Pass) -> &'static str {
    match pass {
        crate::minutes::Pass::Records => "결정·요약",
        crate::minutes::Pass::Actions => "할 일",
    }
}

fn stamp(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}
impl MeetingReport {
    fn paragraphs(&self) -> Vec<Block> {
        let mut out = vec![];
        let mut add = |style, text| out.push(Block { style, text });
        add(
            ParagraphStyle::Title,
            self.minutes
                .as_ref()
                .map(|v| v.body.title.clone())
                .unwrap_or_else(|| format!("자막 기록 #{:04}", self.number)),
        );
        add(
            ParagraphStyle::Caption,
            format!("보관함 #{:04}, 자막 버전 {}", self.number, self.revision),
        );
        if let Some(v) = &self.minutes {
            let source = evidence_source(v);
            add(
                ParagraphStyle::Caption,
                format!(
                    "{} 버전 {}, {}, 근거 {}",
                    v.body.document_type.label(),
                    v.edition,
                    v.origin,
                    source
                ),
            );
            if !v.body.date.is_empty() {
                add(
                    ParagraphStyle::Normal,
                    format!("{}  {}", v.body.document_type.date_label(), v.body.date),
                );
            }
            if !v.body.attendees.is_empty() {
                add(
                    ParagraphStyle::Normal,
                    format!("참석자  {}", v.body.attendees),
                );
            }
            if v.missed > 0 {
                add(
                    ParagraphStyle::Caption,
                    format!("생성 당시 확인이 필요했던 구간 {}개", v.missed),
                );
                for range in &v.unverified {
                    let title = pass_label(range.pass);
                    add(
                        ParagraphStyle::Caption,
                        format!(
                            "{title} · 발언 {}~{} · {}",
                            range.first, range.last, range.reason
                        ),
                    );
                }
            }
            let outline = self
                .outline
                .as_ref()
                .expect("minutes have a display outline");
            if !outline.highlights.is_empty() {
                add(ParagraphStyle::Heading1, "핵심 요약".into());
                for point in &outline.highlights {
                    let row = &v.body.entries[point.entry];
                    let refs = row
                        .evidence()
                        .map(|n| n.to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    let suffix = if refs.is_empty() {
                        String::new()
                    } else {
                        format!("  [발언 {refs}]")
                    };
                    add(
                        ParagraphStyle::Normal,
                        format!("{} · {}{}", point.label, point.text, suffix),
                    );
                }
            }
            for section in &outline.sections {
                add(ParagraphStyle::Heading1, section.title.clone());
                for &index in &section.entries {
                    let item = &v.body.entries[index];
                    if item.evidence().any(|seq| v.bookmarks.contains(&seq)) {
                        add(ParagraphStyle::Important, format!("★ 중요 · {}", item.text));
                    } else {
                        let style = if item.sequence.is_some()
                            || !item.owner.is_empty()
                            || !item.due.is_empty()
                        {
                            ParagraphStyle::Statement
                        } else {
                            ParagraphStyle::Normal
                        };
                        add(style, item.text.clone());
                    }
                    let mut facts = vec![];
                    for seq in item.evidence() {
                        if let Some(name) = v.speakers.get(&seq) {
                            if item.related_sequences.is_empty() {
                                facts.push(format!("발언자 {name}"));
                            } else {
                                facts.push(format!("발언자 {name} · 발언 {seq}"));
                            }
                        }
                    }
                    if !item.owner.is_empty() {
                        facts.push(format!("담당 {}", item.owner));
                    }
                    if !item.due.is_empty() {
                        facts.push(format!("기한 {}", item.due));
                    }
                    if item.sequence.is_some() {
                        let ids = item
                            .evidence()
                            .map(|n| n.to_string())
                            .collect::<Vec<_>>()
                            .join(", ");
                        facts.push(format!("근거 발언 {ids}"));
                    }
                    if !facts.is_empty() {
                        add(ParagraphStyle::Caption, facts.join(", "));
                    }
                }
            }
        }
        self.append_captions(&mut out);
        out
    }

    fn append_captions(&self, out: &mut Vec<Block>) {
        let mut add = |style, text| out.push(Block { style, text });
        if !self.captions.is_empty() {
            add(
                ParagraphStyle::Heading1,
                self.refinement
                    .map(|i| format!("자막 정밀본 {i}"))
                    .or_else(|| self.correction.map(|i| format!("자막 교정본 {i}")))
                    .unwrap_or_else(|| "저장된 자막".into()),
            );
            for row in &self.captions {
                let source = match row.input {
                    AudioInput::Microphone => "마이크",
                    AudioInput::System => "시스템 소리",
                };
                add(
                    if row.important {
                        ParagraphStyle::ImportantSpeaker
                    } else {
                        ParagraphStyle::SpeakerLine
                    },
                    format!(
                        "{}{}  {}  발언 {}{}",
                        if row.important { "★ 중요 · " } else { "" },
                        stamp(row.end_ms),
                        source,
                        row.sequence,
                        row.speaker
                            .as_ref()
                            .map(|p| format!("  발언자 {}", p.label()))
                            .unwrap_or_default()
                    ),
                );
                if let Some(s) = &row.original {
                    add(ParagraphStyle::Normal, s.clone());
                }
                if let Some(s) = &row.translation {
                    add(ParagraphStyle::Normal, s.clone());
                }
                if let Some(s) = &row.warning {
                    add(ParagraphStyle::Caption, format!("검토 필요  {s}"));
                }
            }
        }
    }
    pub fn render(&self, format: &str) -> Result<Vec<u8>, String> {
        self.render_with_charts(format, true)
    }

    pub fn render_with_charts(
        &self,
        format: &str,
        include_charts: bool,
    ) -> Result<Vec<u8>, String> {
        if format == "json" {
            return serde_json::to_vec_pretty(self).map_err(|e| e.to_string());
        }
        if format == "docx" {
            return word::docx(&self.paper(include_charts));
        }
        if format == "pdf" {
            return pdf(&self.paper(include_charts));
        }
        let blocks = self.paragraphs();
        match format {
            "txt" | "md" => {
                let mut body = String::new();
                for b in blocks {
                    if format == "md" {
                        let prefix = match b.style {
                            ParagraphStyle::Title => "# ",
                            ParagraphStyle::Heading1 => "## ",
                            _ => "",
                        };
                        body.push_str(prefix);
                        body.push_str(&crate::minutes::export::literal(&b.text, true));
                    } else {
                        body.push_str(&b.text);
                    }
                    body.push_str("\n\n");
                }
                Ok(body.into_bytes())
            }
            _ => Err("지원하지 않는 파일 형식입니다.".into()),
        }
    }
}

#[cfg(target_os = "macos")]
fn pdf(blocks: &[paper::Row]) -> Result<Vec<u8>, String> {
    use std::os::unix::ffi::OsStrExt;
    extern "C" {
        fn malimana_report_pdf(
            bytes: *const u8,
            length: usize,
            path: *const std::ffi::c_char,
        ) -> bool;
    }
    let data = serde_json::to_vec(blocks).map_err(|e| e.to_string())?;
    let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
    let path = folder.path().join("report.pdf");
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    // The immutable byte buffer and path stay valid for this synchronous call.
    if !unsafe { malimana_report_pdf(data.as_ptr(), data.len(), name.as_ptr()) } {
        return Err("PDF 조판에 실패했습니다.".into());
    }
    fs::read(path).map_err(|e| e.to_string())
}
#[cfg(not(target_os = "macos"))]
fn pdf(_: &[paper::Row]) -> Result<Vec<u8>, String> {
    Err("PDF 내보내기는 Mac에서 지원합니다.".into())
}
