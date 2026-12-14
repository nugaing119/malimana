//! Private attribution on completed library snapshots. Audio inputs remain
//! independent of the people named by the user.
use super::{notes, TranscriptStore};
use crate::{history::HistoryError, live::SavedSession};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Participant {
    pub id: String,
    pub name: String,
    pub role: String,
    pub organization: String,
}
impl Participant {
    pub(super) fn label(&self) -> String {
        let details = [self.role.as_str(), self.organization.as_str()]
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        if details.is_empty() {
            self.name.clone()
        } else {
            format!("{} ({details})", self.name)
        }
    }
}

#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq)]
pub struct Roster {
    pub version: i64,
    pub people: Vec<Participant>,
    pub assignments: BTreeMap<u64, String>,
}

impl Roster {
    pub(super) fn validate(&self, session: &SavedSession) -> Result<(), HistoryError> {
        if session.summary.finished_at.is_none()
            || !(0..9_007_199_254_740_990).contains(&self.version)
            || self.people.len() > 500
            || self.attendees().chars().count() > 4000
        {
            return Err(HistoryError::Invalid);
        }
        let mut ids = HashSet::new();
        let mut labels = HashSet::new();
        for person in &self.people {
            if person.id.is_empty()
                || person.id.len() > 64
                || !person
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                || !ids.insert(&person.id)
                || !labels.insert(person.label())
                || person.name.is_empty()
                || [&person.name, &person.role, &person.organization]
                    .iter()
                    .any(|s| {
                        s.trim() != s.as_str()
                            || s.chars().count() > 80
                            || s.chars().any(char::is_control)
                    })
            {
                return Err(HistoryError::Invalid);
            }
        }
        let numbers: HashSet<_> = session.captions.iter().map(|c| c.sequence).collect();
        if self
            .assignments
            .iter()
            .any(|(n, id)| !numbers.contains(n) || !ids.contains(id))
        {
            return Err(HistoryError::Invalid);
        }
        Ok(())
    }
}
pub(super) fn read(db: &Connection, n: i64) -> Result<Roster, HistoryError> {
    let value: Option<String> = db
        .query_row(
            "SELECT data FROM caption_rosters WHERE number=?1",
            [n],
            |r| r.get(0),
        )
        .optional()?;
    value
        .map(|raw| serde_json::from_str(&raw).map_err(|_| HistoryError::Invalid))
        .transpose()
        .map(Option::unwrap_or_default)
}
pub(super) fn put(db: &Connection, n: i64, value: &Roster) -> Result<(), HistoryError> {
    db.execute("INSERT INTO caption_rosters(number,data) VALUES(?1,?2) ON CONFLICT(number) DO UPDATE SET data=excluded.data",
  params![n,serde_json::to_string(value).map_err(|_|HistoryError::Invalid)?])?;
    Ok(())
}

impl TranscriptStore {
    pub fn roster(&self, n: i64, r: i64) -> Result<Roster, HistoryError> {
        let mut db = self.conn()?;
        let tx = db.transaction()?;
        notes::check_revision(&tx, n, r)?;
        read(&tx, n)
    }
    pub fn save_roster(&self, n: i64, r: i64, mut value: Roster) -> Result<Roster, HistoryError> {
        value.validate(&self.live_library_snapshot(n, Some(r))?.session)?;
        let mut db = self.conn()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        notes::check_revision(&tx, n, r)?;
        if read(&tx, n)?.version != value.version {
            return Err(HistoryError::Conflict);
        }
        value.version += 1;
        put(&tx, n, &value)?;
        tx.commit()?;
        Ok(value)
    }
}

impl Roster {
    pub(super) fn assigned(&self) -> BTreeMap<u64, &Participant> {
        let people: BTreeMap<_, _> = self.people.iter().map(|p| (&p.id, p)).collect();
        self.assignments
            .iter()
            .filter_map(|(n, id)| people.get(id).map(|p| (*n, *p)))
            .collect()
    }

    pub(super) fn credit(&self, version: &mut super::NoteVersion) {
        let people = self.assigned();
        version.speakers = version
            .body
            .entries
            .iter()
            .flat_map(|e| e.evidence())
            .filter_map(|seq| people.get(&seq).map(|person| (seq, person.label())))
            .collect();
    }

    pub(super) fn attendees(&self) -> String {
        self.people
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}
