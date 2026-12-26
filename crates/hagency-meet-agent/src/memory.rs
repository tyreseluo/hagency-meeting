use crate::tasks::{AgentTaskProposal, ProposalStatus};
use serde::Serialize;
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptTurn {
    pub peer_id: String,
    pub speaker_name: String,
    pub text: String,
    pub elapsed_secs: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatTurn {
    pub sender_peer_id: String,
    pub sender_name: String,
    pub text: String,
    pub elapsed_secs: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ScreenContextHint {
    pub presenter_name: String,
    pub title_or_ocr_summary: String,
    pub width: u32,
    pub height: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MeetingDecision {
    pub speaker_name: String,
    pub text: String,
    pub elapsed_secs: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MeetingTurn {
    pub peer_id: String,
    pub speaker_name: String,
    pub text: String,
    pub elapsed_secs: u64,
    pub is_chat: bool,
}

#[derive(Default, Debug)]
pub struct RollingMeetingMemory {
    pub turns: VecDeque<MeetingTurn>,
    pub current_topic: String,
    pub key_points: Vec<String>,
    pub decisions: Vec<MeetingDecision>,
    pub open_questions: Vec<String>,
    pub proposals: Vec<AgentTaskProposal>,
    pub screen: Option<ScreenContextHint>,
}

pub(crate) fn clip(text: &str, limit: usize) -> String {
    text.trim().chars().take(limit).collect()
}

pub(crate) fn any(text: &str, tokens: &[&str]) -> bool {
    tokens.iter().any(|token| text.contains(token))
}

fn remember<T: PartialEq>(items: &mut Vec<T>, value: T) {
    if !items.contains(&value) {
        if items.len() >= 32 {
            items.remove(0);
        }
        items.push(value);
    }
}

impl RollingMeetingMemory {
    pub(crate) fn screen(&mut self, hint: Option<ScreenContextHint>) {
        self.screen = hint.map(|mut h| {
            h.title_or_ocr_summary = clip(&h.title_or_ocr_summary, 1024);
            h.presenter_name = clip(&h.presenter_name, 96);
            h
        });
    }

    pub(crate) fn record(&mut self, turn: MeetingTurn, is_query: bool, id: String) {
        let lower = turn.text.to_lowercase();
        if !is_query {
            let topic = [
                "议题：",
                "议题:",
                "主题：",
                "今天讨论",
                "现在讨论",
                "接下来讨论",
                "topic:",
                "let's discuss ",
            ]
            .iter()
            .find_map(|prefix| {
                lower
                    .starts_with(prefix)
                    .then(|| &turn.text[prefix.len()..])
            });
            if let Some(value) = topic.filter(|s| !s.trim().is_empty()) {
                self.current_topic = clip(value, 100);
            } else if self.current_topic.is_empty() {
                self.current_topic = clip(&turn.text, 80);
            }
            let question = any(
                &lower,
                &[
                    "?",
                    "？",
                    "未决",
                    "待确认",
                    "风险",
                    "分歧",
                    "担心",
                    "risk",
                    "unresolved",
                    "blocker",
                ],
            );
            let decision = any(
                &lower,
                &[
                    "决定",
                    "拍板",
                    "就这么定",
                    "达成一致",
                    "确认采用",
                    "结论是",
                    "agreed to",
                    "we decided",
                    "decision:",
                    "approved the",
                ],
            ) && !any(
                &lower,
                &[
                    "?",
                    "？",
                    "吗",
                    "是否",
                    "如果",
                    "还没",
                    "未决定",
                    "没有决定",
                    "不决定",
                    "没拍板",
                    "尚未",
                    "建议",
                    "not decided",
                    "haven't",
                    "if we",
                ],
            );
            if decision {
                remember(
                    &mut self.decisions,
                    MeetingDecision {
                        speaker_name: turn.speaker_name.clone(),
                        text: turn.text.clone(),
                        elapsed_secs: turn.elapsed_secs,
                    },
                );
            } else if question {
                remember(&mut self.open_questions, turn.text.clone());
            } else if turn.text.chars().count() >= 4 {
                remember(&mut self.key_points, turn.text.clone());
            }
            if let Some(task) = AgentTaskProposal::extract(&turn, id) {
                let duplicate = self.proposals.iter().any(|p| {
                    p.target == task.target
                        && p.source_speaker == task.source_speaker
                        && p.source_quote == task.source_quote
                });
                if !duplicate {
                    // Never evict a pending approval to make room for new work.
                    if self.proposals.len() >= 64 {
                        if let Some(i) = self
                            .proposals
                            .iter()
                            .position(|p| p.status != ProposalStatus::PendingApproval)
                        {
                            self.proposals.remove(i);
                        }
                    }
                    if self.proposals.len() < 64 {
                        self.proposals.push(task);
                    }
                }
            }
        }
        if self.turns.len() >= 200 {
            self.turns.pop_front();
        }
        self.turns.push_back(turn);
    }
}
