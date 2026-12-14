// One explicitly retained transcription per desktop profile. Audio stays in scratch.
use super::{
    diarization::{Diarization, DiarizationBackend},
    FileLanguage, FileProvider, Segment,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const DB_ERROR: &str = "전사 진행 기록을 읽거나 저장하지 못했습니다. 디스크 공간을 확인해 주세요.";
const BUSY: &str = "다른 창에서 복구 작업을 사용 중입니다.";
const CHANGED: &str =
    "원음, 모델 또는 실행 설정이 저장할 때와 다릅니다. 같은 원본과 모델을 선택해 주세요.";

#[derive(Clone)]
pub struct RecoveryStore(pub PathBuf);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecoveryInfo {
    pub id: String,
    pub source_name: String,
    pub model: String,
    #[serde(default)]
    pub provider: FileProvider,
    #[serde(default)]
    pub diarization_backend: DiarizationBackend,
    #[serde(default)]
    pub input_language: FileLanguage,
    pub next_sample: u32,
    pub total_samples: u32,
}

#[derive(Default)]
pub(super) struct JobSettings {
    pub provider: FileProvider,
    pub diarization_backend: DiarizationBackend,
    pub input_language: FileLanguage,
}

pub(super) struct Lease {
    _lock: fs::File,
    db: Connection,
}

#[derive(Serialize, Deserialize, Default)]
pub(super) struct Batch {
    pub segments: Vec<Segment>,
    pub language: String,
    pub settings: String,
}

impl RecoveryStore {
    fn lease(&self) -> Result<Lease, String> {
        fs::create_dir_all(self.0.parent().ok_or(DB_ERROR)?).map_err(|_| DB_ERROR)?;
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.0.with_extension("lock"))
            .map_err(|_| DB_ERROR)?;
        lock.try_lock().map_err(|_| BUSY)?;
        let db = crate::local_db::connect(&self.0).map_err(|_| DB_ERROR)?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS job(slot INTEGER PRIMARY KEY CHECK(slot=1), id TEXT NOT NULL, name TEXT NOT NULL, model TEXT NOT NULL, identity TEXT NOT NULL, total INTEGER NOT NULL, next INTEGER NOT NULL, diarization_backend TEXT NOT NULL DEFAULT 'sherpa', input_language TEXT NOT NULL DEFAULT 'auto', provider TEXT NOT NULL DEFAULT 'local');
            CREATE TABLE IF NOT EXISTS chunks(start INTEGER PRIMARY KEY, batch TEXT NOT NULL, elapsed INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS speaker_results(job_id TEXT PRIMARY KEY NOT NULL, result TEXT NOT NULL);").map_err(|_| DB_ERROR)?;
        let (has_backend, has_language, has_provider) = optional_job_columns(&db)?;
        if !has_backend {
            db.execute(
                "ALTER TABLE job ADD COLUMN diarization_backend TEXT NOT NULL DEFAULT 'sherpa'",
                [],
            )
            .map_err(|_| DB_ERROR)?;
        }
        if !has_language {
            db.execute(
                "ALTER TABLE job ADD COLUMN input_language TEXT NOT NULL DEFAULT 'auto'",
                [],
            )
            .map_err(|_| DB_ERROR)?;
        }
        if !has_provider {
            db.execute(
                "ALTER TABLE job ADD COLUMN provider TEXT NOT NULL DEFAULT 'local'",
                [],
            )
            .map_err(|_| DB_ERROR)?;
        }
        Ok(Lease { _lock: lock, db })
    }

    pub fn status(&self) -> Result<Option<RecoveryInfo>, String> {
        if !self.0.try_exists().map_err(|_| DB_ERROR)? {
            return Ok(None);
        }
        let db = Connection::open_with_flags(&self.0, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|_| DB_ERROR)?;
        db.busy_timeout(std::time::Duration::from_secs(2))
            .map_err(|_| DB_ERROR)?;
        // A reader can see the new empty file before the first lease creates its tables.
        let ready: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='job')",
                [],
                |r| r.get(0),
            )
            .map_err(|_| DB_ERROR)?;
        if ready {
            read_job(&db)
        } else {
            Ok(None)
        }
    }

    pub fn discard(&self, id: &str) -> Result<(), String> {
        let mut lease = self.lease()?;
        let tx = lease.db.transaction().map_err(|_| DB_ERROR)?;
        if tx
            .execute("DELETE FROM job WHERE id=?1", [id])
            .map_err(|_| DB_ERROR)?
            == 0
        {
            return Err("진행 기록이 이미 변경됐습니다.".into());
        }
        tx.execute("DELETE FROM chunks", []).map_err(|_| DB_ERROR)?;
        tx.execute("DELETE FROM speaker_results WHERE job_id=?1", [id])
            .map_err(|_| DB_ERROR)?;
        tx.commit().map_err(|_| DB_ERROR.into())
    }

    pub(super) fn open(
        &self,
        resume: Option<&str>,
        name: &str,
        model: &str,
        identity: &str,
        total: u32,
        settings: JobSettings,
    ) -> Result<(Lease, RecoveryInfo), String> {
        let lease = self.lease()?;
        let info = match (read_job(&lease.db)?, resume) {
            (Some(job), Some(id)) if job.id == id => {
                let saved: String = lease
                    .db
                    .query_row("SELECT identity FROM job WHERE slot=1", [], |r| r.get(0))
                    .map_err(|_| DB_ERROR)?;
                if saved != identity
                    || job.total_samples != total
                    || job.provider != settings.provider
                    || job.model != model
                {
                    return Err(CHANGED.into());
                }
                job
            }
            (None, None) => {
                let job = RecoveryInfo {
                    id: Uuid::new_v4().to_string(),
                    source_name: name.into(),
                    model: model.into(),
                    provider: settings.provider,
                    diarization_backend: settings.diarization_backend,
                    input_language: settings.input_language,
                    next_sample: 0,
                    total_samples: total,
                };
                lease
                    .db
                    .execute(
                        "INSERT INTO job(slot,id,name,model,identity,total,next,diarization_backend,input_language,provider)
                         VALUES(1,?1,?2,?3,?4,?5,0,?6,?7,?8)",
                        params![job.id, name, model, identity, total, job.diarization_backend.tag(), job.input_language.code(), job.provider.tag()],
                    )
                    .map_err(|_| DB_ERROR)?;
                job
            }
            (Some(_), None) => {
                return Err("저장된 진행 기록을 먼저 이어서 전사하거나 삭제해 주세요.".into())
            }
            _ => return Err("선택한 진행 기록이 없습니다.".into()),
        };
        Ok((lease, info))
    }
}

fn optional_job_columns(db: &Connection) -> Result<(bool, bool, bool), String> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('job') WHERE name='diarization_backend'),
                EXISTS(SELECT 1 FROM pragma_table_info('job') WHERE name='input_language'),
                EXISTS(SELECT 1 FROM pragma_table_info('job') WHERE name='provider')",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .map_err(|_| DB_ERROR.into())
}

fn read_job(db: &Connection) -> Result<Option<RecoveryInfo>, String> {
    let (has_backend, has_language, has_provider) = optional_job_columns(db)?;
    let backend = if has_backend {
        "diarization_backend"
    } else {
        "'sherpa'"
    };
    let language = if has_language {
        "input_language"
    } else {
        "'auto'"
    };
    let provider = if has_provider { "provider" } else { "'local'" };
    let sql = format!(
        "SELECT id,name,model,next,total,{backend},{language},{provider} FROM job WHERE slot=1"
    );
    db.query_row(&sql, [], |r| {
        let backend: String = r.get(5)?;
        let language: String = r.get(6)?;
        let provider: String = r.get(7)?;
        Ok(RecoveryInfo {
            id: r.get(0)?,
            source_name: r.get(1)?,
            model: r.get(2)?,
            provider: FileProvider::from_tag(&provider).ok_or(rusqlite::Error::InvalidQuery)?,
            diarization_backend: DiarizationBackend::from_tag(&backend)
                .ok_or(rusqlite::Error::InvalidQuery)?,
            input_language: FileLanguage::from_code(&language)
                .ok_or(rusqlite::Error::InvalidQuery)?,
            next_sample: r.get(3)?,
            total_samples: r.get(4)?,
        })
    })
    .optional()
    .map_err(|_| DB_ERROR.into())
}

impl Batch {
    pub(super) fn append(&mut self, batch: Self) {
        if !batch.language.is_empty() && self.language.is_empty() {
            self.language = batch.language;
        } else if !batch.segments.is_empty() && self.language != batch.language {
            self.language = "auto".into();
        }
        if !batch.settings.is_empty() {
            self.settings = batch.settings;
        }
        self.segments.extend(batch.segments);
    }
}

impl Lease {
    pub(super) fn speakers(&self, id: &str) -> Result<Option<Diarization>, String> {
        let json: Option<String> = self
            .db
            .query_row(
                "SELECT result FROM speaker_results WHERE job_id=?1",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| DB_ERROR)?;
        json.map(|s| serde_json::from_str(&s).map_err(|_| DB_ERROR.to_owned()))
            .transpose()
    }
    pub(super) fn finish_speakers(&self, id: &str, result: &Diarization) -> Result<(), String> {
        let json = serde_json::to_string(result).map_err(|_| DB_ERROR)?;
        self.db
            .execute(
                "INSERT INTO speaker_results(job_id,result) VALUES(?1,?2)",
                params![id, json],
            )
            .map_err(|_| DB_ERROR)?;
        Ok(())
    }
    pub(super) fn commit(
        &mut self,
        job: &mut RecoveryInfo,
        end: u32,
        batch: &Batch,
        elapsed: u64,
    ) -> Result<(), String> {
        let data = serde_json::to_string(batch).map_err(|_| DB_ERROR)?;
        let tx = self.db.transaction().map_err(|_| DB_ERROR)?;
        tx.execute(
            "INSERT INTO chunks VALUES(?1,?2,?3)",
            params![job.next_sample, data, elapsed],
        )
        .map_err(|_| DB_ERROR)?;
        tx.execute("UPDATE job SET next=?1 WHERE slot=1", [end])
            .map_err(|_| DB_ERROR)?;
        tx.commit().map_err(|_| DB_ERROR)?;
        job.next_sample = end;
        Ok(())
    }

    pub(super) fn result(&self) -> Result<(Batch, u64), String> {
        let mut out = Batch::default();
        let mut elapsed = 0;
        let mut stmt = self
            .db
            .prepare("SELECT batch,elapsed FROM chunks ORDER BY start")
            .map_err(|_| DB_ERROR)?;
        let mut rows = stmt.query([]).map_err(|_| DB_ERROR)?;
        while let Some(r) = rows.next().map_err(|_| DB_ERROR)? {
            let b: Batch = serde_json::from_str(&r.get::<_, String>(0).map_err(|_| DB_ERROR)?)
                .map_err(|_| DB_ERROR)?;
            out.append(b);
            elapsed += r.get::<_, u64>(1).map_err(|_| DB_ERROR)?;
        }
        Ok((out, elapsed))
    }
}

#[derive(Clone, Copy)]
pub(super) struct ChunkPolicy {
    pub name: &'static str,
    target_samples: u32,
    lookback_samples: u32,
}

pub(super) const LOCAL_CHUNKS: ChunkPolicy = ChunkPolicy {
    name: "pcm16-16khz/5min-quiet-boundary-v1",
    target_samples: 300 * 16000,
    lookback_samples: 15 * 16000,
};

// At most 14 seconds (under 450 kB PCM). Keep playback and diarization ranges short.
pub(super) const OPENAI_CHUNKS: ChunkPolicy = ChunkPolicy {
    name: "pcm16-16khz/12s-quiet-boundary-v1",
    target_samples: 12 * 16000,
    lookback_samples: 2 * 16000,
};

// Choose a low-energy frame near the target; sample ranges partition the input exactly.
pub(super) fn write_chunk(
    wav: &Path,
    output: &Path,
    start: u32,
    total: u32,
    policy: ChunkPolicy,
    stop: &tokio::sync::watch::Receiver<bool>,
) -> Result<(u32, bool), String> {
    const FAILED: &str = "처리할 오디오 구간을 준비하지 못했습니다.";
    let mut end = start.saturating_add(policy.target_samples).min(total);
    let mut reader = hound::WavReader::open(wav).map_err(|_| FAILED)?;
    if total - end <= policy.lookback_samples {
        end = total;
    }
    if end < total {
        let scan = end - policy.lookback_samples;
        reader.seek(scan).map_err(|_| FAILED)?;
        let mut samples = reader.samples::<i16>();
        let mut quietest = u64::MAX;
        let mut recent = std::collections::VecDeque::new();
        let mut sum = 0;
        for pos in (scan..end).step_by(320) {
            let mut energy = 0;
            for _ in 0..320 {
                let v = i64::from(samples.next().ok_or(FAILED)?.map_err(|_| FAILED)?);
                energy += (v * v) as u64;
            }
            recent.push_back(energy);
            sum += energy;
            if recent.len() > 10 {
                sum -= recent.pop_front().unwrap();
            }
            if recent.len() == 10 && sum <= quietest {
                quietest = sum;
                end = pos + 320 - 1600;
            }
        }
    }
    let silent = super::audio::copy_range(wav, output, start..end, stop)?;
    Ok((end, silent))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_matching_work_can_resume_and_committed_ids_survive_reopen() {
        let temp = tempfile::tempdir().unwrap();
        let store = RecoveryStore(temp.path().join("progress.sqlite3"));
        assert!(store.status().unwrap().is_none() && !store.0.exists());
        let (mut lease, mut info) = store
            .open(
                None,
                "public.wav",
                "model",
                "signature",
                64000,
                JobSettings {
                    diarization_backend: DiarizationBackend::Nemotron,
                    ..JobSettings::default()
                },
            )
            .unwrap();
        let first = Segment {
            id: "durable".into(),
            start_ms: 0,
            end_ms: 1000,
            text: "first".into(),
        };
        lease
            .commit(
                &mut info,
                32000,
                &Batch {
                    segments: vec![first.clone()],
                    language: "en".into(),
                    settings: "greedy".into(),
                },
                7,
            )
            .unwrap();
        assert!(store.discard(&info.id).is_err());
        assert_eq!(store.status().unwrap().unwrap().next_sample, 32000);
        drop(lease);
        assert!(store
            .open(
                Some(&info.id),
                "public.wav",
                "model",
                "different",
                64000,
                JobSettings::default(),
            )
            .is_err());
        assert!(store
            .open(
                None,
                "other.wav",
                "model",
                "signature",
                64000,
                JobSettings::default(),
            )
            .is_err());
        let (mut lease, mut resumed) = store
            .open(
                Some(&info.id),
                "renamed.wav",
                "model",
                "signature",
                64000,
                JobSettings::default(),
            )
            .unwrap();
        assert_eq!(resumed.source_name, "public.wav");
        assert_eq!(resumed.diarization_backend, DiarizationBackend::Nemotron);
        lease
            .commit(&mut resumed, 64000, &Batch::default(), 2)
            .unwrap();
        let (batch, elapsed) = lease.result().unwrap();
        assert_eq!(batch.segments, [first]);
        assert_eq!(batch.settings, "greedy");
        assert_eq!(batch.language, "en");
        assert_eq!(elapsed, 9);
        drop(lease);
        assert!(store.discard("expired id").is_err());
        store.discard(&info.id).unwrap();
        assert!(store.status().unwrap().is_none());
    }

    #[test]
    fn legacy_checkpoints_keep_the_sherpa_backend_and_automatic_language() {
        let dir = tempfile::tempdir().unwrap();
        let store = RecoveryStore(dir.path().join("progress.sqlite3"));
        let db = Connection::open(&store.0).unwrap();
        db.execute_batch(
            "CREATE TABLE job(slot INTEGER PRIMARY KEY, id TEXT, name TEXT, model TEXT,
                              identity TEXT, total INTEGER, next INTEGER);
             INSERT INTO job VALUES(1,'legacy','public.wav','whisper','signature',64000,32000);",
        )
        .unwrap();
        drop(db);
        let old = store.status().unwrap().unwrap();
        assert_eq!(old.provider, FileProvider::Local);
        assert_eq!(old.diarization_backend, DiarizationBackend::Sherpa);
        assert_eq!(old.input_language, FileLanguage::Auto);
        assert_eq!(old.next_sample, 32000);
        let (_lease, resumed) = store
            .open(
                Some(&old.id),
                "public.wav",
                "whisper",
                "signature",
                64000,
                JobSettings {
                    diarization_backend: DiarizationBackend::Nemotron,
                    input_language: FileLanguage::Korean,
                    ..JobSettings::default()
                },
            )
            .unwrap();
        assert_eq!(resumed.provider, FileProvider::Local);
        assert_eq!(resumed.diarization_backend, DiarizationBackend::Sherpa);
        assert_eq!(resumed.input_language, FileLanguage::Auto);
        assert_eq!(resumed.next_sample, 32000);
    }
}
