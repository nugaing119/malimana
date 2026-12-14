use super::{AudioInput, AudioPacket, CaptureSource, SendEvent, SessionControl, SubtitleEvent};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};
use tokio::sync::{mpsc, oneshot};

#[cfg(target_os = "macos")]
struct Route {
    token: u64,
    source: CaptureSource,
    ready: bool,
    control: tokio::sync::watch::Receiver<SessionControl>,
    audio: Option<mpsc::Sender<AudioPacket>>,
    tap: Option<super::audio_file::Tap>,
    status: mpsc::Sender<i32>,
    stopped: Option<oneshot::Sender<i32>>,
    overflow: Arc<AtomicBool>,
    levels: Arc<InputLevels>,
}

#[cfg(target_os = "macos")]
static ROUTE: Mutex<Option<Route>> = Mutex::new(None);
#[cfg(target_os = "macos")]
static DROPPED_CAPTURE: AtomicU64 = AtomicU64::new(0);

// Each capture segment gets fresh accumulators. The device callback only records
// peak block power. IPC and decibel conversion stay off the audio thread.
#[derive(Default)]
pub(super) struct InputLevels([AtomicU32; 2]);

impl InputLevels {
    fn observe(&self, input: AudioInput, samples: &[f32]) {
        let power = samples.iter().map(|v| v * v).sum::<f32>() / samples.len() as f32;
        if power.is_finite() {
            // Nonnegative IEEE floats have the same ordering as their bit patterns.
            self.0[input.index()].fetch_max(power.to_bits(), Ordering::Relaxed);
        }
    }

    fn take(&self, input: AudioInput) -> u8 {
        let power = f32::from_bits(self.0[input.index()].swap(0, Ordering::Relaxed));
        // Map -54 .. 0 dBFS to a 0 .. 100 meter, treating quieter blocks as silence.
        ((10.0 * power.log10() + 54.0) * (100.0 / 54.0)).clamp(0.0, 100.0) as u8
    }

    pub(super) async fn report(&self, emit: &SendEvent) {
        let mut audible = [false; 2];
        let mut timer = tokio::time::interval(std::time::Duration::from_millis(160));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            timer.tick().await;
            for input in AudioInput::ALL {
                let level = self.take(input);
                if level > 0 || audible[input.index()] {
                    emit(SubtitleEvent::InputLevel { input, level });
                }
                audible[input.index()] = level > 0;
            }
        }
    }
}

pub(super) struct Capture {
    token: u64,
    pub(super) audio: mpsc::Receiver<AudioPacket>,
    pub(super) status: mpsc::Receiver<i32>,
    pub(super) overflow: Arc<AtomicBool>,
    pub(super) levels: Arc<InputLevels>,
}

#[cfg(target_os = "macos")]
extern "C" {
    fn malimana_audio_start(token: u64, sources: i32);
    fn malimana_audio_stop(token: u64);
    fn malimana_microphone_blocked() -> bool;
}

pub(super) fn microphone_blocked() -> bool {
    #[cfg(target_os = "macos")]
    return unsafe { malimana_microphone_blocked() };
    #[cfg(not(target_os = "macos"))]
    false
}

impl Capture {
    pub(super) fn start(
        token: u64,
        source: CaptureSource,
        control: tokio::sync::watch::Receiver<SessionControl>,
        tap: Option<super::audio_file::Tap>,
    ) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            let (audio_tx, audio) = mpsc::channel(if matches!(source, CaptureSource::Both) {
                48
            } else {
                24
            });
            let (status_tx, status) = mpsc::channel(4);
            let overflow = Arc::new(AtomicBool::new(false));
            let levels = Arc::new(InputLevels::default());
            let mut slot = ROUTE.lock().unwrap();
            if slot.is_some() {
                return Err("이미 실시간 오디오를 받고 있습니다.".into());
            }
            *slot = Some(Route {
                token,
                source,
                ready: false,
                control,
                audio: Some(audio_tx),
                tap,
                status: status_tx,
                stopped: None,
                overflow: overflow.clone(),
                levels: levels.clone(),
            });
            unsafe { malimana_audio_start(token, source as i32) };
            Ok(Self {
                token,
                audio,
                status,
                overflow,
                levels,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (token, source, control, tap);
            Err("현재 실시간 번역은 macOS에서 지원합니다.".into())
        }
    }
    pub(super) fn token(&self) -> u64 {
        self.token
    }

    pub(super) fn stop_input(token: u64) -> Option<oneshot::Receiver<i32>> {
        #[cfg(target_os = "macos")]
        {
            let mut slot = ROUTE.lock().unwrap();
            let route = slot.as_mut().filter(|route| route.token == token)?;
            route.audio.take()?;
            if let Some(tap) = route.tap.take() {
                if DROPPED_CAPTURE.load(Ordering::Relaxed) == token {
                    tap.mark_gap();
                }
            }
            route.ready = false;
            let (sender, receiver) = oneshot::channel();
            route.stopped = Some(sender);
            unsafe { malimana_audio_stop(token) };
            Some(receiver)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = token;
            None
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        {
            let mut slot = ROUTE.lock().unwrap();
            if slot.as_ref().is_some_and(|route| route.token == self.token) {
                if slot.take().is_some_and(|route| route.audio.is_some()) {
                    unsafe { malimana_audio_stop(self.token) };
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
#[no_mangle]
extern "C" fn malimana_live_input_allowed(token: u64) -> bool {
    ROUTE.lock().unwrap().as_ref().is_some_and(|route| {
        route.token == token
            && route.audio.is_some()
            && *route.control.borrow() == SessionControl::Running
    })
}

#[cfg(target_os = "macos")]
#[no_mangle]
unsafe extern "C" fn malimana_live_samples(
    token: u64,
    source: i32,
    samples: *const f32,
    count: usize,
) {
    if samples.is_null() || !(1..=8192).contains(&count) {
        return;
    }
    let input = match source {
        1 => AudioInput::Microphone,
        2 => AudioInput::System,
        _ => return,
    };
    let Ok(slot) = ROUTE.try_lock() else {
        // Keep the newest affected session, so a late callback from a stopped
        // capture cannot hide a discontinuity in the current session.
        DROPPED_CAPTURE.fetch_max(token, Ordering::Relaxed);
        return;
    };
    let Some(route) = slot.as_ref().filter(|route| {
        route.token == token
            && route.ready
            && route.source as i32 & source != 0
            && *route.control.borrow() == SessionControl::Running
    }) else {
        return;
    };
    if DROPPED_CAPTURE
        .compare_exchange(token, 0, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
    {
        route.overflow.store(true, Ordering::Relaxed);
        if let Some(tap) = &route.tap {
            tap.mark_gap();
        }
    }
    let Some(audio) = &route.audio else { return };
    let permit = audio.clone().try_reserve_owned();
    if permit.is_err() {
        route.overflow.store(true, Ordering::Relaxed);
    }
    let tap = route.tap.clone();
    let levels = route.levels.clone();
    drop(slot);
    let received = Instant::now();
    // AVAudioEngine/ScreenCaptureKit retain the buffer until the callback returns.
    let block = unsafe { std::slice::from_raw_parts(samples, count) };
    if let Ok(permit) = permit {
        let pcm = block.to_vec();
        levels.observe(input, &pcm);
        permit.send(AudioPacket {
            input,
            pcm,
            received,
        });
    }
    // Congestion on either queue must never block the other.
    if let Some(tap) = tap {
        tap.push(token, input, received, block);
    }
}

#[cfg(target_os = "macos")]
#[no_mangle]
extern "C" fn malimana_live_status(token: u64, status: i32) {
    if let Some(route) = ROUTE
        .lock()
        .unwrap()
        .as_mut()
        .filter(|route| route.token == token && route.audio.is_some())
    {
        if status == 0 {
            route.ready = true;
        }
        let _ = route.status.try_send(status);
    }
}

#[cfg(target_os = "macos")]
#[no_mangle]
extern "C" fn malimana_live_stopped(token: u64, status: i32) {
    let mut slot = ROUTE.lock().unwrap();
    if slot
        .as_ref()
        .is_some_and(|route| route.token == token && route.audio.is_none())
    {
        if let Some(stopped) = slot.take().and_then(|route| route.stopped) {
            let _ = stopped.send(status);
        }
    }
}

pub(super) fn capture_error(status: Option<i32>, emit: &SendEvent) -> String {
    let denied = match status {
        Some(1) => Some(AudioInput::Microphone),
        Some(2) => Some(AudioInput::System),
        _ => None,
    };
    if let Some(input) = denied {
        emit(SubtitleEvent::PermissionRequired { input });
    }
    match status {
        Some(1) => "시스템 설정의 개인정보 보호 및 보안 → 마이크에서 Malimana를 허용해 주세요.",
        Some(2) => "시스템 설정의 개인정보 보호 및 보안 → 화면 및 시스템 오디오 녹음에서 Malimana를 허용한 뒤 앱을 다시 열어 주세요.",
        Some(4) => "시스템 소리 캡처에는 macOS 13 이상이 필요합니다.",
        Some(5) => "오디오 장치가 변경되었거나 캡처가 중단됐습니다. 입력을 확인하고 다시 시작해 주세요.",
        _ => "선택한 오디오 입력을 열지 못했습니다.",
    }.into()
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn input_meter_tracks_independent_peaks_and_resets_to_silence() {
        let levels = InputLevels::default();
        levels.observe(AudioInput::Microphone, &[0.1, -0.1]);
        levels.observe(AudioInput::Microphone, &[0.0001; 320]);
        levels.observe(AudioInput::System, &[0.0; 320]);
        assert_eq!(levels.take(AudioInput::System), 0);
        assert_eq!(levels.take(AudioInput::Microphone), 62);
        assert_eq!(levels.take(AudioInput::Microphone), 0);
    }

    #[test]
    fn permission_status_names_the_blocked_input() {
        let denied = Arc::new(Mutex::new(Vec::new()));
        let recorded = denied.clone();
        let emit: SendEvent = Arc::new(move |event| {
            if let SubtitleEvent::PermissionRequired { input } = event {
                recorded.lock().unwrap().push(input);
            }
            true
        });
        for status in [Some(1), Some(2), Some(3), Some(5), None] {
            capture_error(status, &emit);
        }
        assert_eq!(
            denied.lock().unwrap().as_slice(),
            [AudioInput::Microphone, AudioInput::System]
        );
    }

    #[test]
    fn capture_only_delivers_the_selected_inputs_after_ready() {
        let samples = [0.1; 320];
        for (selection, expected) in [
            (CaptureSource::Microphone, vec![AudioInput::Microphone]),
            (CaptureSource::System, vec![AudioInput::System]),
            (
                CaptureSource::Both,
                vec![AudioInput::Microphone, AudioInput::System],
            ),
        ] {
            let (audio, mut packets) = mpsc::channel(4);
            let (status, _statuses) = mpsc::channel(4);
            let (control, receiver) = tokio::sync::watch::channel(SessionControl::Running);
            *ROUTE.lock().unwrap() = Some(Route {
                token: 123,
                source: selection,
                ready: false,
                control: receiver,
                audio: Some(audio),
                tap: None,
                status,
                stopped: None,
                overflow: Arc::new(AtomicBool::new(false)),
                levels: Arc::default(),
            });
            unsafe {
                malimana_live_samples(123, 1, samples.as_ptr(), samples.len());
            }
            assert!(packets.try_recv().is_err());
            malimana_live_status(123, 0);
            if matches!(selection, CaptureSource::Both) {
                let held = ROUTE.lock().unwrap();
                let overflow = held.as_ref().unwrap().overflow.clone();
                unsafe {
                    malimana_live_samples(123, 1, samples.as_ptr(), samples.len());
                }
                drop(held);
                unsafe {
                    malimana_live_samples(123, 1, samples.as_ptr(), samples.len());
                }
                assert!(overflow.load(Ordering::Relaxed));
                assert_eq!(packets.try_recv().unwrap().input, AudioInput::Microphone);
            }
            unsafe {
                malimana_live_samples(124, 1, samples.as_ptr(), samples.len());
                for source in AudioInput::ALL {
                    malimana_live_samples(123, source as i32, samples.as_ptr(), samples.len());
                }
            }
            let mut observed = Vec::new();
            while let Ok(packet) = packets.try_recv() {
                observed.push(packet.input);
            }
            assert_eq!(observed, expected);
            control.send_replace(SessionControl::SleepRequested);
            assert!(!malimana_live_input_allowed(123));
            malimana_live_status(123, 0);
            unsafe {
                malimana_live_samples(123, 1, samples.as_ptr(), samples.len());
            }
            assert!(packets.try_recv().is_err());
            let mut stopped = Capture::stop_input(123).unwrap();
            unsafe {
                malimana_live_samples(123, 1, samples.as_ptr(), samples.len());
            }
            assert!(matches!(
                packets.try_recv(),
                Err(mpsc::error::TryRecvError::Disconnected)
            ));
            malimana_live_stopped(124, 0);
            assert!(matches!(
                stopped.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            ));
            malimana_live_stopped(123, 0);
            assert_eq!(stopped.try_recv().unwrap(), 0);
        }
    }
}
