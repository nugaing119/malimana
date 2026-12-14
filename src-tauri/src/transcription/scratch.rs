use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

pub(super) struct Scratch {
    directory: TempDir,
    _lease: File,
}

impl Scratch {
    pub(super) fn new(root: &Path) -> io::Result<Self> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(root)?;
        let directory = tempfile::Builder::new().prefix("job-").tempdir_in(root)?;
        let creating = directory.path().join(".creating");
        let lease = File::create(&creating)?;
        lease.lock()?;
        // Publish only a locked lease. No media is written before this rename.
        fs::rename(creating, directory.path().join(".active"))?;
        Ok(Self {
            directory,
            _lease: lease,
        })
    }
    pub(super) fn path(&self) -> &Path {
        self.directory.path()
    }
}

// A second instance leaves every live job alone; a crashed owner's OS lock is released.
pub(super) fn reap(root: &Path) -> io::Result<()> {
    if !root.try_exists()? {
        return Ok(());
    }
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() || !entry.file_name().to_string_lossy().starts_with("job-")
        {
            continue;
        }
        let active: PathBuf = entry.path().join(".active");
        let Ok(lease) = File::options().read(true).write(true).open(active) else {
            continue;
        };
        if lease.try_lock().is_ok() {
            match fs::remove_dir_all(entry.path()) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crash_recovery_removes_only_an_unlocked_job() {
        let root = tempfile::tempdir().unwrap();
        let live = Scratch::new(root.path()).unwrap();
        let old = Scratch::new(root.path()).unwrap();
        let abandoned = old.directory.keep();
        fs::write(abandoned.join("input.wav"), b"private audio").unwrap();
        drop(old._lease);
        reap(root.path()).unwrap();
        assert!(!abandoned.exists());
        assert!(live.path().exists());
    }
}
