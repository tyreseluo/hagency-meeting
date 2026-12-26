use crate::{
    memory::{any, clip, MeetingTurn},
    wake::contains_name,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum AgentTarget {
    Muse,
    GrokBot,
    WorkBuddy,
    HagencyAgent(String),
}
impl AgentTarget {
    pub fn label(&self) -> &str {
        match self {
            Self::Muse => "Muse",
            Self::GrokBot => "Grok Bot",
            Self::WorkBuddy => "WorkBuddy",
            Self::HagencyAgent(name) => name,
        }
    }
    fn from_text(text: &str) -> Option<Self> {
        let lower = text.to_lowercase();
        // An addressed agent takes precedence over subject matter in the job.
        let mut addressed = None;
        for (at, _) in text.match_indices('@') {
            if text[..at].ends_with(|c: char| c.is_ascii_alphanumeric()) {
                continue;
            }
            let suffix = &text[at + 1..];
            let latin = suffix.starts_with(|c: char| c.is_ascii_alphanumeric());
            let name: String = suffix
                .chars()
                .take_while(|c| {
                    (c.is_alphanumeric() && (!latin || c.is_ascii())) || matches!(c, '-' | '_')
                })
                .collect();
            if !name.is_empty() {
                if addressed.is_some() {
                    return None;
                }
                addressed = Some(match name.to_lowercase().as_str() {
                    "muse" => Self::Muse,
                    "grok" | "grokbot" => Self::GrokBot,
                    "work" if text[at..].to_lowercase().starts_with("@work buddy") => {
                        Self::WorkBuddy
                    }
                    "workbuddy" => Self::WorkBuddy,
                    _ => Self::HagencyAgent(name),
                });
            }
        }
        if addressed.is_some() {
            return addressed;
        }
        let routes = [
            (
                Self::Muse,
                &["muse"][..],
                &["宣传", "设计稿", "海报", "文案"][..],
            ),
            (
                Self::GrokBot,
                &["grok", "grokbot", "个人bot"][..],
                &["情报", "调研", "盯一下"][..],
            ),
            (
                Self::WorkBuddy,
                &["workbuddy", "work buddy"][..],
                &["提个pr", "改代码", "修一下", "工单"][..],
            ),
        ];
        for explicit in [true, false] {
            let mut candidates = routes.iter().filter(|(_, names, topics)| {
                if explicit {
                    names.iter().any(|n| contains_name(&lower, n))
                } else {
                    any(&lower, topics)
                }
            });
            if let Some((target, _, _)) = candidates.next() {
                return candidates.next().is_none().then(|| target.clone());
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    PendingApproval,
    Dispatched,
    Dismissed,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentTaskProposal {
    pub proposal_id: String,
    pub target: AgentTarget,
    pub title: String,
    pub instruction: String,
    pub source_speaker: String,
    pub source_quote: String,
    pub elapsed_secs: u64,
    pub status: ProposalStatus,
}

impl AgentTaskProposal {
    pub(crate) fn extract(turn: &MeetingTurn, proposal_id: String) -> Option<Self> {
        let text = &turn.text;
        let lower = text.to_lowercase();
        if any(
            &lower,
            &[
                "请问",
                "不用",
                "不要",
                "不需要",
                "别让",
                "取消",
                "暂停",
                "已经",
                "做完",
                "没有安排",
                "如果",
                "假设",
                "能否",
                "是否",
                "吗",
                "？",
                "?",
                "do not",
                "don't",
                "cancel",
                "already",
                "no need",
            ],
        ) || !any(
            &lower,
            &[
                "请",
                "让",
                "交给",
                "安排",
                "负责",
                "派给",
                "帮我",
                "帮忙",
                "跟进",
                "做个",
                "做一",
                "生成",
                "写个",
                "出个",
                "创建",
                "整理一下",
                "查一下",
                "提交",
                "出一",
                "写一",
                "提个pr",
                "盯一下",
                "修一下",
                "改代码",
                "调研一下",
                "please ",
                "assign ",
                "ask ",
                "create ",
                "draft ",
                "fix ",
                "prepare ",
            ],
        ) {
            return None;
        }
        let target = AgentTarget::from_text(text)?;
        Some(Self {
            proposal_id,
            target,
            title: clip(text, 42),
            instruction: text.clone(),
            source_speaker: turn.speaker_name.clone(),
            source_quote: text.clone(),
            elapsed_secs: turn.elapsed_secs,
            status: ProposalStatus::PendingApproval,
        })
    }
    pub fn meta(&self) -> String {
        format!(
            "{:02}:{:02} · {}",
            self.elapsed_secs / 60,
            self.elapsed_secs % 60,
            self.source_speaker
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DispatchReceipt {
    pub delivery_id: String,
}
pub trait TaskDispatchSink: Send + Sync {
    fn dispatch(&self, proposal: &AgentTaskProposal) -> Result<DispatchReceipt, String>;
}

/// The host selects the authorized Matrix room or webhook. Meeting text never
/// supplies a network destination. Use proposal_id as the idempotency key.
pub struct DispatchPayload {
    pub matrix_content: Value,
    pub webhook_json: Value,
}
pub struct MatrixAndWebhookDispatcher<F> {
    deliver: F,
}
impl<F> MatrixAndWebhookDispatcher<F>
where
    F: Fn(DispatchPayload) -> Result<DispatchReceipt, String> + Send + Sync,
{
    pub fn new(deliver: F) -> Self {
        Self { deliver }
    }
}
impl<F> TaskDispatchSink for MatrixAndWebhookDispatcher<F>
where
    F: Fn(DispatchPayload) -> Result<DispatchReceipt, String> + Send + Sync,
{
    fn dispatch(&self, p: &AgentTaskProposal) -> Result<DispatchReceipt, String> {
        let task = json!({"version":1,"proposal_id":p.proposal_id,"target":p.target,"instruction":p.instruction,"title":p.title,
            "source":{"speaker":p.source_speaker,"quote":p.source_quote,"elapsed_secs":p.elapsed_secs}});
        let body = format!(
            "【会议派单 · {}】\n{}\n来源：{}",
            p.target.label(),
            p.instruction,
            p.meta()
        );
        (self.deliver)(DispatchPayload {
            matrix_content: json!({"msgtype":"m.text","body":body,"m.mentions":{},"org.hagency.meeting.task":task}),
            webhook_json: task,
        })
    }
}

#[derive(Default)]
pub struct TaskDispatchRouter {
    sink: Option<Box<dyn TaskDispatchSink>>,
}
impl TaskDispatchRouter {
    pub fn set_sink(&mut self, sink: impl TaskDispatchSink + 'static) {
        self.sink = Some(Box::new(sink));
    }
    pub(crate) fn approve(&self, task: &mut AgentTaskProposal) -> Result<DispatchReceipt, String> {
        let sink = self.sink.as_ref().ok_or("No task transport configured")?;
        let receipt = sink.dispatch(task)?;
        task.status = ProposalStatus::Dispatched;
        Ok(receipt)
    }
}
