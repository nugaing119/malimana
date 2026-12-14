use malimana::live::LiveTranslation;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{AppHandle, Manager};

#[derive(Default)]
pub(super) struct CloseHandler(AtomicBool);

pub(super) fn request(app: &AppHandle) {
    if app.state::<CloseHandler>().0.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    let live = app.state::<Arc<LiveTranslation>>().inner().clone();
    tauri::async_runtime::spawn(async move {
        live.shutdown().await;
        app.exit(0);
    });
}

#[cfg(target_os = "macos")]
pub(super) fn install_quit_guard(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    extern "C" {
        fn malimana_install_quit_guard(window: *mut std::ffi::c_void) -> bool;
    }
    let window = app
        .get_webview_window("main")
        .ok_or("main window missing")?;
    // Tauri setup runs on AppKit's main thread. The bridge keeps a weak window reference.
    if unsafe { malimana_install_quit_guard(window.ns_window()?) } {
        Ok(())
    } else {
        Err("macOS 종료 확인을 초기화하지 못했습니다.".into())
    }
}
