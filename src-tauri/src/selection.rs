use serde::Serialize;
use std::{path::PathBuf, sync::Arc};

#[cfg(target_os = "macos")]
use malimana::{Direction, TranslationRequest};
#[cfg(target_os = "macos")]
use std::{
    io::Write,
    slice, str,
    sync::{Mutex, OnceLock},
};
#[cfg(target_os = "macos")]
use tokio::sync::watch;

#[derive(Serialize)]
pub(super) struct SelectionStatus {
    supported: bool,
    enabled: bool,
    trusted: bool,
    monitoring: bool,
}

pub(super) struct SelectionTranslation {
    #[cfg(target_os = "macos")]
    preference: PathBuf,
    #[cfg(target_os = "macos")]
    state: Mutex<SelectionState>,
}

#[cfg(target_os = "macos")]
struct SelectionState {
    enabled: bool,
    monitoring: bool,
}

#[cfg(target_os = "macos")]
#[repr(i32)]
enum DisplayState {
    Loading,
    Result,
    Error,
    Original,
    OriginalCopyOnly,
}

#[cfg(target_os = "macos")]
enum SelectionAction {
    ShowOriginal { can_translate: bool },
    Translate(Direction),
    TooLong,
}

#[cfg(target_os = "macos")]
struct SelectedText {
    generation: u64,
    request: TranslationRequest,
}

#[cfg(target_os = "macos")]
static REQUESTS: OnceLock<watch::Sender<Option<SelectedText>>> = OnceLock::new();

#[cfg(target_os = "macos")]
extern "C" {
    fn malimana_selection_trusted() -> bool;
    fn malimana_selection_set_enabled(enabled: bool, prompt: bool) -> bool;
    fn malimana_selection_show(generation: u64, text: *const u8, len: usize, state: i32);
}

impl SelectionTranslation {
    pub(super) fn new(core: Arc<malimana::AppCore>, preference: PathBuf) -> Self {
        #[cfg(target_os = "macos")]
        {
            let (requests, mut selected) = watch::channel(None::<SelectedText>);
            if REQUESTS.set(requests).is_ok() {
                tauri::async_runtime::spawn(async move {
                    while selected.changed().await.is_ok() {
                        loop {
                            let job = selected.borrow_and_update().as_ref().map(|item| {
                                (
                                    item.generation,
                                    TranslationRequest {
                                        text: item.request.text.clone(),
                                        direction: item.request.direction,
                                    },
                                )
                            });
                            let Some((generation, request)) = job else {
                                break;
                            };
                            tokio::select! {
                                biased;
                                changed = selected.changed() => {
                                    if changed.is_err() { return; }
                                }
                                result = core.translate_selection_with_notice(request, |cloud| {
                                    if cloud {
                                        show(generation, "선택한 텍스트를 OpenAI로 전송합니다.", DisplayState::Loading);
                                    }
                                }) => {
                                    match result {
                                        Ok(result) => show(generation, &result.translation, DisplayState::Result),
                                        Err(error) => show(generation, error.message(), DisplayState::Error),
                                    }
                                    break;
                                }
                            }
                        }
                    }
                });
            }
            let enabled = std::fs::read_to_string(&preference).ok().as_deref() == Some("on");
            let monitoring = enabled && unsafe { malimana_selection_set_enabled(true, false) };
            Self {
                preference,
                state: Mutex::new(SelectionState {
                    enabled,
                    monitoring,
                }),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (core, preference);
            Self {}
        }
    }

    pub(super) fn status(&self) -> SelectionStatus {
        #[cfg(target_os = "macos")]
        {
            let trusted = unsafe { malimana_selection_trusted() };
            let mut state = self.state.lock().unwrap();
            if !trusted && state.monitoring {
                unsafe { malimana_selection_set_enabled(false, false) };
                state.monitoring = false;
            }
            if state.enabled && trusted && !state.monitoring {
                state.monitoring = unsafe { malimana_selection_set_enabled(true, false) };
            }
            SelectionStatus {
                supported: true,
                enabled: state.enabled,
                trusted,
                monitoring: trusted && state.monitoring,
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            SelectionStatus {
                supported: false,
                enabled: false,
                trusted: false,
                monitoring: false,
            }
        }
    }

    pub(super) fn change(&self, value: bool) -> Result<SelectionStatus, String> {
        #[cfg(target_os = "macos")]
        {
            let mut state = self.state.lock().unwrap();
            if value {
                write_preference(&self.preference)?;
            } else {
                unsafe { malimana_selection_set_enabled(false, false) };
                state.enabled = false;
                state.monitoring = false;
                if std::fs::remove_file(&self.preference)
                    .is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound)
                {
                    return Err("이번 실행에서 드래그 번역을 껐습니다. 다음 실행의 설정을 저장하지 못했습니다.".into());
                }
                return Ok(SelectionStatus {
                    supported: true,
                    enabled: false,
                    trusted: unsafe { malimana_selection_trusted() },
                    monitoring: false,
                });
            }
            state.enabled = true;
            state.monitoring = unsafe { malimana_selection_set_enabled(true, true) };
            let trusted = unsafe { malimana_selection_trusted() };
            if trusted && !state.monitoring {
                return Err("드래그 번역에 필요한 선택 감지를 시작하지 못했습니다.".into());
            }
            Ok(SelectionStatus {
                supported: true,
                enabled: true,
                trusted,
                monitoring: trusted && state.monitoring,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = value;
            Err("드래그 즉시 번역은 macOS에서 지원합니다.".into())
        }
    }

    pub(super) fn stop(&self) {
        #[cfg(target_os = "macos")]
        unsafe {
            malimana_selection_set_enabled(false, false);
        }
    }
}

#[cfg(target_os = "macos")]
fn write_preference(path: &std::path::Path) -> Result<(), String> {
    let write = || -> std::io::Result<()> {
        let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
        std::fs::create_dir_all(parent)?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        temporary.write_all(b"on")?;
        temporary.persist(path)?;
        Ok(())
    };
    write().map_err(|_| "드래그 번역 설정을 저장하지 못했습니다.".into())
}

#[cfg(target_os = "macos")]
fn show(generation: u64, text: &str, state: DisplayState) {
    // AppKit copies these UTF-8 bytes before returning.
    unsafe { malimana_selection_show(generation, text.as_ptr(), text.len(), state as i32) };
}

#[cfg(target_os = "macos")]
fn selection_action(text: &str, translate_korean: bool) -> Option<SelectionAction> {
    let korean = text.chars().any(|ch| {
        matches!(
            ch,
            '\u{1100}'..='\u{11ff}'
                | '\u{302e}'..='\u{302f}'
                | '\u{3131}'..='\u{318e}'
                | '\u{a960}'..='\u{a97c}'
                | '가'..='힣'
                | '\u{d7b0}'..='\u{d7c6}'
                | '\u{d7cb}'..='\u{d7fb}'
                | '\u{ffa0}'..='\u{ffdc}'
        )
    });
    let direction = if korean {
        Direction::KoreanToEnglish
    } else if text.chars().any(|ch| ch.is_ascii_alphabetic()) {
        Direction::EnglishToKorean
    } else {
        return None;
    };
    let can_translate = text.chars().nth(2000).is_none();
    if korean && !translate_korean {
        Some(SelectionAction::ShowOriginal { can_translate })
    } else if can_translate {
        Some(SelectionAction::Translate(direction))
    } else {
        Some(SelectionAction::TooLong)
    }
}

#[cfg(target_os = "macos")]
#[no_mangle]
extern "C" fn malimana_selection_request(
    generation: u64,
    text: *const u8,
    len: usize,
    translate_korean: bool,
) {
    let Some(requests) = REQUESTS.get() else {
        return;
    };
    if text.is_null() {
        requests.send_replace(None);
        return;
    }
    // The AppKit caller owns these len UTF-8 bytes during the callback.
    let Ok(original) = str::from_utf8(unsafe { slice::from_raw_parts(text, len) }) else {
        return;
    };
    let text = original.trim();
    let Some(action) = selection_action(text, translate_korean) else {
        return;
    };
    let direction = match action {
        SelectionAction::ShowOriginal { can_translate } => {
            let state = if can_translate {
                DisplayState::Original
            } else {
                DisplayState::OriginalCopyOnly
            };
            show(generation, original, state);
            return;
        }
        SelectionAction::Translate(direction) => direction,
        SelectionAction::TooLong => {
            show(
                generation,
                "2,000자 이하로 선택해 주세요.",
                DisplayState::Error,
            );
            return;
        }
    };
    show(generation, "", DisplayState::Loading);
    requests.send_replace(Some(SelectedText {
        generation,
        request: TranslationRequest {
            text: text.to_owned(),
            direction,
        },
    }));
}

#[tauri::command]
pub(super) fn selection_status(state: tauri::State<'_, SelectionTranslation>) -> SelectionStatus {
    state.status()
}

#[tauri::command]
pub(super) fn set_selection_translation(
    state: tauri::State<'_, SelectionTranslation>,
    enabled: bool,
) -> Result<SelectionStatus, String> {
    state.change(enabled)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::{selection_action, SelectionAction};
    use malimana::Direction;

    #[test]
    fn korean_selection_offers_the_original_until_translation_is_requested() {
        assert!(matches!(
            selection_action("오늘 12:30에 출발합니다.", false),
            Some(SelectionAction::ShowOriginal {
                can_translate: true
            })
        ));
        assert!(matches!(
            selection_action("오늘 12:30에 출발합니다.", true),
            Some(SelectionAction::Translate(Direction::KoreanToEnglish))
        ));
        assert!(matches!(
            selection_action("ﾡￂ abc", false),
            Some(SelectionAction::ShowOriginal {
                can_translate: true
            })
        ));
    }

    #[test]
    fn korean_selection_can_be_copied_above_the_translation_limit() {
        let text = "가".repeat(2001);
        assert!(matches!(
            selection_action(&text, false),
            Some(SelectionAction::ShowOriginal {
                can_translate: false
            })
        ));
        assert!(matches!(
            selection_action(&text, true),
            Some(SelectionAction::TooLong)
        ));
    }

    #[test]
    fn english_selection_translates_immediately() {
        assert!(matches!(
            selection_action("Check the translation", false),
            Some(SelectionAction::Translate(Direction::EnglishToKorean))
        ));
        assert!(matches!(
            selection_action("Process 1 250 items before noon.", false),
            Some(SelectionAction::Translate(Direction::EnglishToKorean))
        ));
        assert!(selection_action("123 •••", false).is_none());
    }
}
