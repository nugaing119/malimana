use super::{FileLanguage, FileProvider, CANCELLED};
use crate::translation::FileIdentity;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use tokio::sync::watch;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Provenance {
    #[serde(default)]
    pub provider: FileProvider,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model_sha256: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub worker_sha256: String,
    #[serde(default)]
    pub input_language: FileLanguage,
    pub settings: String,
    pub device_policy: String,
    pub platform: String,
}

const FAILED: &str = "모델 또는 전사 엔진 파일을 확인하지 못했습니다.";
const CHANGED: &str = "작업 중 모델 또는 전사 엔진이 변경됐습니다. 다시 전사해 주세요.";

// Keep the file identities until the worker exits, so replacing a pack in use
// cannot publish a transcript labelled with its predecessor's fingerprint.
pub(super) struct Assets {
    pub model: String,
    pub worker: String,
    files: Vec<(PathBuf, FileIdentity)>,
}

impl Assets {
    pub(super) async fn read(
        model: Vec<(String, PathBuf)>,
        worker: Vec<(String, PathBuf)>,
        stop: watch::Receiver<bool>,
    ) -> Result<Self, String> {
        tokio::task::spawn_blocking(move || {
            let mut files = Vec::new();
            let mut hash_pack = |pack: Vec<(String, PathBuf)>| -> Result<String, String> {
                let mut hashes = BTreeMap::new();
                for (name, path) in pack {
                    let mut file = fs::File::open(&path).map_err(|_| FAILED)?;
                    let identity = FileIdentity::from(&file.metadata().map_err(|_| FAILED)?);
                    hashes.insert(name, hash_file(&mut file, &stop)?);
                    files.push((path, identity));
                }
                if hashes.len() == 1 {
                    return Ok(hashes.into_values().next().unwrap());
                }
                // Canonical ordered manifest of relative names and per-file hex digests.
                let manifest = serde_json::to_vec(&hashes).map_err(|_| FAILED)?;
                Ok(hex::encode(Sha256::digest(manifest)))
            };
            Ok(Self {
                model: hash_pack(model)?,
                worker: hash_pack(worker)?,
                files,
            })
        })
        .await
        .map_err(|_| FAILED.to_owned())?
    }

    pub(super) fn verify(&self) -> Result<(), String> {
        for (path, identity) in &self.files {
            if *identity != FileIdentity::from(&fs::metadata(path).map_err(|_| CHANGED)?) {
                return Err(CHANGED.into());
            }
        }
        Ok(())
    }
}

fn hash_file(file: &mut fs::File, stop: &watch::Receiver<bool>) -> Result<String, String> {
    let mut digest = Sha256::new();
    let mut buf = vec![0; 1024 * 1024];
    loop {
        if *stop.borrow() || stop.has_changed().is_err() {
            return Err(CANCELLED.into());
        }
        let n = file.read(&mut buf).map_err(|_| FAILED)?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
    }
    Ok(hex::encode(digest.finalize()))
}

pub(super) fn members(base: &Path, names: &[&str]) -> Vec<(String, PathBuf)> {
    names
        .iter()
        .map(|name| (name.to_string(), base.join(name)))
        .collect()
}
