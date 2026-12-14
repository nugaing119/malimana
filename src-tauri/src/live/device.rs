use super::LiveEngine;
use serde::Serialize;
use std::sync::OnceLock;

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Device {
    chip: Option<String>,
    memory_gb: Option<u64>,
    os_version: Option<String>,
}

pub(super) fn current() -> &'static Device {
    static DEVICE: OnceLock<Device> = OnceLock::new();
    DEVICE.get_or_init(detect)
}

#[cfg(target_os = "macos")]
fn detect() -> Device {
    fn read(key: &str) -> Option<String> {
        let output = std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", key])
            .output()
            .ok()?;
        let value = String::from_utf8(output.stdout).ok()?.trim().to_owned();
        (output.status.success() && !value.is_empty()).then_some(value)
    }
    Device {
        chip: read("machdep.cpu.brand_string"),
        memory_gb: read("hw.memsize")
            .and_then(|v| v.parse::<u64>().ok())
            .map(|bytes| bytes >> 30)
            .filter(|gb| *gb > 0),
        os_version: read("kern.osproductversion"),
    }
}

#[cfg(not(target_os = "macos"))]
fn detect() -> Device {
    Device::default()
}

impl Device {
    pub(super) fn recommended(&self) -> LiveEngine {
        match self.memory_gb {
            Some(1..=8) => LiveEngine::WhisperTurboQ5,
            _ => LiveEngine::WhisperTurboFp16,
        }
    }

    pub(super) fn automatic(&self, fp16: bool, q5: bool, small: bool) -> LiveEngine {
        match (fp16, q5, small) {
            (true, false, _) => LiveEngine::WhisperTurboFp16,
            (false, true, _) => LiveEngine::WhisperTurboQ5,
            (false, false, true) => LiveEngine::WhisperSmall,
            _ => self.recommended(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use LiveEngine::*;

    #[test]
    fn automatic_uses_installed_weights_before_suggesting_a_download() {
        for (memory_gb, preferred) in [
            (Some(8), WhisperTurboQ5),
            (Some(16), WhisperTurboFp16),
            (Some(24), WhisperTurboFp16),
            (None, WhisperTurboFp16),
        ] {
            let device = Device {
                memory_gb,
                ..Default::default()
            };
            assert_eq!(device.automatic(true, true, true), preferred);
            assert_eq!(device.automatic(false, false, false), preferred);
            assert_eq!(device.automatic(false, true, true), WhisperTurboQ5);
            assert_eq!(device.automatic(true, false, false), WhisperTurboFp16);
            assert_eq!(device.automatic(false, false, true), WhisperSmall);
        }
    }
}
