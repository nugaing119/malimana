use super::*;
use crate::minutes::{
    review::{generated_items, validate, ReviewItem, ReviewState},
    Draft, Missed,
};

#[derive(Serialize, Debug)]
pub struct MinutesEdition {
    pub edition: i64,
    pub revision: i64,
    pub created_at: i64,
}
#[derive(Serialize, Debug)]
pub struct Evidence {
    pub segment_id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub speaker: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Review {
    original_edition: i64,
    parent_edition: i64,
    state: ReviewState,
    items: Vec<ReviewItem>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Body {
    Generated(Draft),
    Reviewed { review: Review },
}

#[derive(Serialize, Debug)]
pub struct StoredMinutes {
    pub transcript_id: String,
    #[serde(flatten)]
    pub edition: MinutesEdition,
    pub source_name: String,
    pub latest_transcript_revision: i64,
    pub excluded_ids: Vec<String>,
    pub original_edition: i64,
    pub parent_edition: Option<i64>,
    pub state: ReviewState,
    pub items: Vec<ReviewItem>,
    pub edited_fields: BTreeMap<String, Vec<&'static str>>,
    pub text_sources: BTreeMap<String, &'static str>,
    pub draft: Draft,
    pub evidence: Vec<Evidence>,
}

fn evidence(
    items: &[ReviewItem],
    missed: &[Missed],
    verbatim: bool,
    transcript: &TranscriptDraft,
    edits: &Edits,
    speakers: &Speakers,
) -> Result<Vec<Evidence>, HistoryError> {
    let mut citations = BTreeMap::<&str, Vec<&str>>::new();
    for missed in missed {
        citations.entry(&missed.first).or_default();
        citations.entry(&missed.last).or_default();
    }
    for item in items {
        let quotes = citations.entry(&item.segment_id).or_default();
        if verbatim {
            quotes.push(&item.text);
        }
        if let Some(support) = &item.support {
            citations
                .entry(&support.segment_id)
                .or_default()
                .push(&support.text);
        }
        for fact in [&item.owner, &item.due].into_iter().flatten() {
            if let Some(id) = &fact.segment_id {
                citations.entry(id).or_default().push(&fact.text);
            }
        }
    }
    let mut result = Vec::new();
    for segment in &transcript.segments {
        let Some(quotes) = citations.remove(segment.id.as_str()) else {
            continue;
        };
        let text = edits.get(&segment.id).unwrap_or(&segment.text);
        if quotes.iter().any(|q| q.is_empty() || !text.contains(q)) {
            return Err(HistoryError::Invalid);
        }
        let speaker = speakers
            .assignments
            .get(&segment.id)
            .and_then(|id| speakers.names.get(id))
            .cloned();
        result.push(Evidence {
            segment_id: segment.id.clone(),
            start_ms: segment.start_ms,
            end_ms: segment.end_ms,
            text: text.clone(),
            speaker,
        });
    }
    if !citations.is_empty() {
        return Err(HistoryError::Invalid);
    }
    if items.iter().any(|i| i.replaces.is_some()) {
        let starts: std::collections::HashMap<_, _> = result
            .iter()
            .map(|e| (e.segment_id.as_str(), e.start_ms))
            .collect();
        let item_times: std::collections::HashMap<_, _> = items
            .iter()
            .map(|i| (i.id.as_str(), starts[i.segment_id.as_str()]))
            .collect();
        for i in items {
            if let Some(prior) = &i.replaces {
                if item_times
                    .get(prior.as_str())
                    .is_none_or(|time| *time > item_times[i.id.as_str()])
                {
                    return Err(HistoryError::Invalid);
                }
            }
        }
    }
    Ok(result)
}

impl TranscriptStore {
    pub fn minutes_editions(&self, id: &str) -> Result<Vec<MinutesEdition>, HistoryError> {
        if !self.path.try_exists()? {
            return Ok(vec![]);
        }
        let db = self.conn()?;
        let mut q=db.prepare("SELECT edition,revision,created_at FROM meeting_minutes WHERE transcript_id=?1 ORDER BY edition DESC")?;
        let rows = q.query_map([id], |r| {
            Ok(MinutesEdition {
                edition: r.get(0)?,
                revision: r.get(1)?,
                created_at: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn open_minutes(&self, id: &str, edition: i64) -> Result<StoredMinutes, HistoryError> {
        if !self.path.try_exists()? {
            return Err(HistoryError::Conflict);
        }
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        Self::read_minutes(&tx, id, edition)
    }

    fn read_minutes(
        db: &rusqlite::Connection,
        id: &str,
        edition: i64,
    ) -> Result<StoredMinutes, HistoryError> {
        let (revision,created_at,json):(i64,i64,String)=db.query_row(
            "SELECT revision,created_at,draft FROM meeting_minutes WHERE transcript_id=?1 AND edition=?2",
            params![id,edition],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(HistoryError::Conflict)?;
        let body = serde_json::from_str(&json).map_err(|_| HistoryError::Invalid)?;
        let (draft, review) = match body {
            Body::Generated(draft) => (draft, None),
            Body::Reviewed { review } => {
                if review.original_edition > review.parent_edition
                    || review.parent_edition >= edition
                    || review.state == ReviewState::Draft
                {
                    return Err(HistoryError::Invalid);
                }
                let original:String=db.query_row("SELECT draft FROM meeting_minutes WHERE transcript_id=?1 AND revision=?2 AND edition=?3",
                    params![id,revision,review.original_edition],|r|r.get(0)).optional()?.ok_or(HistoryError::Invalid)?;
                (
                    serde_json::from_str(&original).map_err(|_| HistoryError::Invalid)?,
                    Some(review),
                )
            }
        };
        let source = Self::read(db, id)?.ok_or(HistoryError::Conflict)?;
        let snapshot = Self::read_revision(db, id, revision)?;
        let original = generated_items(&draft);
        let original_ids: Vec<_> = original.iter().map(|i| i.id.clone()).collect();
        let original_evidence = evidence(
            &original,
            &draft.missed,
            true,
            &source.draft,
            &snapshot.edits,
            &snapshot.speakers,
        )?;
        let (items, evidence, state, original_edition, parent_edition, edited_fields) =
            if let Some(review) = review {
                validate(&review.items, &original)?;
                let evidence = evidence(
                    &review.items,
                    &draft.missed,
                    false,
                    &source.draft,
                    &snapshot.edits,
                    &snapshot.speakers,
                )?;
                let originals: std::collections::HashMap<_, _> =
                    original.iter().map(|i| (&i.id, i)).collect();
                let mut edited = BTreeMap::new();
                for item in &review.items {
                    let fields = match originals.get(&item.id) {
                        None => vec!["added", "text", "owner", "due"],
                        Some(old) => [
                            ("text", old.text != item.text),
                            ("kind", old.kind != item.kind),
                            ("segment_id", old.segment_id != item.segment_id),
                            ("owner", old.owner != item.owner),
                            ("due", old.due != item.due),
                            ("replaces", old.replaces != item.replaces),
                            ("support", old.support != item.support),
                        ]
                        .into_iter()
                        .filter_map(|(field, changed)| changed.then_some(field))
                        .collect(),
                    };
                    if !fields.is_empty() {
                        edited.insert(item.id.clone(), fields);
                    }
                }
                (
                    review.items,
                    evidence,
                    review.state,
                    review.original_edition,
                    Some(review.parent_edition),
                    edited,
                )
            } else {
                (
                    original,
                    original_evidence,
                    ReviewState::Draft,
                    edition,
                    None,
                    BTreeMap::new(),
                )
            };
        let retained: HashSet<_> = items.iter().map(|i| i.id.as_str()).collect();
        let excluded_ids = original_ids
            .into_iter()
            .filter(|id| !retained.contains(id.as_str()))
            .collect();
        let source_text: std::collections::HashMap<_, _> = evidence
            .iter()
            .map(|e| (e.segment_id.as_str(), e.text.as_str()))
            .collect();
        let mut text_sources = BTreeMap::new();
        for i in &items {
            let quote = source_text
                .get(i.segment_id.as_str())
                .ok_or(HistoryError::Invalid)?
                .contains(&i.text);
            text_sources.insert(i.id.clone(), if quote { "quote" } else { "reviewer" });
        }
        Ok(StoredMinutes {
            transcript_id: id.into(),
            source_name: source.draft.source_name,
            latest_transcript_revision: source.revision,
            excluded_ids,
            edition: MinutesEdition {
                edition,
                revision,
                created_at,
            },
            original_edition,
            parent_edition,
            state,
            edited_fields,
            text_sources,
            items,
            draft,
            evidence,
        })
    }

    fn head(db: &rusqlite::Connection, id: &str) -> Result<i64, HistoryError> {
        Ok(db.query_row(
            "SELECT COALESCE(MAX(edition),0) FROM meeting_minutes WHERE transcript_id=?1",
            [id],
            |r| r.get(0),
        )?)
    }
    fn append(
        db: &rusqlite::Connection,
        id: &str,
        revision: i64,
        edition: i64,
        json: String,
    ) -> Result<StoredMinutes, HistoryError> {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        db.execute("INSERT INTO meeting_minutes(transcript_id,edition,revision,created_at,draft) VALUES(?1,?2,?3,?4,?5)",
            params![id,edition,revision,time,json])?;
        Self::read_minutes(db, id, edition)
    }

    pub fn review_minutes(
        &self,
        id: &str,
        base: i64,
        expected_head: i64,
        state: ReviewState,
        items: Vec<ReviewItem>,
    ) -> Result<StoredMinutes, HistoryError> {
        if state == ReviewState::Draft || base > expected_head || base < 1 {
            return Err(HistoryError::Invalid);
        }
        if !self.path.try_exists()? {
            return Err(HistoryError::Conflict);
        }
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let head = Self::head(&tx, id)?;
        // The UI may have refreshed its observed head after a lost response.
        if head > base && (head == expected_head || Some(head) == expected_head.checked_add(1)) {
            let latest = Self::read_minutes(&tx, id, head)?;
            if latest.parent_edition == Some(base) && latest.state == state && latest.items == items
            {
                return Ok(latest);
            }
        }
        if head != expected_head {
            return Err(HistoryError::Conflict);
        }
        let prior = Self::read_minutes(&tx, id, base)?;
        if items == prior.items && (state == prior.state || state == ReviewState::Edited) {
            return Ok(prior);
        }
        let json=serde_json::to_string(&serde_json::json!({"review":Review{original_edition:prior.original_edition,parent_edition:base,state,items}}))
            .map_err(|_|HistoryError::Invalid)?;
        let result = Self::append(
            &tx,
            id,
            prior.edition.revision,
            head.checked_add(1).ok_or(HistoryError::Invalid)?,
            json,
        )?;
        tx.commit()?;
        Ok(result)
    }

    pub fn save_minutes(
        &self,
        source: &Saved,
        draft: Draft,
    ) -> Result<StoredMinutes, HistoryError> {
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = &source.draft.id;
        let current = Self::read(&tx, id)?.ok_or(HistoryError::Conflict)?;
        let snapshot = Self::read_revision(&tx, id, source.revision)?;
        if source.created_at != current.created_at
            || source.draft != current.draft
            || source.edits != snapshot.edits
            || source.speakers != snapshot.speakers
        {
            return Err(HistoryError::Conflict);
        }
        let edition = Self::head(&tx, id)?
            .checked_add(1)
            .ok_or(HistoryError::Invalid)?;
        let result = Self::append(
            &tx,
            id,
            source.revision,
            edition,
            serde_json::to_string(&draft).map_err(|_| HistoryError::Invalid)?,
        )?;
        tx.commit()?;
        Ok(result)
    }
}
