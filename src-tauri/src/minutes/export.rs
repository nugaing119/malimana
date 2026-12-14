use super::{review::ReviewItem, Kind, Pass};
use crate::{history::HistoryError, transcript_store::StoredMinutes};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    fs::{self, File},
    io::Write as _,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Markdown,
    Text,
    Json,
}
impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Text => "txt",
            Self::Json => "json",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown",
            Self::Text => "TXT",
            Self::Json => "JSON",
        }
    }
}
fn clock(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3600000,
        (ms / 60000) % 60,
        (ms / 1000) % 60,
        ms % 1000
    )
}
pub(crate) fn literal(raw: &str, markdown: bool) -> String {
    let text = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\n' => out.push_str(if markdown { "  \n    " } else { "\n    " }),
            '<' if markdown => out.push_str("&lt;"),
            '>' if markdown => out.push_str("&gt;"),
            '&' if markdown => out.push_str("&amp;"),
            c if markdown && "\\`*_[]!#|~+-=".contains(c) => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

impl StoredMinutes {
    pub fn export_name(&self, format: ExportFormat) -> String {
        let name = Path::new(&self.source_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("회의");
        let name: String = name
            .chars()
            .map(|c| {
                if c.is_control() || "/\\:*?\"<>|".contains(c) {
                    '_'
                } else {
                    c
                }
            })
            .take(70)
            .collect();
        format!(
            "{}-회의록-{}-v{}.{}",
            name,
            self.state.label(),
            self.edition.edition,
            format.extension()
        )
    }
    pub fn export(&self, format: ExportFormat) -> Result<String, HistoryError> {
        let mut cited = HashSet::new();
        for i in &self.items {
            cited.insert(i.segment_id.as_str());
            if let Some(f) = &i.support {
                cited.insert(f.segment_id.as_str());
            }
            for f in [&i.owner, &i.due].into_iter().flatten() {
                if let Some(id) = &f.segment_id {
                    cited.insert(id.as_str());
                }
            }
        }
        let quotes: Vec<_> = self
            .evidence
            .iter()
            .filter(|e| cited.contains(e.segment_id.as_str()))
            .collect();
        let all: HashMap<_, _> = self
            .evidence
            .iter()
            .map(|e| (e.segment_id.as_str(), e))
            .collect();
        let mut gaps = Vec::new();
        for m in &self.draft.missed {
            let start = all
                .get(m.first.as_str())
                .ok_or(HistoryError::Invalid)?
                .start_ms;
            let end = all
                .get(m.last.as_str())
                .ok_or(HistoryError::Invalid)?
                .end_ms;
            gaps.push((m, start, end));
        }
        if matches!(format, ExportFormat::Json) {
            let missing:Vec<_>=gaps.iter().map(|(m,start,end)|json!({"first":m.first,"last":m.last,"start_ms":start,"end_ms":end,"pass":m.pass,"reason":m.reason})).collect();
            let doc = json!({"schema_version":1,"source_name":self.source_name,"transcript_id":self.transcript_id,
                "transcript_revision":self.edition.revision,"edition":self.edition.edition,"created_at":self.edition.created_at,"state":self.state,
                "original_edition":self.original_edition,"parent_edition":self.parent_edition,"latest_transcript_revision":self.latest_transcript_revision,"excluded_ids":self.excluded_ids,"text_sources":self.text_sources,"edited_fields":self.edited_fields,"items":self.items,
                "evidence":quotes,"missed":missing,"generation":{"model":self.draft.model,"model_sha256":self.draft.model_sha256,
                "prompt_sha256":self.draft.prompt_sha256,"runtime_version":self.draft.runtime_version}});
            return serde_json::to_string_pretty(&doc)
                .map(|mut s| {
                    s.push('\n');
                    s
                })
                .map_err(|_| HistoryError::Invalid);
        }
        let md = matches!(format, ExportFormat::Markdown);
        let escape = |s: &str| literal(s, md);
        let numbers: HashMap<_, _> = quotes
            .iter()
            .enumerate()
            .map(|(i, e)| (e.segment_id.as_str(), i + 1))
            .collect();
        let reference = |id: &str, label: &str| -> Result<String, HistoryError> {
            let n = numbers.get(id).ok_or(HistoryError::Invalid)?;
            Ok(if md {
                format!("[{label} {n}](#e{n})")
            } else {
                format!("[{label} {n}]")
            })
        };
        let lookup: HashMap<_, _> = self.items.iter().map(|i| (i.id.as_str(), i)).collect();
        let changed: HashSet<_> = self
            .items
            .iter()
            .filter_map(|i| i.replaces.as_deref())
            .collect();

        let header = if md { "## " } else { "" };
        let mut out = format!(
            "{}회의록 {} · {}\n\n버전 {} · 전사 저장본 {}\n전사 ID · {}\n",
            if md { "# " } else { "" },
            self.state.label(),
            escape(&self.source_name),
            self.edition.edition,
            self.edition.revision,
            escape(&self.transcript_id)
        );
        if let Some(base) = self.parent_edition {
            writeln!(
                out,
                "편집 기준 · 버전 {base} (원본 초안 {})",
                self.original_edition
            )
            .unwrap();
        }
        if self.latest_transcript_revision != self.edition.revision {
            writeln!(
                out,
                "근거 확인 필요 · 현재 전사 저장본 {}, 인용한 저장본 {}",
                self.latest_transcript_revision, self.edition.revision
            )
            .unwrap();
        }
        if !self.excluded_ids.is_empty() {
            writeln!(
                out,
                "원본 초안에서 제외한 항목 · {}개 ({})",
                self.excluded_ids.len(),
                self.excluded_ids.join(", ")
            )
            .unwrap();
        }
        for (m, start, end) in gaps {
            writeln!(
                out,
                "미처리 · {}–{} · {} · {}",
                clock(start),
                clock(end),
                if m.pass == Pass::Actions {
                    "후속 업무"
                } else {
                    "결정·주요 발언·미결 사항"
                },
                escape(&m.reason)
            )
            .unwrap();
        }
        if self.items.is_empty() {
            out.push_str("\n회의록 항목이 없습니다.\n");
        }
        for (title, kinds) in [
            ("주요 발언", &[Kind::Summary][..]),
            ("결정·변경 기록", &[Kind::Decision, Kind::Change][..]),
            ("후속 업무", &[Kind::Action][..]),
            ("미결 사항", &[Kind::Open][..]),
        ] {
            let mut group = self
                .items
                .iter()
                .filter(|i| kinds.contains(&i.kind))
                .peekable();
            if group.peek().is_none() {
                continue;
            }
            writeln!(out, "\n{header}{title}\n").unwrap();
            for i in group {
                let label = if i.kind == Kind::Change {
                    if i.replaces.is_some() {
                        "변경·철회 · "
                    } else {
                        "변경·철회 (대상 확인 필요) · "
                    }
                } else if changed.contains(i.id.as_str()) {
                    "후속 변경 있음 · "
                } else {
                    ""
                };
                writeln!(
                    out,
                    "- {label}{}{} {}",
                    if self.edited_fields.contains_key(&i.id) {
                        "[사용자 편집] "
                    } else {
                        ""
                    },
                    escape(&i.text),
                    reference(
                        &i.segment_id,
                        if self.text_sources.get(&i.id) == Some(&"quote") {
                            "근거"
                        } else {
                            "관련 발언"
                        }
                    )?
                )
                .unwrap();
                if let Some(s) = &i.support {
                    writeln!(
                        out,
                        "  - 함께 인용한 발언 · {} {}",
                        escape(&s.text),
                        reference(&s.segment_id, "근거")?
                    )
                    .unwrap();
                }
                if i.kind == Kind::Action {
                    for (key, title, f) in [("owner", "담당자", &i.owner), ("due", "기한", &i.due)]
                    {
                        let mark = if f.is_some()
                            && self
                                .edited_fields
                                .get(&i.id)
                                .is_some_and(|v| v.contains(&key))
                        {
                            if f.as_ref().is_some_and(|v| v.segment_id.is_some()) {
                                " (인용 편집)"
                            } else {
                                " (직접 입력)"
                            }
                        } else {
                            ""
                        };
                        let value = match f {
                            Some(f) => match &f.segment_id {
                                Some(id) => {
                                    format!("{} {}", escape(&f.text), reference(id, "근거")?)
                                }
                                None => escape(&f.text),
                            },
                            None => "미정".into(),
                        };
                        writeln!(out, "  - {title}{mark} · {value}").unwrap();
                    }
                }
                if let Some(target) = &i.replaces {
                    let previous: &ReviewItem =
                        lookup.get(target.as_str()).ok_or(HistoryError::Invalid)?;
                    writeln!(
                        out,
                        "  - 이전 항목 · {} {}",
                        escape(&previous.text),
                        reference(&previous.segment_id, "이전 발언")?
                    )
                    .unwrap();
                }
            }
        }
        if !quotes.is_empty() {
            writeln!(out, "\n{header}근거 발언\n").unwrap();
        }
        for (i, e) in quotes.into_iter().enumerate() {
            let n = i + 1;
            if md {
                writeln!(out, "<a id=\"e{n}\"></a>").unwrap();
            }
            writeln!(
                out,
                "[근거 {n}] {}–{} · {} · {}\n    {}\n",
                clock(e.start_ms),
                clock(e.end_ms),
                escape(e.speaker.as_deref().unwrap_or("화자 미지정")),
                escape(&e.segment_id),
                escape(&e.text)
            )
            .unwrap();
        }
        Ok(out)
    }
}

// Capture the choice as soon as the native save panel returns. Existing exports
// may be replaced; a file that appears after a new name was chosen must survive.
pub struct ExportTarget {
    path: PathBuf,
    format: ExportFormat,
    prior: Option<(File, crate::translation::FileIdentity)>,
}
impl ExportTarget {
    pub fn selected(path: &Path, format: ExportFormat) -> Result<Self, String> {
        Self::with_extension(path, format, format.extension())
    }
    pub fn document(path: &Path, ext: &str) -> Result<Self, String> {
        Self::with_extension(path, ExportFormat::Text, ext)
    }
    fn with_extension(path: &Path, format: ExportFormat, ext: &str) -> Result<Self, String> {
        if !path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case(ext))
        {
            return Err(format!("파일 이름에 .{} 확장자를 사용해 주세요.", ext));
        }
        let prior = match fs::symlink_metadata(path) {
            Ok(m) if m.is_file() && !m.permissions().readonly() => {
                let mut access = fs::OpenOptions::new();
                access.read(true).write(true);
                #[cfg(target_os = "macos")]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    access.custom_flags(libc::O_NOFOLLOW);
                }
                let file = access
                    .open(path)
                    .map_err(|_| "기존 파일을 덮어쓸 권한이 없습니다.")?;
                let identity = crate::translation::FileIdentity::from(&m);
                if file
                    .metadata()
                    .ok()
                    .as_ref()
                    .map(crate::translation::FileIdentity::from)
                    .as_ref()
                    != Some(&identity)
                {
                    return Err("저장할 파일이 변경됐습니다. 다시 선택해 주세요.".into());
                }
                Some((file, identity))
            }
            Ok(_) => return Err("쓰기 가능한 일반 파일을 선택해 주세요.".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err("저장할 파일을 확인할 수 없습니다.".into()),
        };
        Ok(Self {
            path: path.to_owned(),
            format,
            prior,
        })
    }
    pub fn write(self, record: &StoredMinutes) -> Result<(), String> {
        let bytes = record.export(self.format).map_err(|e| e.to_string())?;
        self.write_bytes(bytes.as_bytes())
    }
    pub fn write_bytes(self, bytes: &[u8]) -> Result<(), String> {
        let parent = self.path.parent().ok_or("저장할 폴더를 찾지 못했습니다.")?;
        let write = || -> std::io::Result<()> {
            let mut temp = tempfile::Builder::new()
                .prefix(".malimana-export-")
                .tempfile_in(parent)?;
            temp.write_all(bytes)?;
            if let Some((old, identity)) = &self.prior {
                temp.as_file()
                    .set_permissions(old.metadata()?.permissions())?;
                #[cfg(target_os = "macos")]
                {
                    use std::os::fd::AsRawFd;
                    // Both descriptors are live regular files. Copy ACLs and extended
                    // attributes (including Finder tags), never the old data fork.
                    let copied = unsafe {
                        libc::fcopyfile(
                            old.as_raw_fd(),
                            temp.as_file().as_raw_fd(),
                            std::ptr::null_mut(),
                            libc::COPYFILE_ACL | libc::COPYFILE_XATTR,
                        )
                    };
                    if copied != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    // Export bytes are always UTF-8. An inherited encoding hint
                    // could make a text editor decode them using the old encoding.
                    let removed = unsafe {
                        libc::fremovexattr(
                            temp.as_file().as_raw_fd(),
                            c"com.apple.TextEncoding".as_ptr(),
                            0,
                        )
                    };
                    if removed != 0 {
                        let error = std::io::Error::last_os_error();
                        if error.raw_os_error() != Some(libc::ENOATTR) {
                            return Err(error);
                        }
                    }
                }
                temp.as_file().sync_all()?;
                let current = fs::symlink_metadata(&self.path)?;
                if !current.is_file()
                    || crate::translation::FileIdentity::from(&current) != *identity
                {
                    return Err(std::io::Error::other("destination changed"));
                }
                temp.persist(&self.path)?;
            } else {
                temp.as_file().sync_all()?;
                temp.persist_noclobber(&self.path)?;
            }
            let _ = File::open(parent).and_then(|dir| dir.sync_all());
            Ok(())
        };
        write().map_err(|_| {
            "파일이 변경됐거나 저장할 수 없습니다. 저장 위치를 다시 선택해 주세요.".into()
        })
    }
}
