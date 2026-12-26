use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

pub const MAX_TEXT_BYTES: usize = 64 * 1024;
pub const MAX_WIRE_BYTES: usize = 512 * 1024;
pub const MAX_LEASE_SECS: u32 = 3600;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteControlMode {
    #[default]
    ViewOnly,
    HumanRemote,
    FreefallAutopilot,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ControlGrantState {
    RequestControl {
        controller_peer_id: String,
        controller_name: String,
        requested_mode: RemoteControlMode,
        reason: String,
    },
    RespondControl {
        approved: bool,
        mode: RemoteControlMode,
        lease_ttl_secs: u32,
    },
    RevokeControl {
        reason: String,
    },
    EmergencyStop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayBounds {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
}
impl DisplayBounds {
    /// Integer display coordinates. The last addressable pixel is width-1.
    pub fn map(self, x: f32, y: f32) -> Option<(i32, i32)> {
        Some((
            axis(self.origin_x, self.width, x)?,
            axis(self.origin_y, self.height, y)?,
        ))
    }
}

fn axis(origin: i32, size: u32, n: f32) -> Option<i32> {
    let span = size.checked_sub(1)?;
    if !n.is_finite() || i64::from(origin) + i64::from(span) > i64::from(i32::MAX) {
        return None;
    }
    i32::try_from(i64::from(origin) + (f64::from(n.clamp(0., 1.)) * f64::from(span)).round() as i64)
        .ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerButton {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KeyModifiersMask {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    pub meta: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum RemoteInputEvent {
    MouseMove {
        x_norm: f32,
        y_norm: f32,
    },
    MouseButton {
        button: PointerButton,
        down: bool,
        x_norm: f32,
        y_norm: f32,
        click_count: u8,
    },
    Scroll {
        delta_x: f32,
        delta_y: f32,
    },
    Key {
        key_code: String,
        down: bool,
        modifiers: KeyModifiersMask,
    },
    Text {
        text: String,
    },
    ClipboardSync {
        text: String,
    },
}
impl RemoteInputEvent {
    pub fn target(&self) -> Option<(f32, f32)> {
        match *self {
            Self::MouseMove { x_norm, y_norm } | Self::MouseButton { x_norm, y_norm, .. } => {
                Some((x_norm.clamp(0., 1.), y_norm.clamp(0., 1.)))
            }
            _ => None,
        }
    }
    pub fn valid(&self) -> bool {
        match self {
            Self::MouseMove { x_norm, y_norm } => x_norm.is_finite() && y_norm.is_finite(),
            Self::MouseButton {
                x_norm,
                y_norm,
                click_count,
                ..
            } => x_norm.is_finite() && y_norm.is_finite() && (1..=3).contains(click_count),
            Self::Scroll { delta_x, delta_y } => delta_x.abs() <= 10000. && delta_y.abs() <= 10000.,
            Self::Key { key_code, .. } => {
                !key_code.is_empty() && key_code.len() <= 48 && key_code.is_ascii()
            }
            Self::Text { text } | Self::ClipboardSync { text } => text.len() <= MAX_TEXT_BYTES,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskCategory {
    PaymentOrFinancial,
    DestructiveFileOrGit,
    CredentialOrPassword,
    ExternalSendOrPublish,
    SystemOrSecuritySetting,
    ExplicitConfirmation,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrakeDecision {
    ApproveOnce,
    HumanTakeover,
    Abort,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentTelemetryEvent {
    CursorTarget {
        x_norm: f32,
        y_norm: f32,
        label: String,
    },
    StepProgress {
        step_index: u32,
        total_steps: Option<u32>,
        summary: String,
        dry_run: bool,
    },
    BrakeTriggered {
        approval_id: String,
        action_summary: String,
        risk_category: RiskCategory,
        risk_reason: String,
        target_norm: Option<(f32, f32)>,
    },
    TaskFinished {
        success: bool,
        summary: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "channel",
    content = "payload",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum RemoteDesktopMessage {
    Control(ControlGrantState),
    Input(RemoteInputEvent),
    Telemetry(AgentTelemetryEvent),
    Decision {
        approval_id: String,
        decision: BrakeDecision,
    },
    ResumeAutopilot,
}
impl RemoteDesktopMessage {
    pub fn decode(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() > MAX_WIRE_BYTES {
            return Err("message too large");
        }
        let value: Self = serde_json::from_slice(bytes).map_err(|_| "invalid message")?;
        if matches!(&value, Self::Input(event) if !event.valid()) {
            return Err("invalid input");
        }
        Ok(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscSource {
    Host,
    Controller,
}

#[derive(Default)]
pub struct DoubleEscape(Option<Instant>);
impl DoubleEscape {
    /// Feed physical down edges only, excluding key repeats.
    pub fn press(&mut self, now: Instant) -> bool {
        if self
            .0
            .and_then(|then| now.checked_duration_since(then))
            .is_some_and(|elapsed| elapsed <= Duration::from_millis(450))
        {
            self.0 = None;
            true
        } else {
            self.0 = Some(now);
            false
        }
    }
}
