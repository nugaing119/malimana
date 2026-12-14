//! Only suggest a change already made in this meeting. Count distinct current
//! captions, not the number of times a user saved, translated or restored one.
use super::{edits, notes, EditTarget, TranscriptStore};
use crate::{history::HistoryError, live::SavedSession};
use rusqlite::params;
use serde::Serialize;
use std::collections::HashMap;
use tokio::sync::watch;

#[derive(Debug, Serialize)]
pub struct TermSuggestion {
    sequence: u64,
    phrase: String,
    replacement: String,
    count: usize,
}

fn change(before: &str, after: &str, korean: bool) -> Option<(String, String)> {
    let a: Vec<_> = before.split_whitespace().collect();
    let b: Vec<_> = after.split_whitespace().collect();
    let start = a.iter().zip(&b).take_while(|(lhs, rhs)| lhs == rhs).count();
    let end = a[start..]
        .iter()
        .rev()
        .zip(b[start..].iter().rev())
        .take_while(|(lhs, rhs)| lhs == rhs)
        .count();
    let middle = |words: &[&str]| {
        words[start..words.len() - end]
            .join(" ")
            .trim_matches(['.', ',', '?', '!', '。', '“', '”', '"', '\''])
            .to_owned()
    };
    if a.len() - start - end > 4 || b.len() - start - end > 4 {
        return None;
    }
    let mut old = middle(&a);
    let mut new = middle(&b);
    if korean {
        // A correction can change the final consonant and therefore the particle.
        for group in [
            &["에서"][..],
            &["에게"],
            &["으로", "로"],
            &["까지"],
            &["부터"],
            &["이", "가"],
            &["은", "는"],
            &["을", "를"],
            &["의"],
            &["에"],
            &["도"],
            &["와", "과"],
        ] {
            let left = group.iter().find_map(|part| old.strip_suffix(part));
            let right = group.iter().find_map(|part| new.strip_suffix(part));
            if let (Some(x), Some(y)) = (left, right) {
                if x.chars().count() >= 2 && y.chars().count() >= 2 {
                    old = x.into();
                    new = y.into();
                }
                break;
            }
        }
    }
    let valid = |v: &str| {
        (2..=48).contains(&v.chars().count())
            && v.chars().any(char::is_alphabetic)
            && v.chars()
                .all(|ch| ch.is_alphanumeric() || " .-+#".contains(ch))
    };
    if !valid(&old)
        || !valid(&new)
        || old.eq_ignore_ascii_case(&new)
        || !before.contains(&old)
        || !old
            .chars()
            .filter(char::is_ascii_digit)
            .eq(new.chars().filter(char::is_ascii_digit))
    {
        return None;
    }
    Some((old, new))
}

impl TranscriptStore {
    pub fn term_suggestions(
        &self,
        target: EditTarget,
        stop: &watch::Receiver<bool>,
    ) -> Result<Vec<TermSuggestion>, HistoryError> {
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        notes::check_revision(&tx, target.number, target.revision)?;
        if edits::head(&tx, target.number)? != target.base || *stop.borrow() {
            return Err(HistoryError::Conflict);
        }
        if target.base == 0 {
            return Ok(vec![]);
        }
        let mut stmt = tx.prepare(
            "SELECT DISTINCT number FROM caption_edits WHERE number<>?1 ORDER BY number",
        )?;
        let numbers = stmt.query_map([target.number], |row| row.get::<_, i64>(0))?;
        let mut candidates: HashMap<String, TermSuggestion> = HashMap::new();
        let mut conflicts = std::collections::HashSet::new();
        let mut language = None;
        for number in std::iter::once(Ok(target.number)).chain(numbers) {
            if *stop.borrow() {
                return Err(HistoryError::Conflict);
            }
            let number = number?;
            let current = number == target.number;
            if !current && candidates.is_empty() {
                break;
            }
            let corrections: HashMap<_, _> = edits::latest_edits(&tx, number)?
                .into_iter()
                .filter_map(|row| row.text.map(|text| (row.sequence, text)))
                .collect();
            if corrections.is_empty() {
                continue;
            }
            let raw: String = tx.query_row(
                "SELECT live_snapshot FROM library_items WHERE number=?1",
                params![number],
                |r| r.get(0),
            )?;
            let session: SavedSession =
                serde_json::from_str(&raw).map_err(|_| HistoryError::Invalid)?;
            if session.summary.finished_at.is_none() {
                continue;
            }
            let from = session.direction().source_language();
            if *language.get_or_insert(from) != from {
                continue;
            }
            for row in session.captions {
                if *stop.borrow() {
                    return Err(HistoryError::Conflict);
                }
                let Some(text) = corrections.get(&row.sequence) else {
                    continue;
                };
                let Some((phrase, replacement)) = change(&row.original, text, from == "ko") else {
                    continue;
                };
                let key = phrase.to_lowercase();
                if current {
                    candidates
                        .entry(key.clone())
                        .or_insert_with(|| TermSuggestion {
                            sequence: row.sequence,
                            phrase,
                            replacement: replacement.clone(),
                            count: 0,
                        });
                }
                if let Some(existing) = candidates.get_mut(&key) {
                    if !existing.replacement.eq_ignore_ascii_case(&replacement) {
                        // Conflicting spellings are unsafe to suggest.
                        conflicts.insert(key);
                    } else {
                        existing.count += 1;
                    }
                }
            }
        }
        candidates.retain(|key, suggestion| suggestion.count >= 2 && !conflicts.contains(key));
        let mut out: Vec<_> = candidates.into_values().collect();
        out.sort_by_key(|s| (std::cmp::Reverse(s.count), s.sequence));
        out.truncate(10);
        Ok(out)
    }
}
