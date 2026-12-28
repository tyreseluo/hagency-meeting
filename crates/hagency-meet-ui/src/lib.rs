//! Adaptive Makepad UI kit for Hagency Meet.
//!
//! Exports `script_mod(vm)` and high-level actions/widgets consumed by `hagency-desktop`
//! across macOS, Windows, Linux, iOS, Android, OpenHarmony and WebAssembly.

#![forbid(unsafe_code)]

#[cfg(target_arch = "wasm32")]
/// Browser hosts can import the same Makepad types as the meeting widgets.
pub extern crate makepad_widgets_web as makepad_widgets;

use hagency_meet_proto::{GuestJoinPolicy, HostControlCommand, MeetingInfo};
use hagency_rtc::AudioOutputRoute;
use makepad_widgets::*;

mod board;
mod common;
mod dialogs;
mod hub;
mod icons;
mod lobby;
mod pip;
mod stage;
mod stage_style;
mod timeline;
mod video;

pub use common::invite_text;
pub use dialogs::*;
pub use hub::*;
pub use lobby::*;
pub use pip::*;
pub use stage::*;
pub use timeline::*;
pub use video::{FrameError, VideoTexture};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    Microphone,
    Speaker,
    Camera,
}

/// Latest host telemetry. Values are rendered in the stage header and details card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiNetworkQuality {
    /// 0 = measuring/disconnected, 1 = poor, 2 = fair, 3 = good, 4 = excellent.
    pub bars: u8,
    pub rtt_ms: Option<u32>,
    pub jitter_ms: Option<u32>,
    pub loss_up_pct: f32,
    pub loss_down_pct: f32,
    pub bitrate_up_kbps: u32,
    pub bitrate_down_kbps: u32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub transport: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScreenShareQualityMode {
    #[default]
    Auto,
    Ultra2K,
    Fhd1080p60,
    Hd720p30,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScreenShareQualityTier {
    Ultra2K,
    #[default]
    Fhd1080p60,
    Hd720p30,
}

/// An opaque, host-provided capture target. The UI never opens a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenShareSource {
    pub id: String,
    pub title: String,
    pub is_display: bool,
    pub thumbnail_rgba: Option<std::sync::Arc<[u8]>>,
    pub thumbnail_width: u16,
    pub thumbnail_height: u16,
}

impl ScreenShareSource {
    pub fn new(id: impl Into<String>, title: impl Into<String>, is_display: bool) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            is_display,
            thumbnail_rgba: None,
            thumbnail_width: 0,
            thumbnail_height: 0,
        }
    }

    pub fn with_thumbnail(mut self, width: u16, height: u16, rgba: std::sync::Arc<[u8]>) -> Self {
        self.thumbnail_width = width;
        self.thumbnail_height = height;
        self.thumbnail_rgba = Some(rgba);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiPersonalAgentOption {
    pub id: String,
    pub name: String,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiAdvisorState {
    pub listening: bool,
    pub thinking: bool,
    pub topic: String,
}
impl Default for UiAdvisorState {
    fn default() -> Self {
        Self {
            listening: true,
            thinking: false,
            topic: String::new(),
        }
    }
}

/// A room-local task snapshot. Only the host can confirm delivery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiAgentTaskProposal {
    pub proposal_id: String,
    pub target_label: String,
    pub title: String,
    pub detail: String,
    pub meta: String,
    pub dispatched: bool,
}

/// The browser owns clipboard permission and user activation.
#[derive(Clone, Debug)]
pub struct CopyMeetingInvitation(pub String);

/// Actions emitted by `hagency-meet-ui` widgets for host app coordination.
#[derive(Clone, Debug, Default)]
pub enum MeetUiAction {
    OpenJoinDialog {
        share_screen_immediately: bool,
    },
    JoinDirect {
        meeting_code: String,
        display_name: String,
        passcode: Option<String>,
        connect_audio: bool,
        microphone: bool,
        camera: bool,
        share_screen_immediately: bool,
    },
    CloseModalDialog,
    PickDevice {
        kind: DeviceKind,
        index: usize,
    },
    RespondScreenShareTakeover {
        request_id: String,
        approved: bool,
    },
    ToggleRecording,
    JoinFromTimelineCard {
        meeting_code: String,
        passcode: Option<String>,
        pwd_token: Option<String>,
    },
    ClaimHost {
        host_passcode: String,
    },
    OpenPreJoin {
        meeting_code: Option<String>,
        passcode: Option<String>,
        pwd_token: Option<String>,
        with_video: bool,
        share_screen_immediately: bool,
    },
    StartQuickMeeting {
        use_pmi: bool,
        with_video: bool,
    },
    ScheduleMeetingRequested,
    EnterActiveMeeting(MeetingInfo),
    MinimizeToPiP,
    RestoreFromPiP,
    ShareInviteToMatrixRoom {
        meeting: MeetingInfo,
    },
    LeaveOrEndMeeting {
        end_for_all: bool,
    },
    Schedule {
        title: String,
        start_ms: i64,
        duration_minutes: u32,
        passcode: String,
        host_passcode: Option<String>,
        policy: GuestJoinPolicy,
        share_to_matrix: bool,
        /// If sharing was requested without a target, the host opens its room picker.
        matrix_room_id: Option<String>,
    },
    CancelPreJoin,
    Join {
        microphone: bool,
        camera: bool,
    },
    SelectDevice(DeviceKind),
    SetMicrophone(bool),
    SetCamera(bool),
    SetLandscapeFullscreen(bool),
    SetScreenSharing(bool),
    SetScreenShareAudio(bool),
    RefreshScreenShareSources,
    SetScreenShareQuality(ScreenShareQualityMode),
    SetHandRaised(bool),
    StartScreenShareWithSource {
        source_id: String,
    },
    SetAudioRoute(AudioOutputRoute),
    FlipCamera,
    HostControl(HostControlCommand),
    SendChat(String),
    AskMeetingAdvisor {
        prompt: Option<String>,
    },
    RequestAdvisorCatchUp,
    SetAdvisorListening(bool),
    TogglePersonalAgent {
        agent_id: String,
        active: bool,
    },
    SetPrivateWhisper(bool),
    ApproveAdvisorTask {
        proposal_id: String,
    },
    DismissAdvisorTask {
        proposal_id: String,
    },
    #[default]
    None,
}

/// Register after `makepad_widgets::script_mod`. The host receives actions via
/// `cx.action` and owns navigation, session lifetime, device access and signaling.
pub fn script_mod(vm: &mut ScriptVm) {
    icons::script_mod(vm);
    icons::preload(vm);
    common::script_mod(vm);
    video::script_mod(vm);
    board::script_mod(vm);
    hub::script_mod(vm);
    dialogs::script_mod(vm);
    stage_style::script_mod(vm);
    lobby::script_mod(vm);
    stage::script_mod(vm);
    pip::script_mod(vm);
    timeline::script_mod(vm);
}
#[cfg(test)]
mod tests;
