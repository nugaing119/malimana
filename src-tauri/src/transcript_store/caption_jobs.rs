//! Serialize live recording, refinement and translation repair.
use std::sync::{Arc, Mutex};
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};

/// The live worker holds this permit through drain, autosave and model teardown.
/// A new capture cancels post-processing and waits for the worker to exit.
pub struct CaptionJobs {
    slot: Arc<Semaphore>,
    current: Mutex<Option<(String, watch::Sender<bool>)>>,
}

impl Default for CaptionJobs {
    fn default() -> Self {
        Self {
            slot: Arc::new(Semaphore::new(1)),
            current: Mutex::default(),
        }
    }
}

pub struct CaptionJob<'a> {
    owner: &'a CaptionJobs,
    _slot: OwnedSemaphorePermit,
    pub cancel: watch::Receiver<bool>,
}

impl Drop for CaptionJob<'_> {
    fn drop(&mut self) {
        self.owner.current.lock().unwrap().take();
    }
}

impl CaptionJobs {
    pub fn exclusive(&self) -> Result<OwnedSemaphorePermit, String> {
        self.slot
            .clone()
            .try_acquire_owned()
            .map_err(|_| "진행 중인 자막·정밀 번역 작업을 마친 뒤 다시 시도해 주세요.".into())
    }

    pub fn postprocess(&self, id: String) -> Result<CaptionJob<'_>, String> {
        let mut current = self.current.lock().unwrap();
        let slot = self.exclusive()?;
        let (stop, cancel) = watch::channel(false);
        *current = Some((id, stop));
        Ok(CaptionJob {
            owner: self,
            _slot: slot,
            cancel,
        })
    }

    pub fn cancel(&self, id: &str) {
        if let Some((_, stop)) = self
            .current
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(key, _)| key == id)
        {
            stop.send_replace(true);
        }
    }

    pub async fn shutdown(&self) {
        if let Some((_, stop)) = self.current.lock().unwrap().as_ref() {
            stop.send_replace(true);
        }
        let _ = self.slot.acquire().await;
    }

    pub async fn live(&self) -> Result<OwnedSemaphorePermit, String> {
        {
            let current = self.current.lock().unwrap();
            if let Some((_, stop)) = current.as_ref() {
                stop.send_replace(true);
            } else {
                return self.exclusive();
            }
        }
        self.slot
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| "앱이 종료 중입니다.".into())
    }
}
