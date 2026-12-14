//! Persistent opt-in, temporary connection. A paired stdio process rereads
//! the private descriptor on each call. It never stores a grant or a transcript.
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) const FAILURE: &str =
    "로컬 MCP 연결 정보를 확인하세요. 다른 Malimana 창이 연결 중인지 확인한 뒤 다시 시도하세요.";
const MARKER: &str = "paired";
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Endpoint {
    pub socket: PathBuf,
    pub key: String,
}

fn private(meta: &fs::Metadata) -> bool {
    // SAFETY: geteuid takes no parameters and has no memory preconditions.
    meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0
}
fn check_root(root: &Path) -> io::Result<()> {
    let meta = root.symlink_metadata()?;
    if !root.is_absolute() || !meta.is_dir() || !private(&meta) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

fn read_private(path: &Path) -> io::Result<Vec<u8>> {
    check_root(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || !private(&meta) || meta.len() > 4096 || meta.nlink() != 1 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut data = vec![];
    file.take(4097).read_to_end(&mut data)?;
    Ok(data)
}

fn publish(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    tmp.write_all(data)?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub(super) struct Link {
    pub path: PathBuf,
    id: Uuid,
    marker: PathBuf,
    _lock: File,
}

impl Link {
    pub fn open(root: &Path, create: bool) -> io::Result<Option<Self>> {
        let marker = root.join(MARKER);
        if !create && !marker.try_exists()? {
            return Ok(None);
        }
        if create && !root.try_exists()? {
            DirBuilder::new().recursive(true).mode(0o700).create(root)?;
        }
        check_root(root)?;
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(root.join("lock"))?;
        if !lock.metadata()?.is_file() || !private(&lock.metadata()?) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        lock.try_lock().map_err(io::Error::from)?;
        let id = if create {
            Uuid::new_v4()
        } else {
            Uuid::from_slice(&read_private(&marker)?).map_err(|_| io::ErrorKind::InvalidData)?
        };
        let path = root.join(format!("{id}.json"));
        Ok(Some(Self {
            path,
            marker,
            id,
            _lock: lock,
        }))
    }

    pub fn bind(&self, socket: &str, key: &str) -> io::Result<()> {
        let endpoint = Endpoint {
            socket: socket.into(),
            key: key.into(),
        };
        publish(&self.path, &serde_json::to_vec(&endpoint)?)?;
        publish(&self.marker, self.id.as_bytes())
    }

    pub fn forget(&self) -> io::Result<()> {
        match fs::remove_file(&self.marker) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub(super) fn read_endpoint(path: &Path) -> Option<Endpoint> {
    let id = Uuid::parse_str(path.file_stem()?.to_str()?).ok()?;
    let active = read_private(&path.parent()?.join(MARKER)).ok()?;
    if active != id.as_bytes() {
        return None;
    }
    let entry: Endpoint = serde_json::from_slice(&read_private(path).ok()?).ok()?;
    if !entry.socket.is_absolute()
        || entry.socket.file_name()? != "socket"
        || Uuid::parse_str(&entry.key).is_err()
    {
        return None;
    }
    Some(entry)
}
