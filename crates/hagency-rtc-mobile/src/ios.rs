//! AVFoundation / ReplayKit command and sample endpoints.
use crate::control::Profile;

pub(crate) const PROFILE: Profile = Profile {
    name: "ios",
    camera: "AVCaptureSession",
    screen: "ReplayKit.RPScreenRecorder",
    codec: "VideoToolbox",
    audio: "AVAudioSession.PlayAndRecord",
    processing: "VoiceProcessingIO",
    mode: "VoiceChat",
    route: "AVAudioSession",
    background: "audio,voip",
};
platform_backend!(IosMediaBackend);

pub use crate::ffi::ios::*;
