use serde::{Deserialize, Serialize};
use tauri::{ipc::Channel, AppHandle};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Frame {
    status: String,
    phase: Phase,
    bilingual: bool,
    session_generation: u64,
    caption: Option<Caption>,
    #[serde(default)]
    previous: Vec<Caption>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Idle,
    Preparing,
    Capturing,
    Pausing,
    Paused,
    Resuming,
    Stopping,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Caption {
    sequence: u64,
    finalized: bool,
    source: Option<String>,
    original: String,
    translation: Option<String>,
    translation_error: Option<String>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Action {
    Pause,
    Resume,
    Stop,
    Closed,
    Passthrough,
    Interactive,
    Shielded,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Shortcut {
    Toggle,
    Pause,
    Mouse,
    Bookmark,
    Unavailable,
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::cell::RefCell;

    // AppKit and its callbacks run on the application's main thread.
    thread_local! {
        static SHORTCUTS: RefCell<Option<Channel<Shortcut>>> = const { RefCell::new(None) };
        static CONTROLS: RefCell<Option<Channel<Action>>> = const { RefCell::new(None) };
    }

    extern "C" {
        fn malimana_caption_panel_render(
            id: u32,
            bytes: *const u8,
            len: usize,
            show: bool,
            keyboard_focus: bool,
        );
        fn malimana_caption_panel_hide();
        fn malimana_caption_panel_mouse(id: u32);
        fn malimana_caption_shortcuts_register() -> bool;
        fn malimana_caption_shortcuts_unregister();
    }

    pub(super) fn bind(actions: Channel<Shortcut>) {
        if unsafe { malimana_caption_shortcuts_register() } {
            SHORTCUTS.with(|slot| *slot.borrow_mut() = Some(actions));
        } else {
            let _ = actions.send(Shortcut::Unavailable);
        }
    }

    pub(super) fn unbind(expected: Option<u32>) {
        SHORTCUTS.with(|slot| {
            if expected.is_none() || slot.borrow().as_ref().map(Channel::id) == expected {
                slot.borrow_mut().take();
                unsafe { malimana_caption_shortcuts_unregister() };
            }
        });
    }

    #[no_mangle]
    extern "C" fn malimana_caption_shortcut(key: u32) {
        let action = match key {
            0 => Shortcut::Toggle,
            1 => Shortcut::Pause,
            2 => Shortcut::Mouse,
            3 => Shortcut::Bookmark,
            _ => return,
        };
        if let Some(channel) = SHORTCUTS.with(|slot| slot.borrow().clone()) {
            if channel.send(action).is_err() {
                unbind(Some(channel.id()));
            }
        }
    }

    pub(super) fn mouse(id: u32) {
        if current(id) {
            unsafe { malimana_caption_panel_mouse(id) };
        }
    }

    pub(super) fn open(
        app: AppHandle,
        controls: Channel<Action>,
        frame: Frame,
        keyboard_focus: bool,
    ) -> Result<(), String> {
        let bytes = serde_json::to_vec(&frame).map_err(|e| e.to_string())?;
        app.run_on_main_thread(move || {
            let id = controls.id();
            CONTROLS.with(|slot| *slot.borrow_mut() = Some(controls));
            unsafe {
                malimana_caption_panel_render(id, bytes.as_ptr(), bytes.len(), true, keyboard_focus)
            };
        })
        .map_err(|e| e.to_string())
    }

    pub(super) fn update(app: AppHandle, id: u32, frame: Frame) -> Result<(), String> {
        let bytes = serde_json::to_vec(&frame).map_err(|e| e.to_string())?;
        app.run_on_main_thread(move || {
            if current(id) {
                unsafe {
                    malimana_caption_panel_render(id, bytes.as_ptr(), bytes.len(), false, false)
                };
            }
        })
        .map_err(|e| e.to_string())
    }

    pub(super) async fn close(app: AppHandle, id: u32) -> Result<(), String> {
        let (done, hidden) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            if current(id) {
                hide();
            }
            let _ = done.send(CONTROLS.with(|slot| slot.borrow().is_none()));
        })
        .map_err(|e| e.to_string())?;
        if hidden.await.unwrap_or(false) {
            Ok(())
        } else {
            Err("작은 창을 닫지 못했습니다.".into())
        }
    }

    fn current(id: u32) -> bool {
        CONTROLS.with(|slot| {
            slot.borrow()
                .as_ref()
                .is_some_and(|channel| channel.id() == id)
        })
    }

    pub(super) fn hide() {
        CONTROLS.with(|slot| slot.borrow_mut().take());
        unsafe { malimana_caption_panel_hide() };
    }

    #[no_mangle]
    extern "C" fn malimana_caption_panel_action(id: u32, action: u8) {
        let action = match action {
            0 => Action::Pause,
            1 => Action::Resume,
            2 => Action::Stop,
            3 => Action::Closed,
            4 => Action::Passthrough,
            5 => Action::Interactive,
            6 => Action::Shielded,
            _ => return,
        };
        CONTROLS.with(|slot| {
            let mut slot = slot.borrow_mut();
            let channel = slot.as_ref().filter(|channel| channel.id() == id).cloned();
            if matches!(action, Action::Closed | Action::Shielded) && channel.is_some() {
                slot.take();
            }
            drop(slot);
            if let Some(channel) = channel {
                let _ = channel.send(action);
            }
        });
    }
}

#[tauri::command]
pub(super) fn open_caption_overlay(
    app: AppHandle,
    controls: Channel<Action>,
    frame: Frame,
    keyboard_focus: bool,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return platform::open(app, controls, frame, keyboard_focus);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, controls, frame, keyboard_focus);
        Err("작은 자막 창은 macOS에서 사용할 수 있습니다.".into())
    }
}

#[tauri::command]
pub(super) fn update_caption_overlay(app: AppHandle, id: u32, frame: Frame) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return platform::update(app, id, frame);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, id, frame);
        Ok(())
    }
}

#[tauri::command]
pub(super) async fn close_caption_overlay(app: AppHandle, id: u32) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return platform::close(app, id).await;
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, id);
        Ok(())
    }
}

pub(super) fn reset() {
    #[cfg(target_os = "macos")]
    {
        platform::unbind(None);
        platform::hide();
    }
}

#[tauri::command]
pub(super) fn bind_caption_shortcuts(
    app: AppHandle,
    actions: Channel<Shortcut>,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return app
        .run_on_main_thread(move || platform::bind(actions))
        .map_err(|err| err.to_string());
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, actions);
        Err("Mac에서만 지원합니다.".into())
    }
}

#[tauri::command]
pub(super) fn unbind_caption_shortcuts(app: AppHandle, id: u32) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return app
        .run_on_main_thread(move || platform::unbind(Some(id)))
        .map_err(|err| err.to_string());
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, id);
        Ok(())
    }
}

#[tauri::command]
pub(super) fn toggle_caption_mouse(app: AppHandle, id: u32) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return app
        .run_on_main_thread(move || platform::mouse(id))
        .map_err(|err| err.to_string());
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, id);
        Ok(())
    }
}
