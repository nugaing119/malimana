//! A name is always relative to a folder chosen by the user. Publish once
//! without replacing a file, including when another export wins the race.
use std::{
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
};
use unicode_normalization::UnicodeNormalization;

pub fn filename(stem: &str, extension: &str) -> Result<String, String> {
    let stem: String = stem.trim().nfc().collect();
    if !matches!(extension, "txt" | "json" | "docx" | "pdf" | "md")
        || stem.is_empty()
        || stem.starts_with('.')
        || stem.ends_with('.')
        || stem.len() > 200
        || stem.chars().any(forbidden)
    {
        return Err("파일 이름에서 경로·특수문자를 빼고 200바이트 이내로 입력하세요.".into());
    }
    let device = stem
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    if matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (device.len() == 4
            && (device.starts_with("COM") || device.starts_with("LPT"))
            && matches!(device.as_bytes()[3], b'1'..=b'9'))
    {
        return Err("다른 파일 이름을 입력하세요.".into());
    }
    Ok(format!("{stem}.{extension}"))
}

fn forbidden(c: char) -> bool {
    c.is_control()
        || r#"<>:"/\|?*"#.contains(c)
        || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}')
}

pub fn write_document(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    publish(path, |out| out.write_all(bytes))
}

pub(crate) fn publish(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let invalid = io::ErrorKind::InvalidInput;
    let folder = path.parent().ok_or(invalid)?;
    let stem = path.file_stem().and_then(|v| v.to_str()).ok_or(invalid)?;
    let extension = path.extension().and_then(|v| v.to_str()).ok_or(invalid)?;
    let mut temp = tempfile::Builder::new()
        .prefix(".malimana-export-")
        .tempfile_in(folder)?;
    write(temp.as_file_mut())?;
    temp.as_file().sync_all()?;
    let mut candidate = path.to_owned();
    let (base, start) = stem
        .rsplit_once("_사본")
        .and_then(|(base, n)| {
            let n = n.parse::<u32>().ok()?;
            (n >= 2 && !base.is_empty() && n < u32::MAX - 10000).then(|| (base, n + 1))
        })
        .unwrap_or((stem, 2));
    for copy in start..start + 10000 {
        match temp.persist_noclobber(&candidate) {
            Ok(_) => {
                let _ = File::open(folder).and_then(|dir| dir.sync_all());
                return Ok(candidate);
            }
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                temp = e.file;
                candidate = folder.join(format!("{base}_사본{copy}.{extension}"));
            }
            Err(e) => return Err(e.error),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filenames_are_single_components_and_have_fixed_extensions() {
        assert_eq!(filename("  가  ", "pdf").unwrap(), "가.pdf");
        for bad in [
            "",
            "  ",
            ".hidden",
            "..",
            "../a",
            "a/b",
            "a:b",
            "a\\b",
            "NUL",
            "LPT1.txt",
            "a?",
            "a\nfile",
            "end.",
            "bad\u{202e}pdf",
            &"한".repeat(67),
        ] {
            assert!(filename(bad, "docx").is_err(), "{bad}");
        }
        assert!(filename("출력", "../pdf").is_err());
    }
    #[test]
    fn parallel_writes_preserve_every_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("회의_v01.pdf");
        std::fs::write(&path, b"original").unwrap();
        let writers: Vec<_> = (0u8..6)
            .map(|n| {
                let path = path.clone();
                std::thread::spawn(move || {
                    let result = write_document(&path, &[n]).unwrap();
                    assert_eq!(std::fs::read(&result).unwrap(), [n]);
                })
            })
            .collect();
        for writer in writers {
            writer.join().unwrap();
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        for n in 2..=7 {
            assert!(dir.path().join(format!("회의_v01_사본{n}.pdf")).is_file());
        }
        let saved = write_document(&dir.path().join("회의_v01_사본7.pdf"), b"more").unwrap();
        assert_eq!(saved.file_name().unwrap(), "회의_v01_사본8.pdf");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 8);
    }
    #[test]
    fn a_user_copy_suffix_cannot_overflow() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("업무_사본4294967295.md");
        write_document(&path, b"original").unwrap();
        let saved = write_document(&path, b"new").unwrap();
        assert_eq!(saved.file_name().unwrap(), "업무_사본4294967295_사본2.md");
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
    }
    #[cfg(unix)]
    #[test]
    fn do_not_follow_or_replace_links_or_folders() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("회의.txt");
        let outside = dir.path().join("untouched");
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        std::fs::create_dir(dir.path().join("회의_사본2.txt")).unwrap();
        let saved = write_document(&path, b"text").unwrap();
        assert_eq!(saved.file_name().unwrap(), "회의_사본3.txt");
        assert!(path.is_symlink() && !outside.exists());
    }
}
