//! 6-platform adaptive Makepad native UI kit for Hagency Meet.
//!
//! Exports `script_mod(vm)` and high-level actions/widgets consumed by `hagency-desktop`
//! across macOS, Windows, Linux, iOS, Android, and OpenHarmony (`ohos`).

use hagency_meet_proto::MeetingInfo;
use makepad_widgets::*;

/// Actions emitted by `hagency-meet-ui` widgets for host app coordination.
#[derive(Clone, Debug, Default)]
pub enum MeetUiAction {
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
    #[default]
    None,
}

pub fn script_mod(_vm: &mut ScriptVm) {
    // Populated by w7-meet-makepad-ui with MeetingHubScreen, PreJoinLobbyModal,
    // Desktop MeetingStageView, Mobile FullScreenStage + InAppPiPOverlay, and MeetingCard.
}
