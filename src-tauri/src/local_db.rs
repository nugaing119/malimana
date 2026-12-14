use crate::history::HistoryError;
use rusqlite::Connection;
use std::path::Path;
pub(crate) fn connect(path: &Path) -> Result<Connection, HistoryError> {
    let parent = path.parent().ok_or(HistoryError::Invalid)?;
    std::fs::create_dir_all(parent)?;
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?;
    let conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(3))?;
    conn.execute_batch(
        "PRAGMA journal_mode=DELETE; PRAGMA secure_delete=ON; PRAGMA temp_store=MEMORY;",
    )?;
    Ok(conn)
}
