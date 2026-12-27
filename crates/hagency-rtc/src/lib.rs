//! Client WebRTC engine and 6-platform `PlatformMediaBackend` abstraction.
#![forbid(unsafe_code)]

use hagency_meet_proto::{JoinMeetingOutcome, MeetingInfo, ParticipantSummary};

/// Decoded NV12 / YUV420 video frame ready for zero-copy Makepad GPU texture upload.
#[derive(Clone, Debug)]
pub struct DecodedVideoFrame {
    pub peer_id: String,
    pub is_screen_share: bool,
    pub width: u32,
    pub height: u32,
    pub y_plane: Vec<u8>,
    pub uv_plane: Vec<u8>,
    pub rotation_deg: u16,
    pub pts_us: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioOutputRoute {
    #[default]
    Speaker,
    Earpiece,
    Headphones,
    Bluetooth,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraFacing {
    #[default]
    Front,
    Back,
    External,
}

#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)] // Preserve the Wave 0 public event ABI.
pub enum RtcClientEvent {
    Connected {
        meeting: MeetingInfo,
        self_participant: ParticipantSummary,
    },
    WaitingForHost {
        meeting_title: String,
    },
    ParticipantsChanged(Vec<ParticipantSummary>),
    ChatReceived {
        sender_name: String,
        text: String,
        sent_at_ms: i64,
    },
    LocalAudioLevel(f32),
    Disconnected {
        reason: String,
    },
}

/// Cross-platform hardware capture, codec, and audio 3A trait implemented across
/// macOS, Windows, Linux (`hagency-rtc`) and iOS, Android, OpenHarmony (`hagency-rtc-mobile`).
pub trait PlatformMediaBackend: Send + Sync {
    fn platform_name(&self) -> &'static str;
    fn supports_camera_flip(&self) -> bool {
        false
    }
    fn set_camera_enabled(&self, enabled: bool) -> Result<(), String>;
    fn flip_camera(&self) -> Result<CameraFacing, String> {
        Ok(CameraFacing::Front)
    }
    fn set_microphone_muted(&self, muted: bool) -> Result<(), String>;
    fn set_screen_share_enabled(&self, enabled: bool) -> Result<(), String>;
    fn set_audio_route(&self, _route: AudioOutputRoute) -> Result<(), String> {
        Ok(())
    }
}

pub fn describe_join_outcome(outcome: &JoinMeetingOutcome) -> &'static str {
    match outcome {
        JoinMeetingOutcome::Joined { .. } => "joined",
        JoinMeetingOutcome::Waiting { .. } => "waiting",
    }
}

pub use fluxrtc_client;
pub use fluxrtc_proto;
pub mod flux_media;
pub use flux_media::FluxAudioResilience;

mod api;
pub mod audio;
pub use audio::encode_wav_16k_mono;
#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", not(target_env = "ohos"))
))]
pub mod desktop;
pub mod media;
mod nv12;
pub use nv12::{convert_rgba_to_nv12_into, rgba_to_nv12_frame};
pub mod rtp_h264;
pub mod synthetic;
pub use api::{MeetApiClient, MeetingPreview, RegionEdgeEndpoint, ResolvedMeetRegion};
mod session;
pub use session::{NetworkQualitySnapshot, RtcSessionController};
