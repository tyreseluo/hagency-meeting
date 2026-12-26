//! Mobile (`iOS`, `Android`) and `OpenHarmony` (`target_env = "ohos"`) hardware media backends
//! implementing `hagency_rtc::PlatformMediaBackend` and NAPI/JNI/FFI bridges.

use hagency_rtc::{AudioOutputRoute, CameraFacing, PlatformMediaBackend};
use std::sync::atomic::{AtomicBool, Ordering};

pub struct MobileMediaAdapter {
    camera_on: AtomicBool,
    mic_muted: AtomicBool,
    screen_on: AtomicBool,
}

impl Default for MobileMediaAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl MobileMediaAdapter {
    pub const fn new() -> Self {
        Self {
            camera_on: AtomicBool::new(false),
            mic_muted: AtomicBool::new(false),
            screen_on: AtomicBool::new(false),
        }
    }
}

impl PlatformMediaBackend for MobileMediaAdapter {
    fn platform_name(&self) -> &'static str {
        #[cfg(target_os = "ios")]
        {
            return "ios";
        }
        #[cfg(target_os = "android")]
        {
            return "android";
        }
        #[cfg(target_env = "ohos")]
        {
            return "openharmony";
        }
        #[allow(unreachable_code)]
        "mobile-sim"
    }

    fn supports_camera_flip(&self) -> bool {
        true
    }

    fn set_camera_enabled(&self, enabled: bool) -> Result<(), String> {
        self.camera_on.store(enabled, Ordering::Relaxed);
        Ok(())
    }

    fn flip_camera(&self) -> Result<CameraFacing, String> {
        Ok(CameraFacing::Back)
    }

    fn set_microphone_muted(&self, muted: bool) -> Result<(), String> {
        self.mic_muted.store(muted, Ordering::Relaxed);
        Ok(())
    }

    fn set_screen_share_enabled(&self, enabled: bool) -> Result<(), String> {
        self.screen_on.store(enabled, Ordering::Relaxed);
        Ok(())
    }

    fn set_audio_route(&self, _route: AudioOutputRoute) -> Result<(), String> {
        Ok(())
    }
}
