use malimana::live::LiveTranslation;
use std::sync::{Arc, OnceLock, Weak};

static LIVE: OnceLock<Weak<LiveTranslation>> = OnceLock::new();

extern "C" fn pause() {
    if let Some(live) = LIVE.get().and_then(Weak::upgrade) {
        live.pause_for_sleep();
    }
}

pub(super) fn observe(live: &Arc<LiveTranslation>) {
    extern "C" {
        fn malimana_observe_power(callback: extern "C" fn());
    }
    if LIVE.set(Arc::downgrade(live)).is_ok() {
        unsafe { malimana_observe_power(pause) };
    }
}
