//! File names are suggestions only. The selected note edition and the
//! caption snapshot have independent version counters.
use super::{notes, DocumentType, ReportOptions, TranscriptStore};
use crate::{history::HistoryError, live::AudioInput};
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

fn short_topic(title: &str) -> String {
    static CONTACT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"@|(?:\d[ .()-]*){8}|(?i:https?://)").unwrap());
    if CONTACT.is_match(title) {
        return "회의".into();
    }
    let title: String = title.nfc().collect();
    let title = title.trim().trim_end_matches("회의록").trim();
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\p{L}\p{N}]+(?:\.[\p{L}\p{N}]+)*").unwrap());
    let mut result = String::new();
    for found in WORD.find_iter(title) {
        let part = found.as_str();
        if result.is_empty() {
            result.extend(part.chars().take(22));
        } else if result.chars().count() + 1 + part.chars().count() <= 22 {
            result.push('-');
            result.push_str(part);
        } else {
            break;
        }
    }
    if result.is_empty() {
        "회의".into()
    } else {
        result
    }
}

fn suffix(revision: i64, options: &ReportOptions, document_type: DocumentType) -> String {
    let mut fields = Vec::new();
    if let Some(v) = options.minutes {
        fields.push(format!(
            "{}_v{v:02}",
            document_type.label().replace(" ", "")
        ));
    }
    if options.original || options.translation {
        let kind = match (options.original, options.translation) {
            (false, true) => "자막번역",
            (true, true) if options.correction.is_some() => "자막교정번역",
            (true, true) if options.refinement.is_some() => "자막정밀번역",
            (true, true) => "자막원문번역",
            _ if options.correction.is_some() => "자막교정",
            _ if options.refinement.is_some() => "자막정밀원문",
            _ => "자막원문",
        };
        fields.push(format!("{kind}_s{revision:02}"));
        if let Some(c) = options.correction {
            fields.push(format!("c{c:02}"));
        }
        if let Some(t) = options.refinement {
            fields.push(format!("t{t:02}"));
        }
        if let Some(input) = options.input {
            fields.push(
                match input {
                    AudioInput::Microphone => "마이크",
                    AudioInput::System => "시스템",
                }
                .into(),
            );
        }
    }
    fields.join("_")
}

// Only read the latest title and date for other records. Never put the
// automatically generated first utterance or the local record ID in a file name.
fn prefix(
    db: &Connection,
    number: i64,
    edition: Option<i64>,
) -> Result<(String, DocumentType), HistoryError> {
    let row = db.query_row(
        "SELECT l.title, l.title_edited, date(l.created_at/1000,'unixepoch','localtime'),
         CASE WHEN l.created_at>0 THEN strftime('%H%M',l.created_at/1000,'unixepoch','localtime') END,
         json_extract(v.data,'$.body.title'),json_extract(v.data,'$.body.date'),
         EXISTS(SELECT 1 FROM library_minutes WHERE number=l.number), json_extract(v.data,'$.body.document_type')
         FROM library_items l LEFT JOIN note_versions v ON v.number=l.number
          AND v.edition=coalesce(?2,(SELECT max(edition) FROM note_versions WHERE number=l.number))
         WHERE l.number=?1 AND live_id IS NOT NULL",
        params![number, edition],
        |row| Ok((
            row.get::<_, String>(0)?, row.get::<_, bool>(1)?, row.get::<_, Option<String>>(2)?,
            row.get::<_, Option<String>>(3)?, row.get::<_, Option<String>>(4)?,
            row.get::<_, Option<String>>(5)?, row.get::<_, bool>(6)?,row.get::<_,Option<String>>(7)?,
        )),
    ).optional()?.ok_or(HistoryError::Conflict)?;
    let (title, edited, recorded, time, subject, date, legacy, kind) = row;
    let kind: DocumentType = serde_json::from_value(serde_json::Value::String(
        kind.unwrap_or_else(|| "meeting".into()),
    ))
    .map_err(|_| HistoryError::Invalid)?;
    if edition.is_some() && subject.is_none() && !(edition == Some(1) && legacy) {
        return Err(HistoryError::Conflict);
    }
    let day = date
        .as_deref()
        .or(recorded.as_deref().filter(|_| time.is_some()))
        .filter(|s| notes::valid_date(s))
        .unwrap_or("날짜미상");
    let topic = export_topic(&title, edited, subject.as_deref());
    if let Some(time) = time.filter(|_| day != "날짜미상") {
        let mut others = db.prepare(
            "SELECT l.title,l.title_edited,json_extract(v.data,'$.body.title')
             FROM library_items l LEFT JOIN note_versions v ON v.number=l.number AND
             v.edition=(SELECT max(edition) FROM note_versions WHERE number=l.number)
             WHERE l.number<>?1 AND live_id IS NOT NULL AND
             coalesce(json_extract(v.data,'$.body.date'),date(l.created_at/1000,'unixepoch','localtime'))=?2")?;
        let mut rows = others.query(params![number, day])?;
        while let Some(row) = rows.next()? {
            let other = export_topic(
                &row.get::<_, String>(0)?,
                row.get(1)?,
                row.get::<_, Option<String>>(2)?.as_deref(),
            );
            if other.to_lowercase() == topic.to_lowercase() {
                return Ok((format!("{day}_{time}_{topic}"), kind));
            }
        }
    }
    Ok((format!("{day}_{topic}"), kind))
}

fn export_topic(title: &str, edited: bool, note: Option<&str>) -> String {
    // An earlier note may still contain the old auto-title after a rename.
    if edited {
        return short_topic(title);
    }
    short_topic(note.filter(|s| *s != title).unwrap_or("회의"))
}

impl TranscriptStore {
    pub fn export_stem(
        &self,
        number: i64,
        revision: i64,
        options: &ReportOptions,
    ) -> Result<String, HistoryError> {
        if (!options.original && !options.translation && options.minutes.is_none())
            || (options.correction.is_some() && options.refinement.is_some())
            || [options.correction, options.refinement, options.minutes]
                .into_iter()
                .flatten()
                .any(|v| v < 1)
        {
            return Err(HistoryError::Invalid);
        }
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        notes::check_revision(&tx, number, revision)?;
        let (name, kind) = prefix(&tx, number, options.minutes)?;
        Ok(format!("{name}_{}", suffix(revision, options, kind)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_versions_and_input_scope() {
        let mut opts = ReportOptions {
            original: false,
            translation: false,
            minutes: Some(1),
            refinement: None,
            correction: None,
            input: Some(AudioInput::System),
        };
        assert_eq!(suffix(5, &opts, DocumentType::Meeting), "회의록_v01");
        opts.original = true;
        opts.correction = Some(28);
        assert_eq!(
            suffix(5, &opts, DocumentType::Meeting),
            "회의록_v01_자막교정_s05_c28_시스템"
        );
        opts.input = None;
        opts.minutes = None;
        opts.correction = None;
        assert_eq!(suffix(5, &opts, DocumentType::Meeting), "자막원문_s05");
        opts.original = false;
        opts.translation = true;
        assert_eq!(suffix(5, &opts, DocumentType::Meeting), "자막번역_s05");
        opts.refinement = Some(2);
        assert_eq!(suffix(5, &opts, DocumentType::Meeting), "자막번역_s05_t02");
        opts.original = true;
        opts.input = Some(AudioInput::Microphone);
        assert_eq!(
            suffix(104, &opts, DocumentType::Meeting),
            "자막정밀번역_s104_t02_마이크"
        );
    }
    #[test]
    fn safe_short_topic_avoids_first_utterance_and_contacts() {
        assert_eq!(export_topic("김민지님 반갑습니다", false, None), "회의");
        assert_eq!(export_topic("첫 문장", false, Some("첫 문장")), "회의");
        assert_eq!(
            export_topic("API 검토", true, Some("과거 첫 발언입니다")),
            "API-검토"
        );
        assert_eq!(short_topic("고객센터 1588-1234"), "회의");
        assert_eq!(
            short_topic("검색API / 배포검토: 회의록"),
            "검색API-배포검토"
        );
        assert_eq!(short_topic("연락처 010-1234-5678"), "회의");
        assert_eq!(short_topic("개발자@example.org"), "회의");
        assert_eq!(short_topic("검색 API 2.4.1 / 회의록"), "검색-API-2.4.1");
        assert_eq!(short_topic("가/나"), "가-나");
        assert!(short_topic(&"한".repeat(200)).chars().count() <= 22);
    }
}
