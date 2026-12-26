//! Shared pure-Rust wire protocol and domain contract for Hagency Meet.
//!
//! Wave 0 baseline contract shared across server, Web guest frontend, 6-platform RTC engine,
//! Makepad UI widgets, and `hagency-desktop` Matrix integration.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Default Matrix `.well-known` namespace key for Hagency Meet discovery.
pub const WELL_KNOWN_MEET_KEY: &str = "org.hagency.meet";
/// Matrix timeline event type for rich interactive meeting invite cards.
pub const MATRIX_MEETING_INVITE_EVENT: &str = "org.hagency.meeting.invite";
/// Matrix state event type for real-time meeting live/ended status updates.
pub const MATRIX_MEETING_STATE_EVENT: &str = "org.hagency.meeting.state";

/// 9-digit numeric meeting code (`100-000-000`..`899-999-999` one-time/scheduled,
/// `900-000-000`..`999-999-999` Personal Meeting ID / PMI).
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MeetingCode(String);

impl MeetingCode {
    /// Parse a 9-digit code (ignoring hyphens and ASCII spaces) and validate digits.
    pub fn parse(raw: &str) -> Result<Self, MeetingProtoError> {
        let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() != 9 || digits.starts_with('0') {
            return Err(MeetingProtoError::InvalidMeetingCode);
        }
        if !validate_luhn9(&digits) {
            return Err(MeetingProtoError::ChecksumMismatch);
        }
        Ok(Self(digits))
    }

    /// Construct from 8 prefix digits (`10000000`..=`99999999`) by appending the Luhn check digit.
    pub fn from_prefix8(prefix8: &str) -> Result<Self, MeetingProtoError> {
        if prefix8.len() != 8 || prefix8.starts_with('0') || !prefix8.chars().all(|c| c.is_ascii_digit()) {
            return Err(MeetingProtoError::InvalidMeetingCode);
        }
        let check = compute_luhn_check_digit(prefix8);
        Ok(Self(format!("{prefix8}{check}")))
    }

    /// Compact 9-digit string without hyphens (e.g. `"839204517"`).
    pub fn digits(&self) -> &str {
        &self.0
    }

    /// Formatted `XXX-XXX-XXX` display string (e.g. `"839-204-517"`).
    pub fn formatted(&self) -> String {
        format!("{}-{}-{}", &self.0[0..3], &self.0[3..6], &self.0[6..9])
    }

    /// True if this code is in the `9XX-XXX-XXX` Personal Meeting ID (PMI) range.
    pub fn is_pmi(&self) -> bool {
        self.0.starts_with('9')
    }
}

impl fmt::Debug for MeetingCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MeetingCode({})", self.formatted())
    }
}

impl fmt::Display for MeetingCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.formatted())
    }
}

/// Compute Luhn mod-10 check digit for an 8-digit ASCII string.
pub fn compute_luhn_check_digit(prefix8: &str) -> char {
    let mut sum = 0u32;
    for (idx, ch) in prefix8.chars().rev().enumerate() {
        let mut d = ch.to_digit(10).unwrap_or(0);
        if idx % 2 == 0 {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        sum += d;
    }
    let check = (10 - (sum % 10)) % 10;
    char::from_digit(check, 10).unwrap_or('0')
}

/// Validate a 9-digit ASCII string against the Luhn mod-10 check digit.
pub fn validate_luhn9(digits9: &str) -> bool {
    if digits9.len() != 9 || !digits9.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let expected = compute_luhn_check_digit(&digits9[0..8]);
    digits9.as_bytes()[8] == expected as u8
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeetingProtoError {
    InvalidMeetingCode,
    ChecksumMismatch,
    InvalidPasscode,
    InvalidSignature,
}

impl fmt::Display for MeetingProtoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMeetingCode => write!(f, "invalid 9-digit meeting code"),
            Self::ChecksumMismatch => write!(f, "meeting code check digit mismatch"),
            Self::InvalidPasscode => write!(f, "invalid 6-digit meeting passcode"),
            Self::InvalidSignature => write!(f, "invalid invite pwd token"),
        }
    }
}

impl std::error::Error for MeetingProtoError {}

/// External browser guest entry policy.
/// Default is `PasscodeDirect`: external guests with a valid 6-digit passcode or `?pwd=` token join immediately.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestJoinPolicy {
    #[default]
    PasscodeDirect,
    WaitingRoom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipantRole {
    Host,
    CoHost,
    #[default]
    Member,
    Guest,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingStatus {
    Scheduled,
    #[default]
    Live,
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaTrackKind {
    Audio,
    Camera,
    ScreenShare,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoQualityLayer {
    Low,
    Medium,
    #[default]
    High,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WellKnownMeetConfig {
    pub version: u32,
    pub base_url: String,
    pub api_url: String,
    pub ws_url: String,
    pub join_url_template: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IceServerConfig {
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateMeetingRequest {
    pub title: String,
    #[serde(default)]
    pub use_pmi: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passcode: Option<String>,
    #[serde(default)]
    pub guest_join_policy: GuestJoinPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_start_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_end_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matrix_room_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openid_access_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_display_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingInfo {
    pub meeting_id: String,
    pub meeting_code: String,
    pub formatted_code: String,
    pub title: String,
    pub host_user_id: Option<String>,
    pub host_display_name: String,
    pub status: MeetingStatus,
    pub guest_join_policy: GuestJoinPolicy,
    pub locked: bool,
    pub guest_screen_share_allowed: bool,
    pub has_passcode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passcode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pwd_token: Option<String>,
    pub join_url: String,
    pub deep_link_url: String,
    pub participant_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_start_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_end_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matrix_room_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParticipantSummary {
    pub peer_id: String,
    pub user_id: Option<String>,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub role: ParticipantRole,
    pub audio_muted: bool,
    pub video_muted: bool,
    pub screen_sharing: bool,
    pub hand_raised: bool,
    pub speaking_level: f32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinMeetingRequest {
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openid_access_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matrix_server_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passcode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pwd_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinGuestRequest {
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passcode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pwd_token: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum JoinMeetingOutcome {
    Joined {
        session_ticket: String,
        ws_url: String,
        ice_servers: Vec<IceServerConfig>,
        meeting: MeetingInfo,
        self_participant: ParticipantSummary,
    },
    Waiting {
        wait_id: String,
        wait_ticket: String,
        ws_url: String,
        meeting_title: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum HostControlCommand {
    MuteAll { allow_self_unmute: bool },
    MutePeer { peer_id: String },
    RequestUnmute { peer_id: String },
    KickPeer { peer_id: String, ban_rejoin: bool },
    AdmitWaiting { wait_id: String },
    RejectWaiting { wait_id: String },
    AdmitAllWaiting,
    SetLocked { locked: bool },
    SetWaitingRoom { enabled: bool },
    SetGuestScreenShare { allowed: bool },
    SetCoHost { peer_id: String, is_cohost: bool },
    EndMeetingForAll,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientSignalMsg {
    Auth { session_ticket: String },
    SdpOffer { sdp: String },
    SdpAnswer { sdp: String },
    IceCandidate {
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    },
    UpdateMediaState {
        audio_muted: bool,
        video_muted: bool,
        screen_sharing: bool,
    },
    SetSubscription {
        peer_id: String,
        track_kind: MediaTrackKind,
        layer: VideoQualityLayer,
        enabled: bool,
    },
    ChatMessage { text: String },
    RaiseHand { raised: bool },
    HostControl { command: HostControlCommand },
    Ping { ts_ms: i64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerSignalMsg {
    Welcome {
        self_peer_id: String,
        meeting: MeetingInfo,
        participants: Vec<ParticipantSummary>,
        ice_servers: Vec<IceServerConfig>,
    },
    SdpOffer { sdp: String },
    SdpAnswer { sdp: String },
    IceCandidate {
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    },
    PeerJoined { participant: ParticipantSummary },
    PeerLeft { peer_id: String, reason: String },
    PeerMediaUpdated {
        peer_id: String,
        audio_muted: bool,
        video_muted: bool,
        screen_sharing: bool,
        hand_raised: bool,
        speaking_level: f32,
    },
    WaitingGuestArrived {
        wait_id: String,
        display_name: String,
        joined_at_ms: i64,
    },
    WaitingRoomDecision {
        admitted: bool,
        session_ticket: Option<String>,
    },
    ChatBroadcast {
        sender_peer_id: String,
        sender_name: String,
        text: String,
        sent_at_ms: i64,
    },
    HostControlApplied {
        command: HostControlCommand,
        by_peer_id: String,
    },
    MeetingEnded { reason: String },
    Error { code: String, message: String },
    Pong { ts_ms: i64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatrixMeetingInviteContent {
    pub meeting_id: String,
    pub meeting_code: String,
    pub title: String,
    pub host_user_id: String,
    pub host_display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_start_ts: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_end_ts: Option<i64>,
    pub has_passcode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pwd_token: Option<String>,
    pub join_url: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatrixMeetingStateContent {
    pub meeting_code: String,
    pub status: MeetingStatus,
    pub participant_count: usize,
    #[serde(default)]
    pub participant_user_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_event_id: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedInviteClipboard {
    pub meeting_code: Option<MeetingCode>,
    pub passcode: Option<String>,
    pub pwd_token: Option<String>,
    pub join_url: Option<String>,
    pub title: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave0_luhn_meeting_code_round_trip() {
        let code = MeetingCode::from_prefix8("83920451").unwrap();
        let formatted = code.formatted();
        let parsed = MeetingCode::parse(&formatted).unwrap();
        assert_eq!(code, parsed);
        assert!(!parsed.is_pmi());
    }
}
