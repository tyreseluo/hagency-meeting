//! Rust control and media endpoints for one active hardware session per app.
//! The UI host polls commands, executes them on the OS thread, and feeds
//! samples through the exported callbacks. See README.md for the wire contract.
#![deny(unsafe_op_in_unsafe_fn)]

pub use control::{MobileBackend, MobileState};
pub use hagency_rtc::{AudioOutputRoute, CameraFacing, PlatformMediaBackend};
pub use rotation::MobileThermalPolicy;
use std::sync::{Arc, OnceLock};

pub mod codec;
mod control;
mod ffi;
pub mod ring;
pub mod rotation;
pub mod tls;

macro_rules! impl_media {
    ($name:ident) => {
        impl crate::PlatformMediaBackend for $name {
            fn platform_name(&self) -> &'static str {
                self.backend().platform_name()
            }
            fn supports_camera_flip(&self) -> bool {
                true
            }
            fn set_camera_enabled(&self, enabled: bool) -> Result<(), String> {
                self.backend().set_camera_enabled(enabled)
            }
            fn flip_camera(&self) -> Result<crate::CameraFacing, String> {
                self.backend().flip_camera()
            }
            fn set_microphone_muted(&self, muted: bool) -> Result<(), String> {
                self.backend().set_microphone_muted(muted)
            }
            fn set_screen_share_enabled(&self, enabled: bool) -> Result<(), String> {
                self.backend().set_screen_share_enabled(enabled)
            }
            fn set_audio_route(&self, route: crate::AudioOutputRoute) -> Result<(), String> {
                self.backend().set_audio_route(route)
            }
        }
    };
}

macro_rules! platform_backend {
    ($name:ident) => {
        #[derive(Clone)]
        pub struct $name(std::sync::Arc<crate::MobileBackend>);
        impl $name {
            /// Share the same process-wide instance as the native callbacks.
            pub fn new() -> Self {
                Self(shared().clone())
            }
            /// Detached session for simulations without process-global callbacks.
            pub fn isolated() -> Self {
                Self(std::sync::Arc::new(crate::MobileBackend::new(PROFILE)))
            }
            pub fn backend(&self) -> &crate::MobileBackend {
                &self.0
            }
        }
        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }
        impl std::ops::Deref for $name {
            type Target = crate::MobileBackend;
            fn deref(&self) -> &Self::Target {
                self.backend()
            }
        }
        pub(crate) fn shared() -> &'static std::sync::Arc<crate::MobileBackend> {
            static INSTANCE: std::sync::OnceLock<std::sync::Arc<crate::MobileBackend>> =
                std::sync::OnceLock::new();
            INSTANCE.get_or_init(|| $name::isolated().0)
        }
        impl_media!($name);
    };
}

pub mod android;
pub mod ios;
pub mod ohos;
pub use android::AndroidMediaBackend;
pub use ios::IosMediaBackend;
pub use ohos::OhosMediaBackend;

/// Wave 0 constructor remains const. On mobile this is a handle to the same
/// session as the named backend and the OS callback symbols.
#[derive(Default)]
pub struct MobileMediaAdapter(OnceLock<Arc<MobileBackend>>);
impl MobileMediaAdapter {
    pub const fn new() -> Self {
        Self(OnceLock::new())
    }
    pub fn backend(&self) -> &MobileBackend {
        self.0.get_or_init(|| {
            #[cfg(target_os = "ios")]
            {
                ios::shared().clone()
            }
            #[cfg(target_os = "android")]
            {
                android::shared().clone()
            }
            #[cfg(target_env = "ohos")]
            {
                ohos::shared().clone()
            }
            #[cfg(not(any(target_os = "ios", target_os = "android", target_env = "ohos")))]
            {
                Arc::new(MobileBackend::new(control::Profile {
                    name: "mobile-sim",
                    ..ios::PROFILE
                }))
            }
        })
    }
}
impl_media!(MobileMediaAdapter);

#[cfg(test)]
mod tests;
