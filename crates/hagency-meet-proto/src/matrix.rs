use crate::{
    links::{endpoint, invite_links, parse_web_link, valid_token, Endpoint},
    MatrixMeetingInviteContent, MatrixMeetingStateContent, MeetingCode, MeetingInfo,
    WellKnownMeetConfig, MATRIX_MEETING_INVITE_EVENT, MATRIX_MEETING_STATE_EVENT,
    WELL_KNOWN_MEET_KEY,
};
use serde::de::DeserializeOwned;
use serde_json::Value;

const RTC_FOCI: &str = "org.matrix.msc4143.rtc_foci";

/// Prefer an explicit Hagency config. An invalid explicit config must not
/// silently redirect clients to another provider through the fallback.
pub fn parse_well_known_meet_config(json: &str) -> Option<WellKnownMeetConfig> {
    let root: Value = serde_json::from_str(json).ok()?;
    if let Some(config) = root.get(WELL_KNOWN_MEET_KEY) {
        return config_from_base(config.get("base_url")?.as_str()?, config);
    }
    root.get(RTC_FOCI)?.as_array()?.iter().find_map(|focus| {
        let raw = match focus.get("type")?.as_str()? {
            "livekit" => focus.get("livekit_service_url")?.as_str()?,
            "org.hagency.meet" => focus.get("base_url")?.as_str()?,
            _ => return None,
        };
        let base = raw.trim_end_matches('/');
        config_from_base(
            base.strip_suffix("/matrix-rtc").unwrap_or(base),
            &Value::Null,
        )
    })
}

fn config_from_base(base: &str, config: &Value) -> Option<WellKnownMeetConfig> {
    let base = base.trim_end_matches('/');
    let mut parsed = endpoint(base, Endpoint::Web)?;
    if parsed.query().is_some() {
        return None;
    }
    let version = match config.get("version") {
        Some(value) => u32::try_from(value.as_u64()?).ok()?,
        None => 1,
    };
    let field = |name: &str, default: String| match config.get(name) {
        Some(value) => value.as_str().map(str::to_owned),
        None => Some(default),
    };
    let api_url = field("api_url", format!("{base}/api/v1"))?;
    let ws_scheme = if parsed.scheme() == "http" {
        "ws"
    } else {
        "wss"
    };
    parsed.set_scheme(ws_scheme).ok()?;
    let ws_url = field(
        "ws_url",
        format!("{}/api/v1/ws", parsed.as_str().trim_end_matches('/')),
    )?;
    let join_url_template = field("join_url_template", format!("{base}/j/{{code}}"))?;
    endpoint(&api_url, Endpoint::Web)?;
    endpoint(&ws_url, Endpoint::Signaling)?;
    let prefix = join_url_template.strip_suffix("/j/{code}")?;
    if prefix.contains(['{', '}']) || endpoint(prefix, Endpoint::Web)?.query().is_some() {
        return None;
    }
    Some(WellKnownMeetConfig {
        version,
        base_url: base.to_owned(),
        api_url,
        ws_url,
        join_url_template,
    })
}

/// Accept either the event's content JSON or a Matrix event envelope.
fn content<T: DeserializeOwned>(json: &str, event_type: &str) -> Option<T> {
    let mut value: Value = serde_json::from_str(json).ok()?;
    if value.get("content").is_some() {
        if value.get("type")?.as_str()? != event_type {
            return None;
        }
        value = value["content"].take();
    }
    serde_json::from_value(value).ok()
}

impl MatrixMeetingInviteContent {
    /// Share the participant passcode in the card and its fallback text only.
    pub fn from_meeting(info: &MeetingInfo) -> Option<Self> {
        let code = MeetingCode::parse(&info.meeting_code).ok()?;
        let (join_url, _) = invite_links(info, &code);
        let passcode = info
            .passcode
            .as_deref()
            .filter(|p| crate::validate_passcode(p))
            .map(str::to_owned);
        let body = match &passcode {
            Some(p) => format!("{} · 会议号 {code} · 密码 {p}", info.title),
            None => format!("{} · 会议号 {code}", info.title),
        };
        Some(Self {
            meeting_id: info.meeting_id.clone(),
            meeting_code: code.digits().to_owned(),
            title: info.title.clone(),
            host_user_id: info.host_user_id.clone().unwrap_or_default(),
            host_display_name: info.host_display_name.clone(),
            scheduled_start_ts: info.scheduled_start_ms,
            scheduled_end_ts: info.scheduled_end_ms,
            has_passcode: info.has_passcode,
            passcode,
            pwd_token: None,
            join_url,
            body,
        })
    }

    pub fn parse(json: &str) -> Option<Self> {
        let mut invite: Self = content(json, MATRIX_MEETING_INVITE_EVENT)?;
        if let Some(raw) = &mut invite.passcode {
            let trimmed = raw.trim();
            if !crate::validate_passcode(trimmed) {
                return None;
            }
            if trimmed.len() != raw.len() {
                *raw = trimmed.to_owned();
            }
        }
        let code = MeetingCode::parse(&invite.meeting_code).ok()?;
        let link = parse_web_link(&invite.join_url)?;
        if link.meeting_code != code
            || invite.pwd_token.as_deref().is_some_and(|token| {
                !valid_token(token)
                    || link
                        .pwd_token
                        .as_deref()
                        .is_some_and(|other| token != other)
            })
        {
            return None;
        }
        invite.meeting_code = code.into();
        invite.pwd_token = invite.pwd_token.or(link.pwd_token);
        Some(invite)
    }
}

impl MatrixMeetingStateContent {
    pub fn from_meeting(info: &MeetingInfo) -> Option<Self> {
        Some(Self {
            meeting_code: MeetingCode::parse(&info.meeting_code).ok()?.into(),
            status: info.status,
            participant_count: info.participant_count,
            participant_user_ids: Vec::new(),
            duration_secs: None,
            summary_event_id: None,
        })
    }

    pub fn parse(json: &str) -> Option<Self> {
        let mut state: Self = content(json, MATRIX_MEETING_STATE_EVENT)?;
        state.meeting_code = MeetingCode::parse(&state.meeting_code).ok()?.into();
        Some(state)
    }
}
