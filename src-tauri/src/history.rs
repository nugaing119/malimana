use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Snapshot {
    pub id: String,
    pub source: String,
    pub direction: String,
    pub translation: String,
    pub corrected: Option<String>,
    pub model: String,
    pub model_sha256: String,
    pub prompt_sha256: String,
    pub runtime_version: String,
    pub elapsed_ms: i64,
}

#[derive(Debug, Serialize)]
pub struct Record {
    #[serde(flatten)]
    pub item: Snapshot,
    pub created_at: i64,
    pub updated_at: i64,
    pub revision: i64,
}

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error("기록 파일을 열 수 없습니다. 저장 공간과 폴더 접근 권한을 확인해 주세요.")]
    Io(#[from] std::io::Error),
    #[error("기록을 처리하지 못했습니다. 저장 공간을 확인하고 다시 시도해 주세요.")]
    Database(#[from] rusqlite::Error),
    #[error("기록이 변경되었거나 삭제됐습니다. 목록에서 다시 열어 주세요.")]
    Conflict,
    #[error("이 자막이 휴지통에 있습니다. 보관함에서 복원하거나 영구 삭제한 뒤 저장하세요.")]
    Trashed,
    #[error("저장할 정보가 올바르지 않습니다.")]
    Invalid,
}

#[derive(Clone)]
pub struct History {
    path: PathBuf,
}

#[derive(Deserialize)]
pub struct Cursor {
    pub created_at: i64,
    pub id: String,
}

const COLUMNS: &str = "id,source,direction,translation,corrected,model,model_sha256,prompt_sha256,runtime_version,elapsed_ms,created_at,updated_at,revision";

fn read_record(row: &Row<'_>) -> rusqlite::Result<Record> {
    Ok(Record {
        item: Snapshot {
            id: row.get("id")?,
            source: row.get("source")?,
            direction: row.get("direction")?,
            translation: row.get("translation")?,
            corrected: row.get("corrected")?,
            model: row.get("model")?,
            model_sha256: row.get("model_sha256")?,
            prompt_sha256: row.get("prompt_sha256")?,
            runtime_version: row.get("runtime_version")?,
            elapsed_ms: row.get("elapsed_ms")?,
        },
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        revision: row.get("revision")?,
    })
}

impl History {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn connect(&self) -> Result<Connection, HistoryError> {
        let conn = crate::local_db::connect(&self.path)?;
        conn.execute_batch("            CREATE TABLE IF NOT EXISTS translations(
                id TEXT PRIMARY KEY NOT NULL, source TEXT NOT NULL, direction TEXT NOT NULL,
                translation TEXT NOT NULL, corrected TEXT, model TEXT NOT NULL,
                model_sha256 TEXT NOT NULL, prompt_sha256 TEXT NOT NULL, runtime_version TEXT NOT NULL,
                elapsed_ms INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
                revision INTEGER NOT NULL
            );")?;
        Ok(conn)
    }

    pub fn search(
        &self,
        query: &str,
        cursor: Option<&Cursor>,
    ) -> Result<Vec<Record>, HistoryError> {
        if !self.path.try_exists()? {
            return Ok(Vec::new());
        }
        let conn = self.connect()?;
        let sql = format!(
            "SELECT {COLUMNS} FROM translations
            WHERE (instr(lower(source),lower(?1))>0 OR instr(lower(translation),lower(?1))>0
               OR instr(lower(corrected),lower(?1))>0)
               AND (?2 IS NULL OR (created_at,id)<(?2,?3))
            ORDER BY created_at DESC,id DESC LIMIT 25"
        );
        let mut stmt = conn.prepare(&sql)?;
        let records = stmt
            .query_map(
                params![
                    query,
                    cursor.map(|c| c.created_at),
                    cursor.map(|c| c.id.as_str())
                ],
                read_record,
            )?
            .collect::<Result<_, _>>()?;
        Ok(records)
    }

    pub fn save(&self, item: &Snapshot, expected: Option<i64>) -> Result<Record, HistoryError> {
        let digest_ok = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        if uuid::Uuid::parse_str(&item.id).is_err()
            || item.source.trim().is_empty()
            || item.translation.trim().is_empty()
            || !matches!(item.direction.as_str(), "ko-en" | "en-ko")
            || item.model.is_empty()
            || item.runtime_version.is_empty()
            || item.elapsed_ms < 0
            || !(digest_ok(&item.model_sha256)
                || (item.runtime_version == crate::openai::RESPONSES_RUNTIME
                    && item.model_sha256.is_empty()))
            || !digest_ok(&item.prompt_sha256)
        {
            return Err(HistoryError::Invalid);
        }
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let select = format!("SELECT {COLUMNS} FROM translations WHERE id=?1");
        let existing = tx.query_row(&select, [&item.id], read_record).optional()?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        match (existing, expected) {
            (None, None) => {
                tx.execute("INSERT INTO translations
                    (id,source,direction,translation,corrected,model,model_sha256,prompt_sha256,runtime_version,elapsed_ms,created_at,updated_at,revision)
                    VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11,1)",
                    params![item.id,item.source,item.direction,item.translation,item.corrected,item.model,
                        item.model_sha256,item.prompt_sha256,item.runtime_version,item.elapsed_ms,now])?;
            }
            (Some(record), revision) => {
                if record.item == *item {
                    return Ok(record);
                }
                if revision != Some(record.revision) {
                    return Err(HistoryError::Conflict);
                }
                // The draft and its provenance belong to the original generation.
                let mut candidate = record.item;
                candidate.corrected.clone_from(&item.corrected);
                if candidate != *item {
                    return Err(HistoryError::Invalid);
                }
                tx.execute("UPDATE translations SET corrected=?1, updated_at=?2, revision=revision+1 WHERE id=?3",
                    params![item.corrected,now,item.id])?;
            }
            (None, Some(_)) => return Err(HistoryError::Conflict),
        }
        let record = tx.query_row(&select, [&item.id], read_record)?;
        tx.commit()?;
        Ok(record)
    }

    pub fn delete(&self, id: &str, revision: i64) -> Result<(), HistoryError> {
        if !self.path.try_exists()? {
            return Err(HistoryError::Conflict);
        }
        let conn = self.connect()?;
        let deleted = conn.execute(
            "DELETE FROM translations WHERE id=?1 AND revision=?2",
            params![id, revision],
        )?;
        if deleted == 0 {
            return Err(HistoryError::Conflict);
        }
        Ok(())
    }
}
