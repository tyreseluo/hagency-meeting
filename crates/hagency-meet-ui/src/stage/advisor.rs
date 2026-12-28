use super::*;
use crate::{UiAdvisorState, UiAgentTaskProposal, UiPersonalAgentOption};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Advisor {
    state: UiAdvisorState,
    thinking_since: Option<f64>,
    replies: VecDeque<WidgetRef>,
    pub(super) personal: Vec<(UiPersonalAgentOption, WidgetRef)>,
    cards: Vec<(UiAgentTaskProposal, WidgetRef)>,
}

impl MeetingStageView {
    pub(super) fn reset_advisor(&mut self, cx: &mut Cx) {
        self.widget(cx, ids!(advisor_input)).set_text(cx, "");
        replace_rows(cx, self.view(cx, ids!(advisor_feed)), vec![]);
        self.set_task_proposals(cx, vec![]);
        self.set_personal_agents(cx, vec![]);
        self.set_advisor_state(cx, true, false, "");
    }

    /// Apply the host-confirmed roster. A toggle request does not grant access.
    pub fn set_personal_agents(&mut self, cx: &mut Cx, agents: Vec<UiPersonalAgentOption>) {
        // Keep button identities stable when the host refreshes an unchanged roster.
        if !agents.is_empty()
            && self
                .state
                .advisor
                .personal
                .iter()
                .map(|(agent, _)| agent)
                .eq(agents.iter())
        {
            return;
        }
        let mut seen = HashSet::new();
        let mut chips = Vec::new();
        for agent in agents {
            if agent.id.trim().is_empty() || !seen.insert(agent.id.clone()) {
                continue;
            }
            let row = cx.with_vm(|vm| {
                let value = script_eval!(vm,{use mod.widgets.* PersonalAgentChip{}});
                WidgetRef::script_from_value(vm, value)
            });
            row.set_text(
                cx,
                if agent.name.trim().is_empty() {
                    &agent.id
                } else {
                    &agent.name
                },
            );
            if let Some(mut btn) = row.borrow_mut::<Button>() {
                btn.draw_bg.set_dyn_instance(
                    cx,
                    id!(selected),
                    &[if agent.active { 1. } else { 0. }],
                );
            }
            chips.push((agent, row));
        }
        self.widget(cx, ids!(whisper_btn))
            .set_visible(cx, !chips.is_empty());
        self.widget(cx, ids!(personal_card))
            .set_visible(cx, !chips.is_empty());
        let active = chips.iter().filter(|(agent, _)| agent.active).count();
        self.widget(cx, ids!(personal_summary))
            .set_text(cx, &format!("已带 {active} 个个人 Agent 入会"));
        let rows = chips.iter().map(|(_, row)| row.clone()).collect();
        self.state.advisor.personal = chips;
        if active == 0 {
            self.stop_unaddressed_whisper(cx);
        }
        replace_rows(cx, self.view(cx, ids!(personal_chips)), rows);
        self.redraw(cx);
    }

    pub fn set_advisor_state(&mut self, cx: &mut Cx, listening: bool, thinking: bool, topic: &str) {
        let advisor = &mut self.state.advisor;
        if thinking != advisor.state.thinking {
            advisor.thinking_since = thinking.then(Cx::monotonic_now);
        }
        advisor.state = UiAdvisorState {
            listening,
            thinking,
            topic: topic.trim().to_owned(),
        };
        let label = if thinking {
            "参谋响应中…"
        } else if listening {
            "静默旁听中 · 不抢话速记"
        } else {
            "已暂停旁听"
        };
        self.widget(cx, ids!(advisor_presence)).set_text(cx, label);
        self.widget(cx, ids!(advisor_pause))
            .set_text(cx, if listening { "暂停" } else { "继续" });
        self.widget(cx, ids!(advisor_light))
            .set_visible(cx, thinking || listening);
        let subtitle = self.widget(cx, ids!(advisor_topic));
        subtitle.set_visible(cx, !topic.trim().is_empty());
        subtitle.set_text(cx, topic.trim());
        self.redraw(cx);
    }

    pub(super) fn animate_advisor(&mut self, cx: &mut Cx) {
        if self.state.drawer != Drawer::Advisor {
            return;
        }
        let pulse = if let Some(start) = self.state.advisor.thinking_since {
            if !cx.next_frame_is_pending(self.state.animation) {
                self.state.animation = cx.new_next_frame();
            }
            0.7 + 0.3 * ((Cx::monotonic_now() - start) as f32 * 5.).sin()
        } else {
            0.
        };
        if let Some(mut light) = self.view(cx, ids!(advisor_light)).borrow_mut() {
            light.draw_bg.set_dyn_instance(cx, id!(pulse), &[pulse]);
        }
    }

    /// The caller must route private replies only to the requester's view.
    pub fn push_advisor_reply(&mut self, cx: &mut Cx, title: &str, body: &str, is_private: bool) {
        let mut row = cx.with_vm(|vm| {
            let value = script_eval!(vm,{use mod.widgets.* AdvisorInsight{}});
            WidgetRef::script_from_value(vm, value)
        });
        if is_private {
            script_apply_eval!(cx,row,{draw_bg +: {color: #x163B44}});
        }
        row.widget(cx, ids!(insight_label)).set_text(
            cx,
            if is_private {
                "私密补课"
            } else {
                "参谋建议"
            },
        );
        row.widget(cx, ids!(insight_title)).set_text(cx, title);
        row.widget(cx, ids!(insight_title))
            .set_visible(cx, !title.is_empty());
        row.widget(cx, ids!(insight_body)).set_text(cx, body);
        let replies = &mut self.state.advisor.replies;
        replies.push_front(row);
        replies.truncate(50);
        let rows = replies.iter().cloned().collect();
        replace_rows(cx, self.view(cx, ids!(advisor_feed)), rows);
        self.view(cx, ids!(advisor_scroll))
            .set_scroll_pos(cx, dvec2(0., 0.));
        self.redraw(cx);
    }

    /// Supply the authoritative snapshot again after approval or dismissal,
    /// including on transport failure. Never mark a task sent on click alone.
    pub fn set_task_proposals(&mut self, cx: &mut Cx, proposals: Vec<UiAgentTaskProposal>) {
        let mut seen = HashSet::new();
        let mut cards = Vec::new();
        for task in proposals {
            if task.proposal_id.trim().is_empty() || !seen.insert(task.proposal_id.clone()) {
                continue;
            }
            let row = cx.with_vm(|vm| {
                let value = script_eval!(vm,{use mod.widgets.* AdvisorTask{}});
                WidgetRef::script_from_value(vm, value)
            });
            row.widget(cx, ids!(task_target))
                .set_text(cx, &task.target_label);
            row.widget(cx, ids!(task_title)).set_text(cx, &task.title);
            row.widget(cx, ids!(task_detail)).set_text(cx, &task.detail);
            row.widget(cx, ids!(task_meta)).set_text(cx, &task.meta);
            row.widget(cx, ids!(task_actions))
                .set_visible(cx, !task.dispatched);
            if task.dispatched {
                let status = row.widget(cx, ids!(task_status));
                status.set_text(cx, &format!("✓ 已派发至 {}", task.target_label));
                status.set_visible(cx, true);
            }
            cards.push((task, row));
        }
        let pending = cards.iter().any(|(p, _)| !p.dispatched);
        self.widget(cx, ids!(advisor_dot)).set_visible(cx, pending);
        self.widget(cx, ids!(task_heading))
            .set_visible(cx, !cards.is_empty());
        self.widget(cx, ids!(task_heading)).set_text(
            cx,
            if pending {
                "待确认派单"
            } else {
                "派单记录"
            },
        );
        let rows = cards.iter().map(|(_, row)| row.clone()).collect();
        self.state.advisor.cards = cards;
        replace_rows(cx, self.view(cx, ids!(proposal_list)), rows);
        self.redraw(cx);
    }

    pub(super) fn advisor_actions(&mut self, cx: &mut Cx, a: &Actions) {
        for (agent, row) in &self.state.advisor.personal {
            if row.as_button().clicked(a) {
                cx.action(MeetUiAction::TogglePersonalAgent {
                    agent_id: agent.id.clone(),
                    active: !agent.active,
                });
                // Revoke the last recipient immediately. Enabling a recipient
                // still requires a confirmed roster from the host.
                if agent.active
                    && !self
                        .state
                        .advisor
                        .personal
                        .iter()
                        .any(|(other, _)| other.active && other.id != agent.id)
                {
                    let options = self
                        .state
                        .advisor
                        .personal
                        .iter()
                        .map(|(option, _)| UiPersonalAgentOption {
                            active: false,
                            ..option.clone()
                        })
                        .collect();
                    self.set_personal_agents(cx, options);
                }
                return;
            }
        }
        if self.button(cx, ids!(advisor_pause)).clicked(a) {
            cx.action(MeetUiAction::SetAdvisorListening(
                !self.state.advisor.state.listening,
            ));
        } else if self.button(cx, ids!(ask_advisor_btn)).clicked(a) {
            cx.action(MeetUiAction::AskMeetingAdvisor { prompt: None });
        } else if self.button(cx, ids!(catch_up_btn)).clicked(a) {
            cx.action(MeetUiAction::RequestAdvisorCatchUp);
        } else if self.button(cx, ids!(advisor_send)).clicked(a) {
            let input = self.widget(cx, ids!(advisor_input));
            let text = input.text();
            if !text.trim().is_empty() {
                cx.action(MeetUiAction::AskMeetingAdvisor {
                    prompt: Some(text.trim().to_owned()),
                });
                input.set_text(cx, "");
            }
        } else {
            for (task, row) in &self.state.advisor.cards {
                let buttons = row.widget(cx, ids!(task_actions));
                if task.dispatched || !buttons.visible() {
                    continue;
                }
                let proposal_id = task.proposal_id.clone();
                if row.button(cx, ids!(approve_task)).clicked(a) {
                    cx.action(MeetUiAction::ApproveAdvisorTask { proposal_id });
                } else if row.button(cx, ids!(dismiss_task)).clicked(a) {
                    cx.action(MeetUiAction::DismissAdvisorTask { proposal_id });
                } else {
                    continue;
                }
                buttons.set_visible(cx, false);
                let status = row.widget(cx, ids!(task_status));
                status.set_text(cx, "处理中…");
                status.set_visible(cx, true);
                self.redraw(cx);
                break;
            }
        }
    }
}
