use super::*;

impl App {
    pub(super) fn actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.button(cx, ids!(cancel_wait)).clicked(actions) {
            self.reset(cx, true);
            return;
        }
        if self.ui.button(cx, ids!(confirm)).clicked(actions) {
            self.ui.widget(cx, ids!(banner)).set_visible(cx, false);
            match std::mem::take(&mut self.state.prompt) {
                Prompt::Share => self.start_screen_share(cx),
                Prompt::Unlock => self.send(cx, "unlock_audio", json!({})),
                Prompt::Copy(text) => self.send(cx, "copy_text", json!({"text":text})),
                Prompt::Unmute => self.send(cx, "set_mic", json!({"enabled":true})),
                Prompt::None => {}
            }
        } else if self.ui.button(cx, ids!(dismiss)).clicked(actions) {
            self.ui.widget(cx, ids!(banner)).set_visible(cx, false);
            self.state.prompt = Prompt::None;
        }
        for action in actions {
            if let Some(action) = action.downcast_ref::<Action>() {
                self.action(cx, action.clone());
            }
            if let Some(copy) = action.downcast_ref::<hagency_meet_ui::CopyMeetingInvitation>() {
                self.send(cx, "copy_text", json!({"text":copy.0}));
            }
        }
    }

    fn host_name(&mut self) -> &str {
        if self.state.name.is_empty() {
            self.state.name = "主持人".into();
        }
        &self.state.name
    }
    fn start_screen_share(&self, cx: &mut Cx) {
        self.send(
            cx,
            "start_screen_share",
            json!({"share_audio": self.state.share_audio}),
        );
    }
    fn share(&mut self, cx: &mut Cx) {
        if self
            .state
            .peers
            .iter()
            .any(|p| p.screen_sharing && p.peer_id != self.state.own)
        {
            self.signal(cx, Client::RequestScreenShare);
            self.sync_media(cx);
            self.notice(cx, "已向演示者申请接替共享", false);
        } else {
            self.start_screen_share(cx);
        }
    }
    fn action(&mut self, cx: &mut Cx, action: Action) {
        match action {
            Action::OpenJoinDialog {
                share_screen_immediately,
            } => {
                self.page(cx, Page::Join);
                if let Some(mut v) = self
                    .ui
                    .widget(cx, ids!(join_dialog))
                    .borrow_mut::<JoinMeetingDialogView>()
                {
                    v.prepare(cx, &self.state.name, share_screen_immediately);
                    v.set_screen_share_audio(cx, self.state.share_audio);
                }
            }
            Action::JoinDirect {
                meeting_code,
                display_name,
                passcode,
                microphone,
                camera,
                share_screen_immediately,
                ..
            } => {
                self.state.name = display_name;
                self.state.share_on_join = share_screen_immediately;
                if self.open_lobby(cx, &meeting_code, passcode.as_deref(), false) {
                    if microphone {
                        self.send(cx, "set_mic", json!({"enabled":true}));
                    }
                    if camera {
                        self.send(cx, "set_camera", json!({"enabled":true}));
                    }
                    self.join(cx, passcode.as_deref().unwrap_or_default(), false);
                }
            }
            Action::StartQuickMeeting { with_video, .. } => {
                if let Some(mut hub) = self.ui.widget(cx, ids!(hub)).borrow_mut::<MeetingHubView>()
                {
                    hub.set_busy_action(cx, Some("quick"));
                }
                self.state.quick = true;
                if with_video {
                    self.send(cx, "set_camera", json!({"enabled":true}));
                }
                let name = self.host_name().to_owned();
                self.send(cx, "unlock_audio", json!({}));
                self.send(
                    cx,
                    "create_meeting",
                    json!({
                        "direct_join": true,
                        "title": format!("{name}的快速会议"),
                        "host_display_name": name,
                        "guest_join_policy": "passcode_direct"
                    }),
                );
            }
            Action::ScheduleMeetingRequested => {
                self.page(cx, Page::Schedule);
                let dialog = self.ui.widget(cx, ids!(schedule_dialog));
                dialog.widget(cx, ids!(matrix)).set_visible(cx, false);
                for field in [id!(schedule_pass), id!(host_passcode)] {
                    dialog.widget(cx, &[field]).set_text(cx, "");
                }
            }
            Action::Schedule {
                title,
                start_ms,
                duration_minutes,
                passcode,
                host_passcode,
                policy,
                ..
            } => {
                self.state.quick = false;
                let name = self.host_name().to_owned();
                self.send(
                    cx,
                    "create_meeting",
                    json!({
                        "title": title,
                        "host_display_name": name,
                        "passcode": passcode,
                        "host_passcode": host_passcode,
                        "guest_join_policy": policy,
                        "scheduled_start_ms": start_ms,
                        "scheduled_end_ms": start_ms+i64::from(duration_minutes)*60_000
                    }),
                );
            }
            Action::EnterActiveMeeting(m) => {
                self.open_lobby(cx, &m.meeting_code, m.passcode.as_deref(), true);
            }
            Action::JoinFromTimelineCard {
                meeting_code,
                passcode,
                ..
            } => {
                self.open_lobby(cx, &meeting_code, passcode.as_deref(), true);
            }
            Action::OpenPreJoin {
                meeting_code,
                passcode,
                with_video,
                share_screen_immediately,
                ..
            } => {
                self.state.share_on_join = share_screen_immediately;
                if let Some(code) = meeting_code {
                    if self.open_lobby(cx, &code, passcode.as_deref(), true) && with_video {
                        self.send(cx, "set_camera", json!({"enabled":true}));
                    }
                } else {
                    self.action(
                        cx,
                        Action::OpenJoinDialog {
                            share_screen_immediately,
                        },
                    );
                }
            }
            Action::CloseModalDialog => self.page(cx, Page::Hub),
            Action::CancelPreJoin => self.reset(cx, true),
            Action::Join { .. } => {
                let lobby = self.ui.widget(cx, ids!(lobby));
                self.state.name = lobby
                    .widget(cx, ids!(display_name))
                    .text()
                    .trim()
                    .to_owned();
                self.join(cx, lobby.widget(cx, ids!(passcode)).text().trim(), false);
            }
            Action::PickDevice { kind, index } => {
                self.state.devices[kind as usize] = index;
                let kind = match kind {
                    DeviceKind::Speaker => "speaker",
                    DeviceKind::Microphone => "audio",
                    DeviceKind::Camera => "video",
                };
                self.send(cx, "pick_device", json!({"kind":kind,"index":index}));
            }
            Action::SetMicrophone(enabled) => self.send(cx, "set_mic", json!({"enabled":enabled})),
            Action::SetCamera(enabled) => self.send(cx, "set_camera", json!({"enabled":enabled})),
            Action::SetScreenSharing(true) | Action::StartScreenShareWithSource { .. } => {
                self.share(cx)
            }
            Action::SetScreenSharing(false) => self.send(cx, "stop_screen_share", json!({})),
            Action::SetLandscapeFullscreen(enabled) => {
                self.send(cx, "set_landscape_fullscreen", json!({"enabled": enabled}));
            }
            Action::SetScreenShareAudio(enabled) => {
                self.state.share_audio = enabled;
                self.state.screen_audio &= enabled;
                self.stage(cx, |s, cx| {
                    s.set_screen_share_audio(cx, enabled, self.state.screen_audio)
                });
                self.send(cx, "set_share_audio", json!({"enabled": enabled}));
            }
            Action::SetScreenShareQuality(mode) => {
                self.state.quality = mode;
                let mode = match mode {
                    Mode::Auto => "auto",
                    Mode::Ultra2K => "ultra",
                    Mode::Fhd1080p60 => "fhd",
                    Mode::Hd720p30 => "hd",
                };
                self.send(cx, "set_share_quality", json!({"mode":mode}));
            }
            Action::RespondScreenShareTakeover {
                request_id,
                approved,
            } => self.signal(
                cx,
                Client::RespondScreenShareRequest {
                    request_id,
                    approved,
                },
            ),
            Action::SetHandRaised(raised) => self.signal(cx, Client::RaiseHand { raised }),
            Action::ClaimHost { host_passcode } => {
                self.signal(cx, Client::ClaimHost { host_passcode })
            }
            Action::HostControl(command) => self.signal(cx, Client::HostControl { command }),
            Action::SendChat(text) => self.signal(cx, Client::ChatMessage { text }),
            Action::ToggleRecording => self.signal(
                cx,
                Client::SetRecordingState {
                    recording: !self.state.recording,
                },
            ),
            Action::ShareInviteToMatrixRoom { meeting } => {
                self.send(cx, "copy_text", json!({"text":invitation(&meeting)}))
            }
            Action::LeaveOrEndMeeting { end_for_all: true } => self.signal(
                cx,
                Client::HostControl {
                    command: Control::EndMeetingForAll,
                },
            ),
            Action::LeaveOrEndMeeting { end_for_all: false } => self.reset(cx, true),
            Action::TogglePersonalAgent { agent_id, active } => {
                if let Some(a) = self.state.agents.iter_mut().find(|a| a.id == agent_id) {
                    a.active = active;
                }
                self.signal(
                    cx,
                    Client::UpdatePersonalAgents {
                        agents: self.selected_agents(),
                    },
                );
                self.stage(cx, |s, cx| {
                    s.set_personal_agents(cx, self.state.agents.clone())
                });
            }
            Action::SetPrivateWhisper(enabled) => {
                let agents = self.selected_agents();
                self.send(
                    cx,
                    "set_local_whisper",
                    json!({"enabled":enabled,"agents":agents}),
                );
                self.stage(cx, |s, cx| {
                    s.set_private_whisper(cx, enabled, 0., agents.len())
                });
            }
            Action::MinimizeToPiP => self.send(cx, "picture_in_picture", json!({})),
            Action::AskMeetingAdvisor { .. }
            | Action::RequestAdvisorCatchUp
            | Action::SetAdvisorListening(_)
            | Action::ApproveAdvisorTask { .. }
            | Action::DismissAdvisorTask { .. } => {
                self.notice(cx, "请在 Hagency 客户端使用会议顾问", false)
            }
            _ => {}
        }
    }
    fn selected_agents(&self) -> Vec<String> {
        self.state
            .agents
            .iter()
            .filter(|a| a.active)
            .map(|a| a.name.clone())
            .collect()
    }
}
