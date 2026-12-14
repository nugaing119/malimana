// Trial builds have no public update feed. Inspect only the plist selected by the user.
#[tauri::command]
pub async fn compare_update_zip() -> Result<Option<String>, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Malimana 업데이트 ZIP 선택")
        .add_filter("ZIP", &["zip"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let path = file.path().to_owned();
    tokio::task::spawn_blocking(move || version(&path))
        .await
        .map_err(|_| "ZIP을 읽지 못했습니다.")?
        .map(Some)
}

fn version(path: &std::path::Path) -> Result<String, String> {
    use std::{
        io::Read,
        process::{Command, Stdio},
    };
    let invalid = "Malimana 시험판 ZIP의 버전을 확인하지 못했습니다.";
    let mut child = Command::new("/usr/bin/unzip")
        .arg("-p")
        .arg(path)
        .arg("malimana.app/Contents/Info.plist")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| invalid)?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .unwrap()
        .take(65537)
        .read_to_end(&mut bytes);
    if read.is_err() || bytes.len() > 65536 {
        let _ = child.kill();
        let _ = child.wait();
        return Err(invalid.into());
    }
    if !child.wait().map_err(|_| invalid)?.success() {
        return Err(invalid.into());
    }
    let mut plist = tempfile::NamedTempFile::new().map_err(|_| invalid)?;
    std::io::Write::write_all(&mut plist, &bytes).map_err(|_| invalid)?;
    let field = |key: &str| -> Result<String, String> {
        let output = Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw"])
            .arg(plist.path())
            .output()
            .map_err(|_| invalid)?;
        if !output.status.success() {
            return Err(invalid.into());
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().into())
    };
    let version = field("CFBundleShortVersionString")?;
    if field("CFBundleIdentifier")? != "app.malimana.desktop"
        || !regex::Regex::new(r"^[0-9]{1,8}\.[0-9]{1,8}\.[0-9]{1,8}$")
            .unwrap()
            .is_match(&version)
    {
        return Err(invalid.into());
    }
    Ok(version)
}
#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires a packaged macOS ZIP"]
    fn reads_packaged_version() {
        let path = std::env::var_os("MALIMANA_TEST_ZIP").unwrap();
        assert_eq!(
            super::version(std::path::Path::new(&path)).unwrap(),
            env!("CARGO_PKG_VERSION")
        );
    }
}
