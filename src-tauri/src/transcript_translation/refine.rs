use super::*;
use crate::{
    live::{glossary::LiveGlossary, SavedSession},
    transcript_store::RefinedLine,
};

// A meeting-wide index for distant definitions. Keep the first few uses
// of each term so the cost of looking up common words stays bounded.
#[derive(Default)]
struct References(std::collections::HashMap<String, Vec<usize>>);

fn keywords(text: &str) -> std::collections::BTreeSet<String> {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter_map(|token| {
            let normalized = [
                "에서는",
                "이라는",
                "라는",
                "에서",
                "은",
                "는",
                "이",
                "가",
                "을",
                "를",
                "의",
                "와",
                "과",
                "도",
            ]
            .into_iter()
            .find_map(|suffix| token.strip_suffix(suffix))
            .unwrap_or(token);
            let technical = normalized.chars().any(|c| c.is_ascii_uppercase());
            if normalized.chars().count() < if technical { 2 } else { 3 }
                || !normalized.chars().any(char::is_alphabetic)
            {
                return None;
            }
            Some(normalized.to_lowercase())
        })
        .take(64)
        .collect()
}

impl References {
    fn add(&mut self, index: usize, text: &str) {
        for keyword in keywords(text) {
            let mentions = self.0.entry(keyword).or_default();
            if mentions.len() < 8 {
                mentions.push(index);
            }
        }
    }

    fn related(&self, lines: &[String], start: usize) -> Vec<usize> {
        let mut scores = BTreeMap::new();
        let terms: std::collections::BTreeSet<_> =
            lines.iter().flat_map(|line| keywords(line)).collect();
        for term in terms {
            let Some(occurrences) = self.0.get(&term) else {
                continue;
            };
            for &i in occurrences {
                if i + 2 < start {
                    *scores.entry(i).or_insert(0usize) += 16 / occurrences.len();
                }
            }
        }
        let mut matches: Vec<_> = scores.into_iter().collect();
        matches.sort_by_key(|&(index, weight)| (std::cmp::Reverse(weight), index));
        matches
            .into_iter()
            .take(2)
            .map(|(index, _)| index)
            .collect()
    }
}

pub(crate) async fn refine_saved(
    core: &AppCore,
    session: &SavedSession,
    glossary: &LiveGlossary,
    selected: Option<&std::collections::HashSet<u64>>,
    mut cancel: watch::Receiver<bool>,
    progress: impl Fn(usize, usize),
) -> Result<(String, Vec<RefinedLine>), String> {
    let from = session.direction().source_language();
    let (direction, to) = if from == "ko" {
        (Direction::KoreanToEnglish, "en")
    } else {
        (Direction::EnglishToKorean, "ko")
    };
    let mut translator = BatchTranslator {
        core,
        direction,
        pin: None,
        reference: None,
        closing: core.closing(),
        cancel: &mut cancel,
    };
    let rows = &session.captions;
    let total = selected.map_or(rows.len(), |ids| ids.len());
    let mut output = Vec::with_capacity(total);
    let mut references = References::default();
    let mut start = 0;
    let wanted = |i: usize| selected.is_none_or(|ids| ids.contains(&rows[i].sequence));
    progress(0, total);
    while start < rows.len() {
        if *translator.cancel.borrow() {
            return Err("정밀 번역이 중단됐습니다.".into());
        }
        if !wanted(start) {
            start += 1;
            continue;
        }
        let mut end = start;
        let mut size = 0;
        let mut terms = BTreeMap::new();
        let mut originals = Vec::new();
        while end < rows.len() && end - start < BATCH_ROWS && wanted(end) {
            let (text, matches) = glossary.apply(&rows[end].original, from, None);
            let len = text.chars().count();
            if end > start && size + len > BATCH_CHARS {
                break;
            }
            for term in matches {
                terms.insert(term.form(from), term.form(to));
            }
            originals.push(text);
            size += len;
            end += 1;
        }
        // Keep only bounded adjacent context. References are never target rows.
        let nearby = |range: std::ops::Range<usize>| {
            rows[range]
                .iter()
                .map(|row| row.original.chars().take(200).collect::<String>())
                .collect::<Vec<_>>()
        };
        let related: Vec<_> = references
            .related(&originals, start)
            .into_iter()
            .map(|i| rows[i].original.chars().take(200).collect::<String>())
            .collect();
        translator.reference = Some(json!({"before":nearby(start.saturating_sub(2)..start),
            "after":nearby(end..(end+2).min(rows.len())),"earlier_mentions":related,"terms":terms}));
        for (index, line) in originals.iter().enumerate() {
            references.add(start + index, line);
        }
        let source: Vec<_> = originals
            .iter()
            .enumerate()
            .map(|(offset, line)| {
                let i = start + offset;
                SourceQuantities::with_recent(
                    line,
                    direction,
                    rows[i.saturating_sub(2)..i]
                        .iter()
                        .map(|r| r.original.as_str()),
                )
            })
            .collect();
        let mut pending = VecDeque::from([0..source.len()]);
        while let Some(range) = pending.pop_front() {
            let result = if size > BATCH_CHARS {
                translator.long_line(&source[0]).await
            } else {
                translator.translate(&source[range.clone()]).await
            };
            let translations = match result {
                Ok(CheckedBatch {
                    interruption: Some(error),
                    ..
                }) => return Err(translation_failure(error)),
                Ok(batch) => batch.translations,
                Err(StructuredFailure::Truncated) if range.len() > 1 => {
                    let mid = range.start + range.len() / 2;
                    pending.push_front(mid..range.end);
                    pending.push_front(range.start..mid);
                    continue;
                }
                Err(StructuredFailure::Truncated) => vec![None],
                Err(error) => return Err(translation_failure(error)),
            };
            for (offset, value) in range.zip(translations) {
                let row = &rows[start + offset];
                let line = &originals[offset];
                let (translation, warning) = match value {
                    Some(value) => {
                        let (checked, warning) = glossary.verify_refinement(line, &value, from, to);
                        (Some(checked), warning)
                    }
                    None => (None, Some("수량 또는 응답 형식 확인 필요".to_string())),
                };
                output.push(RefinedLine {
                    sequence: row.sequence,
                    corrected: (line != &row.original).then(|| line.clone()),
                    translation,
                    warning,
                });
            }
            progress(output.len(), total);
        }
        start = end;
    }
    if output.len() != total || output.iter().all(|r| r.translation.is_none()) {
        return Err("정밀 번역을 완성하지 못했습니다. 기존 자막은 유지됩니다.".into());
    }
    Ok((
        translator.pin.ok_or("모델 정보를 확인하지 못했습니다.")?.0,
        output,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distant_references_are_bounded_and_exclude_immediate_neighbors() {
        let mut index = References::default();
        index.add(0, "MVP는 최소 기능 제품을 의미합니다.");
        index.add(1, "다른 회의 주제입니다.");
        index.add(29, "MVP 회의");
        assert_eq!(index.related(&["MVP를 검토합시다.".into()], 30), [0]);
        for i in 2..100 {
            index.add(i, "MVP");
        }
        assert_eq!(index.related(&["MVP".into()], 101), [0, 2]);
    }
}
