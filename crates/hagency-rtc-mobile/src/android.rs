//! Camera2, MediaProjection and AMediaCodec bridge for MeetBridge.
use crate::control::Profile;

const PROFILE: Profile = Profile {
    name: "android",
    camera: "Camera2",
    screen: "MediaProjection",
    codec: "AMediaCodec",
    audio: "AAudio/AudioRecord",
    processing: "AcousticEchoCanceler/AutomaticGainControl/NoiseSuppressor",
    mode: "VOICE_COMMUNICATION",
    route: "AudioManager",
    background: "ForegroundService",
};
platform_backend!(AndroidMediaBackend);

pub use crate::ffi::android::*;

#[cfg(target_os = "android")]
mod jni;
