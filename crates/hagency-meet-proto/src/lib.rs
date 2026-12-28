//! Shared pure-Rust wire protocol and domain contract for Hagency Meet.
//!
//! Contract shared across server, Web guest frontend, 6-platform RTC engine,
//! Makepad UI widgets, and `hagency-desktop` Matrix integration.

#![forbid(unsafe_code)]

mod auth;
mod invite;
mod links;
mod matrix;

pub use auth::*;
pub use invite::*;
pub use links::*;
pub use matrix::*;

#[cfg(not(target_arch = "wasm32"))]
use rand::{rngs::OsRng, Rng};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionEdgeInfo {
    pub id: String,
    pub label: String,
    pub api_base_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionDirectoryResponse {
    pub canonical_base_url: String,
    pub current_node_id: String,
    pub current_node_label: String,
    pub edges: Vec<RegionEdgeInfo>,
}

/// Default Matrix `.well-known` namespace key for Hagency Meet discovery.
pub const WELL_KNOWN_MEET_KEY: &str = "org.hagency.meet";
/// Matrix timeline event type for rich interactive meeting invite cards.
pub const MATRIX_MEETING_INVITE_EVENT: &str = "org.hagency.meeting.invite";
/// Matrix state event type for real-time meeting live/ended status updates.
pub const MATRIX_MEETING_STATE_EVENT: &str = "org.hagency.meeting.state";

/// 9-digit numeric meeting code (`100-000-000`..`899-999-999` one-time/scheduled,
/// `900-000-000`..`999-999-999` Personal Meeting ID / PMI).
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct MeetingCode([u8; 9]);

impl TryFrom<String> for MeetingCode {
    type Error = MeetingProtoError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<MeetingCode> for String {
    fn from(code: MeetingCode) -> Self {
        code.digits().to_owned()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl MeetingCode {
    /// Random disposable code. The allocator must retry collisions against active meetings.
    pub fn generate_random() -> Self {
        Self::generate(10_000_000..90_000_000)
    }

    /// Allocate once, check uniqueness, and persist this code for the owner.
    pub fn generate_pmi() -> Self {
        Self::generate(90_000_000..100_000_000)
    }

    fn generate(range: std::ops::Range<u32>) -> Self {
        let mut prefix = OsRng.gen_range(range);
        let mut digits = [b'0'; 9];
        for digit in digits[..8].iter_mut().rev() {
            *digit += (prefix % 10) as u8;
            prefix /= 10;
        }
        digits[8] = check_digit(&digits[..8]);
        Self(digits)
    }
}

impl MeetingCode {
    /// Accept compact digits or three groups separated by hyphens or spaces.
    pub fn parse(raw: &str) -> Result<Self, MeetingProtoError> {
        let raw = raw.trim().as_bytes();
        let mut digits = [0; 9];
        match raw.len() {
            9 => digits.copy_from_slice(raw),
            11 if matches!(raw[3], b' ' | b'-') && raw[3] == raw[7] => {
                digits[..3].copy_from_slice(&raw[..3]);
                digits[3..6].copy_from_slice(&raw[4..7]);
                digits[6..].copy_from_slice(&raw[8..]);
            }
            _ => return Err(MeetingProtoError::InvalidMeetingCode),
        }
        if digits[0] == b'0' || !digits.iter().all(u8::is_ascii_digit) {
            return Err(MeetingProtoError::InvalidMeetingCode);
        }
        if check_digit(&digits[..8]) != digits[8] {
            return Err(MeetingProtoError::ChecksumMismatch);
        }
        Ok(Self(digits))
    }

    /// Append the check digit to a prefix in `10000000..=99999999`.
    pub fn from_prefix8(prefix8: &str) -> Result<Self, MeetingProtoError> {
        if prefix8.len() != 8
            || prefix8.starts_with('0')
            || !prefix8.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(MeetingProtoError::InvalidMeetingCode);
        }
        let mut digits = [0; 9];
        digits[..8].copy_from_slice(prefix8.as_bytes());
        digits[8] = check_digit(&digits[..8]);
        Ok(Self(digits))
    }

    /// Compact 9-digit string without hyphens (e.g. `"839204518"`).
    pub fn digits(&self) -> &str {
        std::str::from_utf8(&self.0).expect("MeetingCode contains only ASCII digits")
    }

    /// Formatted `XXX-XXX-XXX` display string (e.g. `"839-204-518"`).
    pub fn formatted(&self) -> String {
        self.to_string()
    }

    /// True if this code is in the `9XX-XXX-XXX` Personal Meeting ID (PMI) range.
    pub fn is_pmi(&self) -> bool {
        self.0[0] == b'9'
    }
}

impl fmt::Debug for MeetingCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MeetingCode({self})")
    }
}

impl fmt::Display for MeetingCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digits = self.digits();
        write!(f, "{}-{}-{}", &digits[..3], &digits[3..6], &digits[6..])
    }
}

/// Compute Luhn mod-10 check digit for an 8-digit ASCII string.
pub fn compute_luhn_check_digit(prefix8: &str) -> char {
    check_digit(prefix8.as_bytes()) as char
}

fn check_digit(prefix: &[u8]) -> u8 {
    let mut sum = 0u32;
    for (index, &byte) in prefix.iter().rev().enumerate() {
        let mut d = if byte.is_ascii_digit() {
            byte - b'0'
        } else {
            0
        };
        if index % 2 == 0 {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        sum += u32::from(d);
    }
    b'0' + ((10 - sum % 10) % 10) as u8
}

/// Test the checksum only. Meeting codes additionally prohibit a leading zero.
pub fn validate_luhn9(digits9: &str) -> bool {
    let digits = digits9.as_bytes();
    digits.len() == 9
        && digits.iter().all(u8::is_ascii_digit)
        && check_digit(&digits[..8]) == digits[8]
}

/// String-valued passcodes preserve leading zeroes in the wire protocol.
pub struct Passcode;

#[cfg(not(target_arch = "wasm32"))]
impl Passcode {
    pub fn generate_6digit() -> String {
        format!("{:06}", OsRng.gen_range(0..1_000_000u32))
    }
}

pub fn validate_passcode(raw: &str) -> bool {
    raw.len() == 6 && raw.as_bytes().iter().all(u8::is_ascii_digit)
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
    /// Separate six-digit credential for claiming the host role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_passcode: Option<String>,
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
    #[serde(default)]
    pub has_host_passcode: bool,
    /// Only include this credential in responses to an authorized host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_passcode: Option<String>,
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
    /// Actual start of the live session, in Unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_started_at_ms: Option<i64>,
    /// Server clock when this snapshot was produced, in Unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_now_ms: Option<i64>,
    #[serde(default)]
    pub recording_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_by_name: Option<String>,
}

/// Return elapsed whole seconds since the meeting went live. Use the server
/// clock at receipt to correct client clock skew. With no live start, measure
/// only the time since the local client received the meeting information.
pub fn compute_meeting_elapsed_secs(
    live_started_at_ms: Option<i64>,
    server_now_at_receipt_ms: Option<i64>,
    received_local_ms: i64,
    now_local_ms: i64,
) -> u64 {
    let Some(started) = live_started_at_ms else {
        return now_local_ms.saturating_sub(received_local_ms).max(0) as u64 / 1000;
    };
    // Widen before subtracting untrusted timestamps to avoid signed overflow.
    let clock_offset_ms = server_now_at_receipt_ms
        .map(|server| i128::from(server) - i128::from(received_local_ms))
        .unwrap_or(0);
    let elapsed_ms = i128::from(now_local_ms) + clock_offset_ms - i128::from(started);
    (elapsed_ms.max(0) / 1000) as u64
}

pub const MAX_PERSONAL_AGENTS: usize = 8;
pub const MAX_PERSONAL_AGENT_NAME_CHARS: usize = 32;

/// Keep the first spelling of each distinct display name in roster order.
pub fn sanitize_personal_agents(raw: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    raw.iter()
        .map(|name| {
            let mut name: String = name
                .chars()
                .filter(|c| !c.is_control())
                .skip_while(|c| c.is_whitespace())
                .take(MAX_PERSONAL_AGENT_NAME_CHARS)
                .collect();
            name.truncate(name.trim_end().len());
            name
        })
        .filter(|name| !name.is_empty() && seen.insert(name.to_lowercase()))
        .take(MAX_PERSONAL_AGENTS)
        .collect()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParticipantSummary {
    pub peer_id: String,
    pub user_id: Option<String>,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub role: ParticipantRole,
    pub audio_muted: bool,
    /// True when the participant cannot unmute themselves.
    #[serde(default)]
    pub unmute_blocked: bool,
    pub video_muted: bool,
    pub screen_sharing: bool,
    pub hand_raised: bool,
    pub speaking_level: f32,
    #[serde(default)]
    pub personal_agent_count: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub personal_agents: Vec<String>,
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
    /// Previously issued session ticket for resuming an admitted guest after a refresh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_ticket: Option<String>,
}

pub use JoinGuestRequest as GuestJoinRequest;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
#[allow(
    clippy::large_enum_variant,
    reason = "Boxing MeetingInfo would break existing callers constructing this public DTO"
)]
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
    MuteAll {
        allow_self_unmute: bool,
    },
    MutePeer {
        peer_id: String,
    },
    RequestUnmute {
        peer_id: String,
    },
    SetPeerUnmuteAllowed {
        peer_id: String,
        allow_self_unmute: bool,
    },
    KickPeer {
        peer_id: String,
        ban_rejoin: bool,
    },
    AdmitWaiting {
        wait_id: String,
    },
    RejectWaiting {
        wait_id: String,
    },
    AdmitAllWaiting,
    SetLocked {
        locked: bool,
    },
    SetWaitingRoom {
        enabled: bool,
    },
    SetGuestScreenShare {
        allowed: bool,
    },
    SetCoHost {
        peer_id: String,
        is_cohost: bool,
    },
    EndMeetingForAll,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientSignalMsg {
    Auth {
        session_ticket: String,
    },
    SdpOffer {
        sdp: String,
    },
    SdpAnswer {
        sdp: String,
    },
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
    UpdatePersonalAgents {
        agents: Vec<String>,
    },
    RequestScreenShare,
    RespondScreenShareRequest {
        request_id: String,
        approved: bool,
    },
    SetRecordingState {
        recording: bool,
    },
    SetSubscription {
        peer_id: String,
        track_kind: MediaTrackKind,
        layer: VideoQualityLayer,
        enabled: bool,
    },
    ChatMessage {
        text: String,
    },
    RaiseHand {
        raised: bool,
    },
    HostControl {
        command: HostControlCommand,
    },
    ClaimHost {
        host_passcode: String,
    },
    Ping {
        ts_ms: i64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[allow(
    clippy::large_enum_variant,
    reason = "Boxing MeetingInfo would break existing callers constructing this public DTO"
)]
pub enum ServerSignalMsg {
    Welcome {
        self_peer_id: String,
        meeting: MeetingInfo,
        participants: Vec<ParticipantSummary>,
        ice_servers: Vec<IceServerConfig>,
    },
    SdpOffer {
        sdp: String,
    },
    SdpAnswer {
        sdp: String,
    },
    IceCandidate {
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    },
    PeerJoined {
        participant: ParticipantSummary,
    },
    PeerLeft {
        peer_id: String,
        reason: String,
    },
    PeerMediaUpdated {
        peer_id: String,
        audio_muted: bool,
        #[serde(default)]
        unmute_blocked: bool,
        video_muted: bool,
        screen_sharing: bool,
        hand_raised: bool,
        speaking_level: f32,
    },
    PeerRoleUpdated {
        peer_id: String,
        role: ParticipantRole,
    },
    PeerAgentsUpdated {
        peer_id: String,
        personal_agent_count: u8,
        personal_agents: Vec<String>,
    },
    /// Private reply to the claimant. Broadcast role changes via PeerRoleUpdated.
    HostClaimResult {
        approved: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host_passcode: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    ScreenShareRequested {
        request_id: String,
        requester_peer_id: String,
        requester_name: String,
    },
    ScreenShareRequestResult {
        request_id: String,
        approved: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    RecordingStateChanged {
        recording_active: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by_peer_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by_name: Option<String>,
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
    MeetingEnded {
        reason: String,
    },
    Error {
        code: String,
        message: String,
    },
    Pong {
        ts_ms: i64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatrixMeetingInviteContent {
    pub meeting_id: String,
    pub meeting_code: String,
    pub title: String,
    #[serde(default)]
    pub host_user_id: String,
    pub host_display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_start_ts: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_end_ts: Option<i64>,
    pub has_passcode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passcode: Option<String>,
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
mod tests;
