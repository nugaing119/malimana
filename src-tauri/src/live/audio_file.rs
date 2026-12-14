//! Opt-in audio is independent of caption storage, autosave and the ASR queue.
use super::{AudioInput, CaptureSource, SendEvent, SubtitleEvent};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

const RATE: usize = 16_000;
const WRITE_ERROR: &str = "M4A를 저장하지 못했습니다. 폴더 권한과 여유 공간을 확인하세요.";

struct Block {
    segment: u64,
    input: AudioInput,
    received: Instant,
    samples: Vec<f32>,
    _budget: OwnedSemaphorePermit,
}

#[derive(Clone)]
pub(super) struct Tap {
    tx: mpsc::Sender<Block>,
    budget: Arc<Semaphore>,
    gap: Arc<AtomicBool>,
}

impl Tap {
    fn new() -> (Self, mpsc::Receiver<Block>) {
        let (tx, rx) = mpsc::channel(256);
        (
            Self {
                tx,
                // At most two seconds of mono PCM, or one second per input.
                budget: Arc::new(Semaphore::new(2 * RATE)),
                gap: Arc::default(),
            },
            rx,
        )
    }

    pub(super) fn mark_gap(&self) {
        self.gap.store(true, Ordering::Relaxed);
    }

    pub(super) fn push(&self, segment: u64, input: AudioInput, received: Instant, samples: &[f32]) {
        let Ok(slot) = self.tx.try_reserve() else {
            return self.mark_gap();
        };
        let Ok(budget) = self
            .budget
            .clone()
            .try_acquire_many_owned(samples.len() as u32)
        else {
            return self.mark_gap();
        };
        slot.send(Block {
            segment,
            input,
            received,
            samples: samples.to_vec(),
            _budget: budget,
        });
    }
}

pub(super) struct Recorder {
    pub(super) tap: Tap,
    worker: tokio::task::JoinHandle<Option<PathBuf>>,
}

impl Recorder {
    pub(super) fn start(folder: PathBuf, source: CaptureSource, emit: &SendEvent) -> Self {
        let (tap, rx) = Tap::new();
        // Report disk errors immediately, even during a long session.
        let events = Arc::downgrade(emit);
        let worker = tokio::task::spawn_blocking(move || match write_file(folder, source, rx) {
            Ok(path) => Some(path),
            Err(message) => {
                if let Some(send) = events.upgrade() {
                    send(SubtitleEvent::AudioSaveFailed {
                        message: message.into(),
                    });
                }
                None
            }
        });
        Self { tap, worker }
    }

    pub(super) async fn finish(self, emit: &SendEvent, interrupted: bool) {
        let gap = self.tap.gap.clone();
        drop(self.tap);
        let event = match self.worker.await {
            Ok(Some(path)) => SubtitleEvent::AudioSaved {
                path,
                partial: interrupted || gap.load(Ordering::Relaxed),
            },
            Ok(None) => return,
            _ => SubtitleEvent::AudioSaveFailed {
                message: "녹음 저장을 확인하지 못했습니다. 선택한 폴더에서 파일을 확인하세요."
                    .into(),
            },
        };
        emit(event);
    }
}

// The two devices deliver different block sizes. Place their samples on one
// timeline, retaining a short tail for callbacks arriving in either order.
#[derive(Default)]
struct Mix {
    segment: Option<u64>,
    origin: Option<Instant>,
    written: usize,
    next: [usize; 2],
    tail: Vec<f32>,
}

impl Mix {
    fn flush_tail(
        &mut self,
        mut write: impl FnMut(&[f32]) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        if !self.tail.is_empty() {
            write(&self.tail)?;
            self.tail.clear();
        }
        Ok(())
    }

    fn append(
        &mut self,
        block: &Block,
        mut write: impl FnMut(&[f32]) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        const HOLD: usize = RATE / 4;
        if self.segment != Some(block.segment) {
            self.flush_tail(&mut write)?;
            *self = Self {
                segment: Some(block.segment),
                ..Default::default()
            };
        }
        let lane = block.input.index();
        let len = block.samples.len();
        let origin = *self.origin.get_or_insert_with(|| {
            block.received - Duration::from_secs_f64(len as f64 / RATE as f64)
        });
        let time = (block
            .received
            .saturating_duration_since(origin)
            .as_secs_f64()
            * RATE as f64)
            .round() as usize;
        let timestamp = time.saturating_sub(len);
        let previous = self.next[lane];
        let start = if previous > 0 && timestamp.abs_diff(previous) < RATE / 10 {
            previous
        } else {
            timestamp.max(previous)
        }
        .max(self.written);
        // No callbacks from either device for a long interval. Keep allocation bounded.
        if start > self.written + self.tail.len() + RATE {
            self.flush_tail(&mut write)?;
            self.written = start;
        }
        self.next[lane] = start + len;
        let offset = start - self.written;
        self.tail.resize(self.tail.len().max(offset + len), 0.);
        for (dst, src) in self.tail[offset..].iter_mut().zip(&block.samples) {
            *dst += src * 0.5;
        }
        let count = self.tail.len().saturating_sub(HOLD);
        if count != 0 {
            write(&self.tail[..count])?;
            self.tail.drain(..count);
            self.written += count;
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn write_file(
    folder: PathBuf,
    source: CaptureSource,
    mut rx: mpsc::Receiver<Block>,
) -> Result<PathBuf, &'static str> {
    use std::{
        ffi::{c_char, c_void, CString},
        os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    };
    extern "C" {
        fn malimana_m4a_open(path: *const c_char) -> *mut c_void;
        fn malimana_m4a_write(file: *mut c_void, data: *const f32, count: u32) -> i32;
        fn malimana_m4a_close(file: *mut c_void) -> i32;
    }
    let tmp = tempfile::Builder::new()
        .prefix(".Malimana-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in(&folder)
        .map_err(|_| WRITE_ERROR)?;
    let path = tmp.path().join("audio.m4a");
    let name = CString::new(path.as_os_str().as_bytes()).map_err(|_| WRITE_ERROR)?;
    let file = unsafe { malimana_m4a_open(name.as_ptr()) };
    if file.is_null() {
        return Err(WRITE_ERROR);
    }
    let write = |pcm: &[f32]| {
        if unsafe { malimana_m4a_write(file, pcm.as_ptr(), pcm.len() as u32) } != 0 {
            return Err(WRITE_ERROR);
        }
        Ok(())
    };
    let mut mix = Mix::default();
    let mut started = None;
    let result = (|| {
        while let Some(block) = rx.blocking_recv() {
            started.get_or_insert_with(local_date);
            if matches!(source, CaptureSource::Both) {
                mix.append(&block, write)?;
            } else {
                write(&block.samples)?;
            }
        }
        mix.flush_tail(write)
    })();
    let status = unsafe { malimana_m4a_close(file) };
    result?;
    let date = started.ok_or("입력된 소리가 없어 녹음 파일을 만들지 않았습니다.")?;
    if status != 0 {
        return Err(WRITE_ERROR);
    }
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
        .map_err(|_| WRITE_ERROR)?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let output = folder.join(format!("Malimana_{date}_{}.m4a", &id[..8]));
    tempfile::TempPath::try_from_path(path)
        .map_err(|_| WRITE_ERROR)?
        .persist_noclobber(&output)
        .map_err(|_| WRITE_ERROR)?;
    Ok(output)
}

#[cfg(target_os = "macos")]
fn local_date() -> String {
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut t);
        format!(
            "{:04}-{:02}-{:02}_{:02}{:02}{:02}",
            t.tm_year + 1900,
            t.tm_mon + 1,
            t.tm_mday,
            t.tm_hour,
            t.tm_min,
            t.tm_sec
        )
    }
}

#[cfg(not(target_os = "macos"))]
fn write_file(
    _: PathBuf,
    _: CaptureSource,
    _: mpsc::Receiver<Block>,
) -> Result<PathBuf, &'static str> {
    Err("M4A 녹음은 macOS에서 지원합니다.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalled_disk_bounds_pcm_and_marks_loss_without_waiting() {
        let (tap, mut rx) = Tap::new();
        for _ in 0..100 {
            tap.push(1, AudioInput::System, Instant::now(), &[0.; 8000]);
        }
        assert_eq!(rx.len(), 4);
        assert!(tap.gap.load(Ordering::Relaxed));
        drop(rx.try_recv().unwrap());
        assert_eq!(tap.budget.available_permits(), 8000);
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn missing_folder_and_empty_input_never_report_success() {
        let folder = tempfile::tempdir().unwrap();
        let (tx, mut events) = mpsc::unbounded_channel();
        let emit: SendEvent = Arc::new(move |event| tx.send(event).is_ok());
        let invalid = Recorder::start(folder.path().join("missing"), CaptureSource::System, &emit);
        assert!(matches!(
            events.recv().await,
            Some(SubtitleEvent::AudioSaveFailed { .. })
        ));
        invalid.finish(&emit, false).await;
        let empty = Recorder::start(folder.path().into(), CaptureSource::Microphone, &emit);
        empty.finish(&emit, false).await;
        assert!(matches!(
            events.try_recv(),
            Ok(SubtitleEvent::AudioSaveFailed { .. })
        ));
        assert!(events.try_recv().is_err());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn combined_file_contains_both_tones_once_and_flags_known_loss() {
        let folder = tempfile::tempdir().unwrap();
        let (tx, mut events) = mpsc::unbounded_channel();
        let emit: SendEvent = Arc::new(move |event| tx.send(event).is_ok());
        let file = Recorder::start(folder.path().into(), CaptureSource::Both, &emit);
        let start = Instant::now();
        let tone = |i: usize, frequency: f32| {
            (std::f32::consts::TAU * i as f32 * frequency / RATE as f32).sin()
        };
        for frame in 0..40 {
            for (input, hz) in [(AudioInput::System, 440.), (AudioInput::Microphone, 880.)] {
                let samples: Vec<_> = (0..320).map(|i| tone(frame * 320 + i, hz) * 0.5).collect();
                file.tap.push(
                    1,
                    input,
                    start + Duration::from_millis(20 * frame as u64),
                    &samples,
                );
            }
        }
        assert!(!file.tap.gap.load(Ordering::Relaxed));
        file.tap.mark_gap();
        file.finish(&emit, false).await;
        let SubtitleEvent::AudioSaved {
            path,
            partial: true,
        } = events.try_recv().unwrap()
        else {
            panic!("missing partial audio receipt")
        };
        let decoded = folder.path().join("mix.wav");
        assert!(std::process::Command::new("/usr/bin/afconvert")
            .args(["-f", "WAVE", "-d", "LEI16"])
            .arg(path)
            .arg(&decoded)
            .status()
            .unwrap()
            .success());
        let mut wav = hound::WavReader::open(decoded).unwrap();
        assert_eq!(wav.duration(), 12800);
        let samples: Vec<_> = wav
            .samples::<i16>()
            .map(|s| s.unwrap() as f32 / 32768.)
            .collect();
        for hz in [440., 880.] {
            let energy = samples
                .iter()
                .enumerate()
                .map(|(i, y)| tone(i, hz) * y)
                .sum::<f32>()
                .abs()
                / samples.len() as f32;
            assert!(energy > 0.05, "missing {hz}Hz");
        }
    }

    #[test]
    fn mix_overlaps_inputs_and_excludes_pause() {
        let (tap, mut rx) = Tap::new();
        let start = Instant::now();
        tap.push(1, AudioInput::System, start, &[0.8; 320]);
        tap.push(1, AudioInput::Microphone, start, &[0.2; 320]);
        tap.push(
            2,
            AudioInput::System,
            start + Duration::from_secs(3600),
            &[0.4; 160],
        );
        let mut mix = Mix::default();
        let mut output = Vec::new();
        while let Ok(block) = rx.try_recv() {
            mix.append(&block, |pcm| {
                output.extend_from_slice(pcm);
                Ok(())
            })
            .unwrap();
        }
        output.extend(mix.tail);
        assert_eq!(&output[..320], &[0.5; 320]);
        assert_eq!(&output[320..], &[0.2; 160]);
    }
}
