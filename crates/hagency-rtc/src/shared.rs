//! Meeting metadata shared by native transports and browser hosts.
use hagency_meet_proto::{GuestJoinPolicy, MeetingStatus};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct MeetingPreview {
    pub meeting_code: String,
    pub formatted_code: String,
    pub title: String,
    pub host_display_name: String,
    pub status: MeetingStatus,
    pub has_passcode: bool,
    pub guest_join_policy: GuestJoinPolicy,
    pub locked: bool,
    pub participant_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionEdgeEndpoint {
    pub id: String,
    pub label: String,
    pub api_base_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedMeetRegion {
    /// Public entry for links. Edge addresses are for routing only.
    pub canonical_base_url: String,
    pub node_id: Option<String>,
    pub node_label: Option<String>,
    pub active_api_base_url: String,
    pub rtt_ms: Option<u64>,
    pub fallback_api_bases: Vec<String>,
}

/// Latest connection-to-SFU measurements. Zero bars means still measuring or
/// disconnected. Loss is expressed in percent, and defaults to zero if absent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkQualitySnapshot {
    pub bars: u8,
    pub rtt_ms: Option<u32>,
    pub jitter_ms: Option<u32>,
    pub loss_up_pct: f32,
    pub loss_down_pct: f32,
    pub bitrate_up_kbps: u32,
    pub bitrate_down_kbps: u32,
    pub transport: String,
}
