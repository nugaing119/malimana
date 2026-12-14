//! On-demand, offline review. Suggestions never update an archived snapshot.
mod compare;
use super::{EditTarget, TranscriptStore};
use crate::{history::HistoryError, live::glossary::LiveGlossary};
use regex::Regex;
use rusqlite::{params, Connection, TransactionBehavior};
use serde::Serialize;
use std::sync::LazyLock;
use tokio::sync::watch;

pub const TECHNICAL_GLOSSARY: &str = include_str!("../../resources/technical-glossary.txt");

#[derive(Serialize)]
pub struct TechnicalLine {
    pub sequence: u64,
    pub edited: Option<String>,
    pub suggestion: Option<String>,
    pub tokens: Vec<String>,
    pub warnings: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_tokens: Option<Vec<String>>,
}
#[derive(Serialize)]
pub struct TechnicalReview {
    pub comparisons: Vec<compare::Comparison>,
    pub checked: Vec<u64>,
    pub lines: Vec<TechnicalLine>,
}

// Detect quantities without case folding, scaling, rounding or joining
// identifiers. 32B, 32b and 32GB remain distinct, as do v2.4.1 and v2.4.10.
fn tokens(s: &str) -> Vec<String> {
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?x)(?:[+−-]?\d+(?:,\d{3})*(?:\.\d+)?[\x20\t]*(?:[KMGT]i?[Bb](?:/s)?|ms|mm|m[Ll]|[µu]s|[Bb]|밀리초|(?:킬로|메가|기가|테라)(?:바이트|비트)?|초|분|%|퍼센트|개월|건|개|명|대|(?:천만|백만|십만|억|만|천|백|조)?[\x20\t]*(?:원|달러))",
        r"|[$₩€£¥][\x20\t]*[+−-]?\d+(?:,\d{3})*(?:\.\d+)?",
        r"|[vV]?\d+(?:\.\d+){1,5}(?:[-+][A-Za-z0-9][A-Za-z0-9.-]*)?",
        r"|[+−-]?\d+(?:,\d{3})*)"
    )).unwrap()
    });
    TOKEN
        .find_iter(s)
        .filter(|m| {
            let ascii = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let head = &s[..m.start()];
            let cut_number = head
                .strip_suffix(['.', ','])
                .is_some_and(|prev| prev.ends_with(|c: char| c.is_ascii_digit()));
            !cut_number && !head.ends_with(ascii) && !s[m.end()..].starts_with(ascii)
        })
        .map(|m| {
            let end = if m.as_str().ends_with("mm") {
                split_seconds(s, m.end()).unwrap_or(m.end())
            } else {
                m.end()
            };
            s[m.start()..end].to_owned()
        })
        .collect()
}

// "320mm 초였습니다" is a common segmentation error. Do not consume
// the first syllable of "초과" or "초기" as a seconds unit.
fn split_seconds(s: &str, end: usize) -> Option<usize> {
    let tail = s[end..]
        .trim_start_matches([' ', '\t'])
        .strip_prefix('초')?;
    if tail.starts_with(|c: char| c.is_alphanumeric())
        && ![
            "입", "였", "이", "가", "를", "로", "에", "다", "와", "는", "고", "도", "만", "라",
        ]
        .iter()
        .any(|v| tail.starts_with(v))
    {
        return None;
    }
    Some(s.len() - tail.len())
}

// Offer the spelling as an editable candidate, only when the unit is
// directly attached to an explicit latency reading. Never convert volume.
fn latency_candidate(text: &str, warnings: &mut Vec<&'static str>) -> Option<String> {
    static DELAY_UNIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?:응답\s*시간|지연(?:\s*시간)?|레이턴시|(?i:\b(?:latency|response[ \t]+time)))",
            r"(?:은|는|이|가|[ \t]+(?i:is|was))?",
            r"[ \t]*[:=]?[ \t]*[+−-]?\d+(?:,\d{3})*(?:\.\d+)?[ \t]*(m[Ll]|mm)"
        ))
        .unwrap()
    });
    let mut result = String::new();
    let mut last = 0;
    for capture in DELAY_UNIT.captures_iter(text) {
        let unit = capture.get(1)?;
        let end = if unit.as_str() == "mm" {
            split_seconds(text, unit.end()).unwrap_or(unit.end())
        } else {
            unit.end()
        };
        let tail = &text[end..];
        let rest = tail.trim_start();
        if rest.starts_with(['/', '²', '³', '_', '^'])
            || tail.starts_with(|c: char| c.is_ascii_alphanumeric())
        {
            continue;
        }
        // A physical noun following the value (e.g. "320mm 케이블") is
        // not a latency reading. Only accept known grammatical continuations.
        if rest.starts_with(|c: char| c.is_alphanumeric())
            && ![
                "입", "였", "이", "가", "를", "로", "에", "다", "와", "는", "고", "도", "만", "라",
                "정도", "미만", "초과", "내외", "and ", "or ",
            ]
            .iter()
            .any(|v| rest.starts_with(v))
        {
            continue;
        }
        let notice = if unit.as_str() == "mm" {
            "응답 또는 지연 시간에 길이 단위(mm)가 쓰였습니다. 밀리초(ms)가 맞는지 대조하세요."
        } else {
            "응답 또는 지연 시간에 부피 단위(mL)가 쓰였습니다. 밀리초(ms)가 맞는지 대조하세요."
        };
        if !warnings.contains(&notice) {
            warnings.push(notice);
        }
        result.push_str(&text[last..unit.start()]);
        result.push_str("ms");
        last = end;
    }
    if last == 0 {
        return None;
    }
    result.push_str(&text[last..]);
    Some(result)
}

// Ambiguity is a prompt to check the recording, never a unit conversion.
// Review runs on demand after capture and does not start an inference worker.
fn warnings(text: &str, values: &[String], changed: bool) -> Vec<&'static str> {
    static MEMORY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)메모리|맥북|램|맥\s*스튜디오|[v]?ram\b|gpu\b|서버").unwrap()
    });
    let mut out = Vec::new();
    if changed {
        out.push("원문과 교정본의 숫자·단위 또는 버전 표기가 다릅니다.");
    }
    if values.iter().any(|t| {
        ["기가", "메가", "테라", "킬로"]
            .iter()
            .any(|v| t.ends_with(v))
    }) {
        out.push("축약한 단위입니다. 바이트·비트 등 정확한 단위를 확인하세요.");
    }
    if MEMORY.is_match(text) && values.iter().any(|t| t.ends_with("개")) {
        out.push("장비 수량과 메모리 용량을 구분해 확인하세요.");
    }
    if crate::live::mentions_money(text) {
        out.push("금액과 통화가 실제 발언과 일치하는지 확인하세요.");
    }
    out
}

pub(super) fn migrate(db: &Connection) -> Result<(), HistoryError> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS reviewed_captions(
        number INTEGER NOT NULL REFERENCES library_items(number) ON DELETE CASCADE,
        sequence INTEGER NOT NULL,PRIMARY KEY(number,sequence)) WITHOUT ROWID;
        CREATE TRIGGER IF NOT EXISTS invalidate_review_after_edit AFTER INSERT ON caption_edits
        BEGIN DELETE FROM reviewed_captions WHERE number=NEW.number AND sequence=NEW.sequence;END;
        CREATE TRIGGER IF NOT EXISTS invalidate_review_on_replacement AFTER UPDATE OF live_snapshot ON library_items
        WHEN OLD.live_snapshot IS NOT NEW.live_snapshot
        BEGIN DELETE FROM reviewed_captions WHERE number=NEW.number;END;")?;
    Ok(())
}
pub(super) fn checks(db: &Connection, n: i64) -> Result<Vec<u64>, HistoryError> {
    let mut query =
        db.prepare("SELECT sequence FROM reviewed_captions WHERE number=?1 ORDER BY sequence")?;
    let rows = query
        .query_map([n], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}
pub(super) fn mark(db: &Connection, n: i64, seq: u64, checked: bool) -> Result<(), HistoryError> {
    let sql = if checked {
        "INSERT OR IGNORE INTO reviewed_captions(number,sequence) VALUES(?1,?2)"
    } else {
        "DELETE FROM reviewed_captions WHERE number=?1 AND sequence=?2"
    };
    db.execute(sql, params![n, seq])?;
    Ok(())
}
impl TranscriptStore {
    pub fn check_technical_line(
        &self,
        target: EditTarget,
        sequence: u64,
        checked: bool,
    ) -> Result<(), HistoryError> {
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        super::edits::check_target(&tx, target)?;
        let valid: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM library_items l,json_each(l.live_snapshot,'$.captions') c
             WHERE l.number=?1 AND json_extract(l.live_snapshot,'$.finished_at') IS NOT NULL
             AND json_extract(c.value,'$.sequence')=?2)",
            params![target.number, sequence],
            |r| r.get(0),
        )?;
        if !valid {
            return Err(HistoryError::Conflict);
        }
        mark(&tx, target.number, sequence, checked)?;
        tx.commit()?;
        Ok(())
    }

    pub fn technical_review(
        &self,
        target: EditTarget,
        stop: &watch::Receiver<bool>,
    ) -> Result<TechnicalReview, String> {
        let session = self
            .live_library_snapshot(target.number, Some(target.revision))
            .map_err(|e| e.to_string())?
            .session;
        if session.summary.finished_at.is_none() {
            return Err("먼저 자막을 종료하고 보관함을 갱신하세요.".into());
        }
        let changed = self
            .caption_edits(target.number, target.revision)
            .map_err(|e| e.to_string())?;
        if changed.version != target.base {
            return Err(HistoryError::Conflict.to_string());
        }
        let mut edits: std::collections::HashMap<_, _> = changed
            .rows
            .into_iter()
            .filter_map(|e| e.text.map(|text| (e.sequence, text)))
            .collect();
        let language = session.direction().source_language();
        let glossary = LiveGlossary::parse(TECHNICAL_GLOSSARY)?;
        // No ambiguous forms in the live ASR prompt. These spellings are
        // suggestions only and require a human to accept them.
        let uncertain = LiveGlossary::parse(
            "DGX Spark | DGX Spark | DJX파크, DJX 파크, DJX 스파크, 디제이엑스 스파크",
        )?;
        let mut index = compare::Index::default();
        let mut lines = Vec::new();
        for row in session.captions {
            if *stop.borrow() {
                return Err("검수를 중단했습니다.".into());
            }
            let edited = edits.remove(&row.sequence);
            let text = edited.as_deref().unwrap_or(&row.original);
            index.observe(row.sequence, row.end_ms, text);
            let candidate = glossary.apply(text, language, None).0;
            let candidate = uncertain.apply(&candidate, language, None).0;
            let original_tokens = edited.as_ref().map(|_| tokens(&row.original));
            let tokens = tokens(text);
            let original_tokens = original_tokens.filter(|numbers| *numbers != tokens);
            let mut warnings = warnings(text, &tokens, original_tokens.is_some());
            let fixed = latency_candidate(&candidate, &mut warnings);
            let candidate = fixed.unwrap_or(candidate);
            if tokens
                .iter()
                .any(|t| t.contains("mm") && t.ends_with('초') && candidate.contains(t))
            {
                warnings.push("mm와 초가 이어집니다. 길이와 시간 중 어떤 단위인지 확인하세요.");
            }
            let suggestion = (candidate != text).then_some(candidate);
            if edited.is_some()
                || suggestion.is_some()
                || !tokens.is_empty()
                || !warnings.is_empty()
            {
                lines.push(TechnicalLine {
                    sequence: row.sequence,
                    edited,
                    suggestion,
                    tokens,
                    original_tokens,
                    warnings,
                });
            }
        }
        let mut db = self.conn().map_err(|e| e.to_string())?;
        let tx = db.transaction().map_err(|_| "검수 상태 읽기 실패")?;
        super::edits::check_target(&tx, target).map_err(|e| e.to_string())?;
        let checked = checks(&tx, target.number).map_err(|e| e.to_string())?;
        Ok(TechnicalReview {
            lines,
            checked,
            comparisons: index.pairs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{latency_candidate, tokens};

    #[test]
    fn mixed_latency_units_keep_particles_and_skip_actual_volumes() {
        assert_eq!(
            latency_candidate(
                "물 15mL, latency는 320mL, Response time은 40mL였습니다.",
                &mut vec![]
            )
            .as_deref(),
            Some("물 15mL, latency는 320ms, Response time은 40ms였습니다.")
        );
        assert_eq!(
            latency_candidate(
                "Latency is 20mL/s. 지연 시간은 5mL이고 LATENCY was 2.5 mL.",
                &mut vec![]
            )
            .as_deref(),
            Some("Latency is 20mL/s. 지연 시간은 5ms이고 LATENCY was 2.5 ms.")
        );
    }

    #[test]
    fn technical_values_keep_spaces_and_plain_counts() {
        assert_eq!(
            tokens("맥북 128 개, 64 기가, 320 ms, 300만 원, ₩500, 동시 접속자 200"),
            ["128 개", "64 기가", "320 ms", "300만 원", "₩500", "200"]
        );
    }
    #[test]
    fn technical_values_keep_signs_separators_and_case() {
        assert_eq!(
            tokens("메모리 1,024GB 지연 -12ms 편차 +0.5ms, v2.4.10-rc1 32B 32b 10Gb 10GB"),
            [
                "1,024GB",
                "-12ms",
                "+0.5ms",
                "v2.4.10-rc1",
                "32B",
                "32b",
                "10Gb",
                "10GB"
            ]
        );
        assert!(tokens("part512GB a32B_tail").is_empty());
    }
}
