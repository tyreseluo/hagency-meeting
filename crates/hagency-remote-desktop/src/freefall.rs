//! The planner proposes data. Only the session may authorize an effect.
use crate::{RemoteInputEvent, RiskCategory};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", not(target_env = "ohos"))
))]
mod process;
#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", not(target_env = "ohos"))
))]
pub use process::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DesktopAction {
    Input {
        event: RemoteInputEvent,
    },
    Click {
        x_norm: f32,
        y_norm: f32,
    },
    /// One Freefall command line, never a shell invocation.
    Mcp {
        line: String,
    },
    /// An explicitly approved single-action CLI adapter invocation.
    Cli {
        goal: String,
    },
    Preview,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlannedDesktopStep {
    pub summary: String,
    #[serde(default)]
    pub target_window: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub requires_confirmation: bool,
    pub action: DesktopAction,
}
impl PlannedDesktopStep {
    pub fn new(summary: impl Into<String>, action: DesktopAction) -> Self {
        Self {
            summary: summary.into(),
            action,
            target_window: String::new(),
            label: String::new(),
            requires_confirmation: false,
        }
    }
    pub fn target(&self) -> Option<(f32, f32)> {
        match &self.action {
            DesktopAction::Click { x_norm, y_norm } => {
                Some((x_norm.clamp(0., 1.), y_norm.clamp(0., 1.)))
            }
            DesktopAction::Input { event } => event.target(),
            _ => None,
        }
    }
    pub(crate) fn valid(&self) -> bool {
        if self.summary.trim().is_empty()
            || self.summary.len() + self.label.len() + self.target_window.len() > 4096
        {
            return false;
        }
        match &self.action {
            DesktopAction::Input { event } => event.valid(),
            DesktopAction::Click { x_norm, y_norm } => x_norm.is_finite() && y_norm.is_finite(),
            DesktopAction::Mcp { line } | DesktopAction::Cli { goal: line } => {
                !line.trim().is_empty() && line.len() <= 4096 && !line.contains(['\n', '\r', '\0'])
            }
            DesktopAction::Preview => true,
        }
    }
}

const RISKS: &[(RiskCategory, &[&str], &str)] = &[
    (
        RiskCategory::CredentialOrPassword,
        &[
            "password",
            "passcode",
            "token",
            "secret",
            "credential",
            "api key",
            "api_key",
            "otp",
            "密码",
            "密钥",
            "验证码",
            "口令",
        ],
        "Sensitive credential",
    ),
    (
        RiskCategory::PaymentOrFinancial,
        &[
            "pay", "purchase", "buy", "transfer", "checkout", "bank", "invoice", "购买", "支付",
            "付款", "转账", "下单", "汇款",
        ],
        "Financial transaction",
    ),
    (
        RiskCategory::DestructiveFileOrGit,
        &[
            "rm ",
            "rmdir",
            "delete",
            "erase",
            "format disk",
            "trash",
            "destroy",
            "git push -f",
            "git push --force",
            "--force",
            "git reset",
            "git clean",
            "drop table",
            "删除",
            "清空",
            "移到废纸篓",
            "格式化",
        ],
        "Destructive change",
    ),
    (
        RiskCategory::ExternalSendOrPublish,
        &[
            "publish", "deploy", "send", "submit", "upload", "post ", "git push", "share", "发版",
            "发布", "提交", "上传", "发送", "分享",
        ],
        "External communication",
    ),
    (
        RiskCategory::SystemOrSecuritySetting,
        &[
            "sudo",
            "chmod",
            "chown",
            "security",
            "system settings",
            "firewall",
            "permission",
            "install",
            "shutdown",
            "权限",
            "系统设置",
            "安全设置",
            "安装",
            "关机",
        ],
        "System change",
    ),
];

pub fn classify_step_risk(step: &PlannedDesktopStep) -> Option<(RiskCategory, &'static str)> {
    let content = match &step.action {
        DesktopAction::Input {
            event: RemoteInputEvent::Text { text } | RemoteInputEvent::ClipboardSync { text },
        } => text.as_str(),
        DesktopAction::Input {
            event: RemoteInputEvent::Key { key_code, .. },
        } => key_code.as_str(),
        DesktopAction::Mcp { line } | DesktopAction::Cli { goal: line } => line.as_str(),
        _ => "",
    };
    let fields = format!(
        "{} {} {} {}",
        step.summary, step.target_window, step.label, content
    )
    .to_lowercase();
    let text = fields.split_whitespace().collect::<Vec<_>>().join(" ");
    for &(category, keywords, reason) in RISKS {
        if keywords.iter().any(|word| text.contains(word)) {
            return Some((category, reason));
        }
    }
    if step.requires_confirmation {
        return Some((
            RiskCategory::ExplicitConfirmation,
            "Planner requested confirmation",
        ));
    }
    match &step.action {
        DesktopAction::Cli { .. } | DesktopAction::Mcp { .. } => {
            Some((RiskCategory::ExplicitConfirmation, "External agent action"))
        }
        DesktopAction::Input {
            event: RemoteInputEvent::Key { .. } | RemoteInputEvent::ClipboardSync { .. },
        } => Some((
            RiskCategory::ExplicitConfirmation,
            "Keyboard shortcut or clipboard access",
        )),
        _ => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AutopilotState {
    #[default]
    Idle,
    Running,
    PausedForApproval {
        approval_id: String,
    },
    HumanTakeover,
    Executing {
        job_id: u64,
    },
    Finished,
    Aborted,
}

#[derive(Default)]
pub struct SafetyBrakeController {
    pub(crate) state: AutopilotState,
    pub(crate) queue: VecDeque<PlannedDesktopStep>,
    pub(crate) total: u32,
    pub(crate) dry_run: bool,
}
impl SafetyBrakeController {
    pub fn state(&self) -> &AutopilotState {
        &self.state
    }
    pub fn pending_step(&self) -> Option<&PlannedDesktopStep> {
        if matches!(self.state, AutopilotState::PausedForApproval { .. }) {
            self.queue.front()
        } else {
            None
        }
    }
}

/// A deliberately small offline grammar. Unsupported instructions stay preview-only.
pub fn scripted_plan(goal: &str) -> Result<Vec<PlannedDesktopStep>, &'static str> {
    if goal.len() > crate::MAX_TEXT_BYTES {
        return Err("goal too long");
    }
    let mut plan = Vec::new();
    for line in goal
        .split(['\n', ';', '；'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let (verb, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let mut label = String::new();
        let action = match verb.to_lowercase().as_str() {
            "move" | "移动" | "click" | "点击" => {
                let mut parts = args.split_whitespace();
                let mut coordinate = || {
                    parts
                        .next()
                        .and_then(|v| v.parse::<f32>().ok())
                        .filter(|v| v.is_finite())
                        .ok_or("expected normalized coordinates")
                };
                let (x_norm, y_norm) = (coordinate()?, coordinate()?);
                label = parts.collect::<Vec<_>>().join(" ");
                if verb == "移动" || verb.eq_ignore_ascii_case("move") {
                    DesktopAction::Input {
                        event: RemoteInputEvent::MouseMove { x_norm, y_norm },
                    }
                } else {
                    DesktopAction::Click { x_norm, y_norm }
                }
            }
            "type" | "输入" => DesktopAction::Input {
                event: RemoteInputEvent::Text {
                    text: args.to_string(),
                },
            },
            _ => DesktopAction::Preview,
        };
        let summary = if matches!(
            action,
            DesktopAction::Input {
                event: RemoteInputEvent::Text { .. }
            }
        ) {
            "Type text"
        } else {
            line
        };
        let mut step = PlannedDesktopStep::new(summary, action);
        step.label = label;
        if !step.valid() || plan.len() >= 256 {
            return Err("invalid or oversized plan");
        }
        plan.push(step);
    }
    if plan.is_empty() {
        return Err("empty goal");
    }
    Ok(plan)
}
