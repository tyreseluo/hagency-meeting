//! Makepad owns device handles and permission prompts. Forward OS enumeration
//! events to update_devices, and read capture_state in the device control loop.
//! Device IDs are opaque (including portal-granted PipeWire node IDs).
use crate::{media::MediaBridge, AudioOutputRoute, DecodedVideoFrame, PlatformMediaBackend};
use hagency_meet_proto::MediaTrackKind;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, RwLock,
};

#[cfg(target_os = "macos")]
const PLATFORM: &str = "macos";
#[cfg(target_os = "windows")]
const PLATFORM: &str = "windows";
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
const PLATFORM: &str = "linux";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    Camera,
    Microphone,
    Speaker,
    Display,
    Window,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
}

/// Commands for an application owning Makepad device handles. Implement on
/// a proxy that dispatches to the platform event loop, never an audio callback.
pub trait DesktopDeviceHost: Send + Sync {
    fn enumerate(&self) -> Result<Vec<Device>, String>;
    fn select(&self, device: &Device) -> Result<(), String>;
    fn capture(&self, track: MediaTrackKind, enabled: bool) -> Result<(), String>;
    fn route(&self, route: AudioOutputRoute) -> Result<(), String>;
}

#[derive(Default)]
pub struct DesktopMediaBackend {
    pub media: Arc<MediaBridge>,
    host: Option<Arc<dyn DesktopDeviceHost>>,
    devices: RwLock<Vec<Device>>,
    route: RwLock<AudioOutputRoute>,
    camera: AtomicBool,
    screen: AtomicBool,
    microphone: AtomicBool,
}

#[cfg(target_os = "macos")]
pub type MacOsMediaBackend = DesktopMediaBackend;
#[cfg(target_os = "windows")]
pub type WindowsMediaBackend = DesktopMediaBackend;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
pub type LinuxMediaBackend = DesktopMediaBackend;

impl DesktopMediaBackend {
    pub fn new(media: Arc<MediaBridge>) -> Self {
        Self {
            media,
            ..Self::default()
        }
    }
    pub fn with_host(
        media: Arc<MediaBridge>,
        host: Arc<dyn DesktopDeviceHost>,
    ) -> Result<Self, String> {
        let devices = host.enumerate()?;
        Ok(Self {
            media,
            host: Some(host),
            devices: RwLock::new(devices),
            ..Self::default()
        })
    }
    /// Opt in to sharing system sound. Stopping a share clears this opt-in.
    pub fn set_screen_audio_enabled(&self, enabled: bool) {
        self.media.set_screen_audio_enabled(enabled);
    }
    /// Supply mono 48 kHz PCM from the platform's system audio capture.
    pub fn push_screen_audio_frame(&self, pcm: &[f32]) {
        self.media.push_screen_audio_frame(pcm);
    }
    pub fn refresh_devices(&self) -> Result<(), String> {
        let host = self
            .host
            .as_ref()
            .ok_or("device enumeration is event-driven")?;
        self.update_devices(host.enumerate()?);
        Ok(())
    }
    pub fn select_device(&self, kind: DeviceKind, id: &str) -> Result<(), String> {
        let device = self
            .devices
            .read()
            .unwrap()
            .iter()
            .find(|d| d.kind == kind && d.id == id)
            .cloned()
            .ok_or("unknown device")?;
        self.host.as_ref().ok_or("no device host")?.select(&device)
    }
    pub fn update_devices(&self, devices: Vec<Device>) {
        *self.devices.write().unwrap() = devices
    }
    pub fn enumerate_devices(&self) -> Vec<Device> {
        self.devices.read().unwrap().clone()
    }
    pub fn screen_share_sources(&self) -> Vec<Device> {
        self.enumerate_devices()
            .into_iter()
            .filter(|d| matches!(d.kind, DeviceKind::Display | DeviceKind::Window))
            .collect()
    }
    pub fn audio_route(&self) -> AudioOutputRoute {
        *self.route.read().unwrap()
    }
    /// Enabled flags in camera, microphone, screen order. All off initially.
    pub fn capture_state(&self) -> [bool; 3] {
        [&self.camera, &self.microphone, &self.screen].map(|s| s.load(Ordering::Acquire))
    }
    pub fn push_local_nv12_frame(&self, mut frame: DecodedVideoFrame) -> bool {
        frame.is_screen_share = false;
        self.camera.load(Ordering::Acquire) && self.media.capture(frame)
    }
    pub fn push_screen_nv12_frame(&self, mut frame: DecodedVideoFrame) -> bool {
        frame.is_screen_share = true;
        self.screen.load(Ordering::Acquire) && self.media.capture(frame)
    }
    pub fn push_mic_pcm_f32(&self, pcm: &[f32]) {
        if self.microphone.load(Ordering::Acquire) {
            self.media.audio.push_mic_pcm_f32(pcm)
        }
    }
    pub fn mix_playback_pcm_f32(&self, pcm: &mut [f32]) {
        self.media.audio.mix_playback_pcm_f32(pcm)
    }
    fn toggle_video(&self, index: usize, flag: &AtomicBool, enabled: bool) -> Result<(), String> {
        let track = if index == 0 {
            MediaTrackKind::Camera
        } else {
            MediaTrackKind::ScreenShare
        };
        // Close the local gate before asking the host to stop, even when it
        // fails to release the device. Open only after permission succeeds.
        if !enabled {
            flag.store(false, Ordering::Release);
        }
        self.media.idr[index].store(true, Ordering::Release);
        if !enabled {
            while self.media.outgoing[index].pop().is_some() {}
        }
        if let Some(host) = &self.host {
            host.capture(track, enabled)?;
        }
        flag.store(enabled, Ordering::Release);
        Ok(())
    }
}
impl PlatformMediaBackend for DesktopMediaBackend {
    fn platform_name(&self) -> &'static str {
        PLATFORM
    }
    fn set_camera_enabled(&self, enabled: bool) -> Result<(), String> {
        self.toggle_video(0, &self.camera, enabled)
    }
    fn set_microphone_muted(&self, muted: bool) -> Result<(), String> {
        if muted {
            self.microphone.store(false, Ordering::Release);
            self.media.audio.clear_mic()
        }
        if let Some(host) = &self.host {
            host.capture(MediaTrackKind::Audio, !muted)?;
        }
        self.microphone.store(!muted, Ordering::Release);
        Ok(())
    }
    fn set_screen_share_enabled(&self, enabled: bool) -> Result<(), String> {
        if !enabled {
            self.set_screen_audio_enabled(false);
        }
        self.toggle_video(1, &self.screen, enabled)
    }
    fn set_audio_route(&self, route: AudioOutputRoute) -> Result<(), String> {
        if let Some(host) = &self.host {
            host.route(route)?;
        }
        *self.route.write().unwrap() = route;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthetic::pattern;
    #[test]
    fn camera_and_screen_independent() {
        let d = DesktopMediaBackend::default();
        assert!(!d.push_local_nv12_frame(pattern(0)));
        d.set_screen_share_enabled(true).unwrap();
        assert!(d.push_screen_nv12_frame(pattern(0)));
        assert!(d.media.pop_frame().unwrap().is_screen_share);
        d.set_camera_enabled(true).unwrap();
        let mut f = pattern(0);
        f.uv_plane.clear();
        assert!(!d.push_local_nv12_frame(f));
        assert!(d.push_local_nv12_frame(pattern(0)));
    }
    #[test]
    fn filters_sources() {
        let d = DesktopMediaBackend::default();
        d.update_devices(
            [DeviceKind::Display, DeviceKind::Camera, DeviceKind::Window]
                .into_iter()
                .map(|kind| Device {
                    kind,
                    id: String::new(),
                    name: String::new(),
                })
                .collect(),
        );
        assert_eq!(d.screen_share_sources().len(), 2);
        assert_eq!(d.enumerate_devices().len(), 3)
    }
    #[test]
    fn denied_device_stays_closed() {
        struct Host;
        impl DesktopDeviceHost for Host {
            fn enumerate(&self) -> Result<Vec<Device>, String> {
                Ok(vec![Device {
                    id: "42".into(),
                    name: "Window".into(),
                    kind: DeviceKind::Window,
                }])
            }
            fn select(&self, device: &Device) -> Result<(), String> {
                assert_eq!(device.id, "42");
                Ok(())
            }
            fn capture(&self, _: MediaTrackKind, _: bool) -> Result<(), String> {
                Err("permission denied".into())
            }
            fn route(&self, _: AudioOutputRoute) -> Result<(), String> {
                Err("unavailable".into())
            }
        }
        let d = DesktopMediaBackend::with_host(Arc::default(), Arc::new(Host)).unwrap();
        assert!(d.select_device(DeviceKind::Camera, "42").is_err());
        d.select_device(DeviceKind::Window, "42").unwrap();
        assert!(d.set_screen_share_enabled(true).is_err());
        assert!(!d.push_screen_nv12_frame(pattern(0)));
        assert!(d.set_microphone_muted(false).is_err());
        assert!(d.set_audio_route(AudioOutputRoute::Bluetooth).is_err());
        assert_eq!(d.audio_route(), AudioOutputRoute::Speaker);
        assert_eq!(d.capture_state(), [false; 3]);
    }
    #[test]
    fn system_audio_is_opt_in_and_does_not_survive_a_share_restart() {
        let d = DesktopMediaBackend::default();
        d.set_screen_share_enabled(true).unwrap();
        d.push_screen_audio_frame(&[0.5; 960]);
        assert!(d.media.screen_audio.load().is_none());
        d.set_screen_audio_enabled(true);
        d.set_microphone_muted(true).unwrap();
        d.push_screen_audio_frame(&[0.5; 960]);
        assert_eq!(d.media.screen_audio.load().as_ref().unwrap().len(), 960);
        assert!(!d.media.audio.read_mic(&mut [0.; 960]));
        d.set_screen_share_enabled(false).unwrap();
        d.set_screen_share_enabled(true).unwrap();
        assert!(d.media.screen_audio.load().is_none());
        d.set_screen_audio_enabled(true);
        assert!(d.media.screen_audio.load().as_ref().unwrap().is_empty());
    }
    #[test]
    fn mute_discards_audio() {
        let d = DesktopMediaBackend::default();
        d.set_microphone_muted(false).unwrap();
        d.push_mic_pcm_f32(&[1.; 960]);
        d.set_microphone_muted(true).unwrap();
        d.push_mic_pcm_f32(&[1.; 960]);
        assert!(!d.media.audio.read_mic(&mut [0.; 960]))
    }
}
