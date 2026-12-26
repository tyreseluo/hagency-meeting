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
        || a.video_muted != b.video_muted
        || a.hand_raised != b.hand_raised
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
    let status = if peer.screen_sharing {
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
    if let Some(mut v) = row.view(cx, ids!(signals)).borrow_mut() {
        for (id, flag) in [
            (id!(muted), peer.audio_muted),
            (id!(camera_off), peer.video_muted),
        ] {
            v.draw_bg
                .set_dyn_instance(cx, id, &[if flag { 1. } else { 0. }]);
        }
    }
}

impl MeetingStageView {
    fn can_admit(&self) -> bool {
        self.state.host
            || self.state.participants.iter().any(|p| {
                self.state.local_peer.as_ref() == Some(&p.peer_id)
                    && p.role == ParticipantRole::CoHost
            })
    }

    pub(super) fn refresh_members(&mut self, cx: &mut Cx) {
        let show_waiting = self.can_admit() && !self.state.waiting.is_empty();
        self.widget(cx, ids!(waiting_dot))
            .set_visible(cx, show_waiting);
        let count = self.state.participants.len();
        self.widget(cx, ids!(members))
            .set_text(cx, &format!("成员({count})"));
        self.state.rows.clear();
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
                self.state.rows.push((
                    row.clone(),
                    Command::AdmitWaiting {
                        wait_id: wait_id.clone(),
                    },
                    Command::RejectWaiting {
                        wait_id: wait_id.clone(),
                    },
                ));
                waiting.push(row);
            }
        }
        let mut people = Vec::new();
        let query = &self.state.search;
        for peer in &self.state.participants {
            if !query.is_empty()
                && !peer.display_name.to_lowercase().contains(query)
                && !role_label(peer.role).contains(query)
            {
                continue;
            }
            let local = self.state.local_peer.as_ref() == Some(&peer.peer_id);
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
            let controls = self.state.host && !local && peer.role != ParticipantRole::Host;
            row.widget(cx, ids!(member_actions))
                .set_visible(cx, controls);
            if controls {
                let peer_id = peer.peer_id.clone();
                let first = if peer.audio_muted {
                    row.widget(cx, ids!(first)).set_text(cx, "请求开麦");
                    Command::RequestUnmute {
                        peer_id: peer_id.clone(),
                    }
                } else {
                    row.widget(cx, ids!(first)).set_text(cx, "静音");
                    Command::MutePeer {
                        peer_id: peer_id.clone(),
                    }
                };
                self.state.rows.push((
                    row.clone(),
                    first,
                    Command::KickPeer {
                        peer_id,
                        ban_rejoin: false,
                    },
                ));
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
        let command = if self.state.host && clicked(id!(mute_all)) {
            Some(Command::MuteAll {
                allow_self_unmute: true,
            })
        } else if self.state.host && clicked(id!(lock)) {
            Some(Command::SetLocked {
                locked: !self.state.locked,
            })
        } else if self.state.host && clicked(id!(guest_share)) {
            Some(Command::SetGuestScreenShare {
                allowed: !self.state.guest_share_allowed,
            })
        } else if self.can_admit() && !self.state.waiting.is_empty() && clicked(id!(admit_all)) {
            Some(Command::AdmitAllWaiting)
        } else {
            self.state.rows.iter().find_map(|(row, first, second)| {
                if row.button(cx, ids!(first)).clicked(actions) {
                    Some(first.clone())
                } else if row.button(cx, ids!(second)).clicked(actions) {
                    Some(second.clone())
                } else {
                    None
                }
            })
        };
        if let Some(cmd) = command {
            cx.action(MeetUiAction::HostControl(cmd));
        }
    }
}
