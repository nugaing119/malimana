// In a packaged desktop build the supervisor owns the worker. A pipe is its
// lease on the desktop process and closes even when the desktop is SIGKILLed.
use std::{
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

pub(super) fn bundled_executable() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .filter(|p| p.parent().is_some_and(|d| d.ends_with("Contents/MacOS")))
}

pub fn supervise_worker(mut args: impl Iterator<Item = OsString>) -> i32 {
    let Some(exe) = bundled_executable() else {
        return 2;
    };
    let Some(target) = args.next().map(PathBuf::from) else {
        return 2;
    };
    let asr = exe
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("Resources/engine/asr");
    if target != Path::new("/usr/bin/afconvert")
        && target != asr.join("whisper-cli")
        && target != asr.join("qwen/qwen-asr")
        && target != asr.join("qwen/qwen-asr-language")
        && target != asr.join("qwen/diarize")
        && target != asr.join("cohere/crispasr")
        && target != asr.join("nemotron/bin/nemo-speech")
    {
        return 2;
    }
    let Ok(child) = Command::new(target).args(args).stdin(Stdio::null()).spawn() else {
        return 3;
    };
    let child = Arc::new(Mutex::new(child));
    let on_disconnect = child.clone();
    std::thread::spawn(move || {
        let mut byte = [0];
        while let Err(e) = std::io::stdin().read(&mut byte) {
            if e.kind() != std::io::ErrorKind::Interrupted {
                break;
            }
        }
        let _ = on_disconnect.lock().unwrap().kill();
    });
    loop {
        match child.lock().unwrap().try_wait() {
            Ok(Some(status)) => return status.code().unwrap_or(1),
            Ok(None) => (),
            Err(_) => return 1,
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}
