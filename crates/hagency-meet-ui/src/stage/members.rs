use super::*;

fn role_label(role: ParticipantRole) -> &'static str {
    match role {
        ParticipantRole::Host => "主持人",
        ParticipantRole::CoHost => "联席主持",
        ParticipantRole::Member => "成员",
        ParticipantRole::Guest => "访客",
    }
}

fn speaking(peer: &ParticipantSummary) -> bool {
    !peer.audio_muted && peer.speaking_level > 0.08
}

// Audio levels change much faster than the roster. Rebuild only when a
// visible field, command, or the speaking threshold changes.
pub(super) fn row_changed(a: &ParticipantSummary, b: &ParticipantSummary) -> bool {
    a.peer_id != b.peer_id
        || a.display_name != b.display_name
        || a.role != b.role
        || a.audio_muted != b.audio_muted
        || a.unmute_blocked != b.unmute_blocked
        || a.video_muted != b.video_muted
        || a.hand_raised != b.hand_raised
        || a.personal_agent_count != b.personal_agent_count
        || a.personal_agents != b.personal_agents
        || a.screen_sharing != b.screen_sharing
        || speaking(a) != speaking(b)
}

fn avatar(cx: &mut Cx, row: &WidgetRef, name: &str, active: bool) {
    row.widget(cx, ids!(initial))
        .set_text(cx, &name.trim().chars().next().unwrap_or('?').to_string());
    if let Some(mut v) = row.view(cx, ids!(medallion)).borrow_mut() {
        v.draw_bg
            .set_dyn_instance(cx, id!(hue_idx), &[crate::video::hue_index(name)]);
        v.draw_bg
            .set_dyn_instance(cx, id!(speaking), &[if active { 1. } else { 0. }]);
    }
}

fn participant_row(cx: &mut Cx, row: &WidgetRef, peer: &ParticipantSummary, local: bool) {
    avatar(cx, row, &peer.display_name, speaking(peer));
    let suffix = if local { "（我）" } else { "" };
    row.widget(cx, ids!(person))
        .set_text(cx, &format!("{}{suffix}", peer.display_name));
    row.widget(cx, ids!(role))
        .set_text(cx, role_label(peer.role));
    let agents = row.widget(cx, ids!(member_agents));
    agents.set_visible(cx, peer.personal_agent_count > 0);
    let mut tag = format!("✦ {} Agent", peer.personal_agent_count);
    if !peer.personal_agents.is_empty() {
        tag.push_str(&format!(" ({})", peer.personal_agents.join(", ")));
    }
    agents.set_text(cx, &tag);
    let status = if peer.unmute_blocked {
        "已禁麦"
    } else if peer.screen_sharing {
        "正在共享屏幕"
    } else if peer.hand_raised {
        "已举手"
    } else if speaking(peer) {
        "发言中"
    } else {
        ""
    };
    let activity = row.widget(cx, ids!(activity));
    activity.set_visible(cx, !status.is_empty());
    activity.set_text(cx, status);
    row.widget(cx, ids!(hand_signal))
        .set_visible(cx, peer.hand_raised);
    row.widget(cx, ids!(screen_signal))
        .set_visible(cx, peer.screen_sharing);
    row.widget(cx, ids!(mic_live))
        .set_visible(cx, !peer.audio_muted);
    row.widget(cx, ids!(mic_off))
        .set_visible(cx, peer.audio_muted);
    row.widget(cx, ids!(cam_live))
        .set_visible(cx, !peer.video_muted);
    row.widget(cx, ids!(cam_off))
        .set_visible(cx, peer.video_muted);
}

impl MeetingStageView {
    fn can_moderate(&self, peer: &ParticipantSummary) -> bool {
        if self.state.local_peer.as_ref() == Some(&peer.peer_id) {
            return false;
        }
        match self.state.local_role {
            ParticipantRole::Host => peer.role != ParticipantRole::Host,
            ParticipantRole::CoHost => {
                matches!(peer.role, ParticipantRole::Member | ParticipantRole::Guest)
            }
            _ => false,
        }
    }
    pub(super) fn clear_claim(&self, cx: &mut Cx) {
        self.widget(cx, ids!(claim_host_box)).set_visible(cx, false);
        self.widget(cx, ids!(claim_host_input)).set_text(cx, "");
    }
    pub(super) fn sync_host_controls(&self, cx: &mut Cx) {
        self.widget(cx, ids!(host_controls))
            .set_visible(cx, self.is_moderator());
        self.widget(cx, ids!(claim_host_open))
            .set_visible(cx, !self.is_host());
        if self.is_host() {
            self.clear_claim(cx);
        }
        let pin = self
            .state
            .host_passcode
            .as_deref()
            .filter(|_| self.is_host());
        self.widget(cx, ids!(host_pin_bar))
            .set_visible(cx, pin.is_some());
        self.widget(cx, ids!(host_pin)).set_text(
            cx,
            &pin.map_or_else(String::new, |pin| format!("主持人密码：{pin}")),
        );
    }

    pub(super) fn refresh_members(&mut self, cx: &mut Cx) {
        let show_waiting = self.is_moderator() && !self.state.waiting.is_empty();
        self.widget(cx, ids!(waiting_dot))
            .set_visible(cx, show_waiting);
        let count = self.state.participants.len();
        self.widget(cx, ids!(members))
            .set_text(cx, &format!("成员({count})"));
        if self.state.drawer != Drawer::Members {
            self.state.member_views.clear();
            self.state.waiting_views.clear();
            return;
        }
        // Keep widget identities stable during volume and presence updates
        // so a pointer-down can still complete on the same participant.
        let mut old_members = std::mem::take(&mut self.state.member_views);
        let mut old_waiting = std::mem::take(&mut self.state.waiting_views);
        self.widget(cx, ids!(panel_title))
            .set_text(cx, &format!("参会成员 ({count})"));
        self.widget(cx, ids!(waiting_section))
            .set_visible(cx, show_waiting);
        self.widget(cx, ids!(waiting_title))
            .set_text(cx, &format!("等候室 ({})", self.state.waiting.len()));
        let mut waiting = Vec::new();
        if show_waiting {
            for (wait_id, name) in &self.state.waiting {
                let row = old_waiting.remove(wait_id).unwrap_or_else(|| {
                    cx.with_vm(|vm| {
                        let value = script_eval!(vm,{use mod.widgets.* MeetWaitingRow{}});
                        WidgetRef::script_from_value(vm, value)
                    })
                });
                self.state
                    .waiting_views
                    .insert(wait_id.clone(), row.clone());
                avatar(cx, &row, name, false);
                row.widget(cx, ids!(person)).set_text(cx, name);
                waiting.push(row);
            }
        }
        let mut people = Vec::new();
        let query = &self.state.search;
        for participant in &self.state.participants {
            let local = self.state.local_peer.as_ref() == Some(&participant.peer_id);
            let mut local_summary;
            let peer = if local {
                local_summary = participant.clone();
                local_summary.role = self.state.local_role;
                local_summary.unmute_blocked = self.state.self_unmute_blocked;
                &local_summary
            } else {
                participant
            };
            if !query.is_empty()
                && !peer.display_name.to_lowercase().contains(query)
                && !role_label(peer.role).contains(query)
            {
                continue;
            }
            let row = old_members.remove(&peer.peer_id).unwrap_or_else(|| {
                cx.with_vm(|vm| {
                    let value = script_eval!(vm,{use mod.widgets.* MeetMemberRow{}});
                    WidgetRef::script_from_value(vm, value)
                })
            });
            self.state
                .member_views
                .insert(peer.peer_id.clone(), row.clone());
            participant_row(cx, &row, peer, local);
            let controls = self.can_moderate(peer);
            row.widget(cx, ids!(member_actions))
                .set_visible(cx, controls);
            row.widget(cx, ids!(cohost_btn))
                .set_visible(cx, controls && self.is_host());
            if controls {
                row.widget(cx, ids!(first)).set_text(
                    cx,
                    if peer.audio_muted {
                        "邀请开麦"
                    } else {
                        "静音"
                    },
                );
                row.widget(cx, ids!(forbid_mic)).set_text(
                    cx,
                    if peer.unmute_blocked {
                        "解除禁麦"
                    } else {
                        "禁麦"
                    },
                );
                row.widget(cx, ids!(cohost_btn)).set_text(
                    cx,
                    if peer.role == ParticipantRole::CoHost {
                        "取消联席"
                    } else {
                        "设联席"
                    },
                );
            }
            people.push(row);
        }
        self.widget(cx, ids!(no_matches))
            .set_visible(cx, people.is_empty() && !query.is_empty());
        replace_rows(cx, self.view(cx, ids!(waiting_list)), waiting);
        replace_rows(cx, self.view(cx, ids!(people)), people);
        self.redraw(cx);
    }

    pub(super) fn member_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if let Some(query) = self.text_input(cx, ids!(member_search)).changed(actions) {
            self.state.search = query.trim().to_lowercase();
            self.view(cx, ids!(roster))
                .set_scroll_pos(cx, dvec2(0., 0.));
            self.refresh_members(cx);
        }
        let clicked = |id| self.button(cx, &[id]).clicked(actions);
        if self.is_host() && clicked(id!(copy_host_pin)) {
            if let Some(pin) = &self.state.host_passcode {
                cx.copy_to_clipboard(pin);
                self.show_toast(cx, "主持人密码已复制到剪贴板。", false);
            }
            return;
        }
        if !self.is_host() {
            let form = self.widget(cx, ids!(claim_host_box));
            if clicked(id!(claim_host_open)) {
                if form.visible() {
                    self.clear_claim(cx);
                } else {
                    form.set_visible(cx, true);
                }
                self.redraw(cx);
                return;
            }
            if form.visible() && clicked(id!(claim_host_cancel)) {
                self.clear_claim(cx);
                self.redraw(cx);
                return;
            }
            if form.visible() && clicked(id!(claim_host_submit)) {
                let input = self.widget(cx, ids!(claim_host_input));
                let text = input.text();
                let pin = text.trim();
                if hagency_meet_proto::validate_passcode(pin) {
                    input.set_text(cx, "");
                    cx.action(MeetUiAction::ClaimHost {
                        host_passcode: pin.to_owned(),
                    });
                } else {
                    self.show_toast(cx, "请输入 6 位数字主持人密码。", true);
                }
                return;
            }
        }
        if !self.is_moderator() {
            return;
        }
        let command = if clicked(id!(mute_all)) || clicked(id!(forbid_all_mic)) {
            Some(Command::MuteAll {
                allow_self_unmute: clicked(id!(mute_all)),
            })
        } else if clicked(id!(lock)) {
            Some(Command::SetLocked {
                locked: !self.state.locked,
            })
        } else if clicked(id!(guest_share)) {
            Some(Command::SetGuestScreenShare {
                allowed: !self.state.guest_share_allowed,
            })
        } else if !self.state.waiting.is_empty() && clicked(id!(admit_all)) {
            Some(Command::AdmitAllWaiting)
        } else {
            self.row_command(cx, actions)
        };
        if let Some(cmd) = command {
            cx.action(MeetUiAction::HostControl(cmd));
        }
    }

    // Resolve against the current roster so a role change between pointer
    // down and release cannot leave a stale command attached to a reused row.
    fn row_command(&self, cx: &Cx, actions: &Actions) -> Option<Command> {
        for (id, row) in &self.state.waiting_views {
            if row.button(cx, ids!(first)).clicked(actions) {
                return Some(Command::AdmitWaiting {
                    wait_id: id.clone(),
                });
            }
            if row.button(cx, ids!(second)).clicked(actions) {
                return Some(Command::RejectWaiting {
                    wait_id: id.clone(),
                });
            }
        }
        self.state
            .participants
            .iter()
            .filter(|p| self.can_moderate(p))
            .find_map(|peer| {
                let row = self.state.member_views.get(&peer.peer_id)?;
                let clicked = |id| row.button(cx, &[id]).clicked(actions);
                let id = &peer.peer_id;
                if clicked(id!(first)) {
                    Some(if peer.audio_muted {
                        Command::RequestUnmute {
                            peer_id: id.clone(),
                        }
                    } else {
                        Command::MutePeer {
                            peer_id: id.clone(),
                        }
                    })
                } else if clicked(id!(forbid_mic)) {
                    Some(Command::SetPeerUnmuteAllowed {
                        peer_id: id.clone(),
                        allow_self_unmute: peer.unmute_blocked,
                    })
                } else if self.is_host() && clicked(id!(cohost_btn)) {
                    Some(Command::SetCoHost {
                        peer_id: id.clone(),
                        is_cohost: peer.role != ParticipantRole::CoHost,
                    })
                } else if clicked(id!(second)) {
                    Some(Command::KickPeer {
                        peer_id: id.clone(),
                        ban_rejoin: false,
                    })
                } else {
                    None
                }
            })
    }
}
