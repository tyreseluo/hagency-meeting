use super::*;

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
fn number(value: &Value) -> u32 {
    value.as_u64().unwrap_or_default() as u32
}

fn quality(e: &Value) -> UiNetworkQuality {
    UiNetworkQuality {
        bars: number(&e["bars"]).min(4) as u8,
        rtt_ms: e["rtt_ms"].as_u64().map(|v| v as u32),
        jitter_ms: e["jitter_ms"].as_u64().map(|v| v as u32),
        loss_up_pct: e["loss_up_pct"].as_f64().unwrap_or_default() as f32,
        loss_down_pct: e["loss_down_pct"].as_f64().unwrap_or_default() as f32,
        bitrate_up_kbps: number(&e["bitrate_up_kbps"]),
        bitrate_down_kbps: number(&e["bitrate_down_kbps"]),
        width: number(&e["width"]),
        height: number(&e["height"]),
        fps: number(&e["fps"]),
        transport: string(&e["transport"]).into(),
    }
}

impl App {
    pub(super) fn sync_media(&self, cx: &mut Cx) {
        let st = &self.state;
        self.stage(cx, |s, cx| {
            s.set_media(cx, st.mic, st.camera, st.sharing);
            s.set_screen_share_audio(cx, st.share_audio, st.screen_audio);
        });
        self.lobby(cx, |v, cx| v.set_devices_enabled(cx, st.mic, st.camera));
    }

    /// Browser events belong to exactly one session. Late callbacks must not
    /// attach a previous room's video or controls after cancelling a join.
    pub fn receive(&mut self, cx: &mut Cx, mut e: Value) {
        if e["v"] != 1 || e["session_gen"] != self.state.generation {
            return;
        }
        if e["audio_blocked_autoplay"] == true {
            self.prompt(cx, "浏览器暂停了会议声音", Prompt::Unlock);
        }
        match string(&e["evt"]) {
            "init" => {
                self.state.name = string(&e["display_name"]).into();
                self.state.language = e["language"].as_str().unwrap_or("zh-CN").into();
                self.send(
                    cx,
                    "set_storage",
                    json!({"key":"lang","value":self.state.language}),
                );
                self.state.agents = e["personal_agents"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str())
                    .map(|name| UiPersonalAgentOption {
                        id: name.into(),
                        name: name.into(),
                        active: false,
                    })
                    .collect();
                let code = string(&e["code"]);
                self.state
                    .remember_passcode(code, string(&e["saved_passcode"]));
                if code.is_empty() {
                    self.hub(cx);
                } else if self.open_lobby(cx, code, None, true) {
                    self.state.resume = e["has_resume"] == true || e["resume"] == true;
                }
            }
            "regions_resolved" => {
                if let Some(mut hub) = self.ui.widget(cx, ids!(hub)).borrow_mut::<MeetingHubView>()
                {
                    hub.set_server_url(
                        cx,
                        string(&e["canonical_base_url"]).trim_start_matches("https://"),
                    );
                }
            }
            "meetings_listed" => {
                if let Ok(mut list) =
                    serde_json::from_value::<Vec<MeetingInfo>>(e["meetings"].take())
                {
                    for item in &mut list {
                        self.state.restore_passcode(item);
                    }
                    if let Some(mut hub) =
                        self.ui.widget(cx, ids!(hub)).borrow_mut::<MeetingHubView>()
                    {
                        hub.set_meetings(cx, list);
                    }
                }
            }
            "meeting_created" => {
                let Ok(m) = serde_json::from_value::<MeetingInfo>(e["meeting"].take()) else {
                    self.notice(cx, "无法读取会议详情", true);
                    return;
                };

                if let Some(pin) = &m.passcode {
                    self.state.remember_passcode(&m.meeting_code, pin);
                }
                if let Some(pin) = &m.host_passcode {
                    self.state
                        .host_passcodes
                        .insert(m.meeting_code.clone(), pin.clone());
                }
                self.busy_done(cx);
                if std::mem::take(&mut self.state.quick) {
                    if self.open_lobby(cx, &m.meeting_code, m.passcode.as_deref(), false) {
                        self.join(cx, "", true);
                    }
                } else {
                    self.hub(cx);
                    self.prompt(
                        cx,
                        &format!("已预定会议 {}", m.formatted_code),
                        Prompt::Copy(invitation(&m)),
                    );
                }
            }
            "meeting_preview" => {
                let m = &e["meeting"];
                if self.state.page == Page::Lobby && self.state.code == m["meeting_code"] {
                    if m["status"] == "ended" {
                        self.reset(cx, true);
                        self.notice(cx, "会议已结束", true);
                        return;
                    }
                    self.lobby(cx, |v, cx| {
                        v.widget(cx, ids!(heading))
                            .set_text(cx, string(&m["title"]))
                    });
                    if self.state.resume {
                        self.join(cx, "", true);
                    }
                }
            }
            "api_error" => {
                self.busy_done(cx);
                if e["cmd"] == "join_meeting" && self.state.page == Page::Waiting {
                    self.page(cx, Page::Lobby);
                }
                if e["cmd"] == "set_local_whisper" {
                    self.stage(cx, |s, cx| s.set_private_whisper(cx, false, 0., 0));
                }
                self.sync_media(cx);
                self.notice(cx, string(&e["message"]), true);
            }
            "toast" => self.notice(cx, string(&e["message"]), e["is_error"] == true),
            "ws_state" => match string(&e["state"]) {
                "waiting" => {
                    self.page(cx, Page::Waiting);
                    self.ui
                        .widget(cx, ids!(progress))
                        .set_text(cx, "等候主持人准入");
                }
                "joined" => self.page(cx, Page::Stage),
                "rejected" | "disconnected" | "closed" | "kicked" | "meeting_ended" => {
                    self.reset(cx, e["state"] != "disconnected");
                    self.notice(
                        cx,
                        if e["state"] == "rejected" {
                            "主持人未准入"
                        } else {
                            "会议连接已关闭"
                        },
                        true,
                    );
                }
                _ => {}
            },
            "ws_event" => {
                if let Ok(msg) = serde_json::from_value(e["message"].take()) {
                    self.server(cx, msg);
                }
            }
            "fullscreen_changed" if e["active"] == false => {
                self.stage(cx, |s, cx| s.set_landscape_fullscreen(cx, false));
            }
            "local_media_changed" => {
                self.state.mic = e["microphone"] == true;
                self.state.camera = e["camera"] == true;
                self.state.sharing = e["sharing"] == true;
                self.state.screen_audio = self.state.sharing && e["screen_audio"] == true;
                self.sync_media(cx);
            }
            "devices_updated" => self.lobby(cx, |v, cx| {
                for (key, kind) in [
                    ("microphones", DeviceKind::Microphone),
                    ("cameras", DeviceKind::Camera),
                    ("speakers", DeviceKind::Speaker),
                ] {
                    if let Ok(options) = serde_json::from_value(e[key].take()) {
                        v.set_device_options(cx, kind, options, self.state.devices[kind as usize]);
                    }
                }
            }),
            "video_stream_ready" => self.video(cx, string(&e["stream_key"]), None),
            "video_stream_removed" => self.remove_video(cx, string(&e["stream_key"])),
            "video_dimensions" => self.video(
                cx,
                string(&e["stream_key"]),
                Some((number(&e["width"]), number(&e["height"]))),
            ),
            "network_quality" => self.stage(cx, |s, cx| {
                s.set_network_quality(cx, quality(&e));
                let tier = match string(&e["active_tier"]) {
                    "ultra" => Tier::Ultra2K,
                    "hd" => Tier::Hd720p30,
                    _ => Tier::Fhd1080p60,
                };
                s.set_screen_share_quality(cx, self.state.quality, tier);
            }),
            "speaking_levels" => {
                if self.state.page == Page::Stage {
                    for p in &mut self.state.peers {
                        p.speaking_level =
                            e["levels"][&p.peer_id].as_f64().unwrap_or_default() as f32;
                    }
                    self.stage(cx, |s, cx| s.set_participants(cx, self.state.peers.clone()));
                } else {
                    self.lobby(cx, |v, cx| {
                        v.set_microphone_level(
                            cx,
                            e["levels"]["local"].as_f64().unwrap_or_default() as f32,
                        )
                    });
                }
            }
            _ => {}
        }
    }
    fn busy_done(&self, cx: &mut Cx) {
        if let Some(mut hub) = self.ui.widget(cx, ids!(hub)).borrow_mut::<MeetingHubView>() {
            hub.set_busy_action(cx, None);
        }
    }

    fn server(&mut self, cx: &mut Cx, msg: Server) {
        match msg {
            Server::Welcome {
                self_peer_id,
                mut meeting,
                participants,
                ..
            } => {
                self.state.own = self_peer_id;
                self.state.peers = participants;
                self.page(cx, Page::Stage);
                self.state.restore_passcode(&mut meeting);
                let host_pin = self.state.host_passcodes.get(&meeting.meeting_code);
                self.stage(cx, |s, cx| {
                    s.set_meeting(cx, meeting);
                    if let Some(pin) = host_pin {
                        s.set_host_passcode(cx, Some(pin));
                    }
                    s.set_local_peer(cx, &self.state.own);
                    s.set_personal_agents(cx, self.state.agents.clone());
                });
                self.sync_media(cx);
                if std::mem::take(&mut self.state.share_on_join) {
                    self.prompt(cx, "已入会，点击选择要共享的屏幕", Prompt::Share);
                }
            }
            Server::PeerJoined { participant } => {
                self.state
                    .peers
                    .retain(|p| p.peer_id != participant.peer_id);
                self.state.peers.push(participant);
            }
            Server::PeerLeft { peer_id, .. } => {
                if peer_id == self.state.own {
                    self.reset(cx, true);
                    self.notice(cx, "您已离开会议", false);
                    return;
                }
                self.state.peers.retain(|p| p.peer_id != peer_id);
            }
            Server::PeerMediaUpdated {
                peer_id,
                audio_muted,
                video_muted,
                screen_sharing,
                unmute_blocked,
                hand_raised,
                speaking_level,
            } => {
                if let Some(p) = self.state.peers.iter_mut().find(|p| p.peer_id == peer_id) {
                    p.audio_muted = audio_muted;
                    p.video_muted = video_muted;
                    p.screen_sharing = screen_sharing;
                    p.unmute_blocked = unmute_blocked;
                    p.hand_raised = hand_raised;
                    p.speaking_level = speaking_level;
                }
            }
            Server::PeerRoleUpdated { peer_id, role } => {
                if let Some(p) = self.state.peers.iter_mut().find(|p| p.peer_id == peer_id) {
                    p.role = role;
                }
            }
            Server::PeerAgentsUpdated {
                peer_id,
                personal_agents,
                personal_agent_count,
            } => {
                if self.state.own == peer_id {
                    for agent in &mut self.state.agents {
                        agent.active = personal_agents.contains(&agent.name);
                    }
                    self.stage(cx, |s, cx| {
                        s.set_personal_agents(cx, self.state.agents.clone())
                    });
                }
                if let Some(p) = self.state.peers.iter_mut().find(|p| p.peer_id == peer_id) {
                    p.personal_agents = personal_agents;
                    p.personal_agent_count = personal_agent_count;
                }
            }
            Server::ChatBroadcast {
                sender_name, text, ..
            } => return self.stage(cx, |s, cx| s.push_chat(cx, &sender_name, &text)),
            Server::WaitingGuestArrived {
                wait_id,
                display_name,
                ..
            } => {
                self.state.waiting.retain(|(id, _)| id != &wait_id);
                self.state.waiting.push((wait_id, display_name));
                return self.stage(cx, |s, cx| s.set_waiting(cx, self.state.waiting.clone()));
            }
            Server::HostControlApplied { command, .. } => {
                match command {
                    Control::SetLocked { locked } => {
                        self.stage(cx, |s, cx| s.set_locked(cx, locked))
                    }
                    Control::SetGuestScreenShare { allowed } => {
                        self.stage(cx, |s, cx| s.set_guest_screen_share_allowed(cx, allowed))
                    }
                    Control::AdmitWaiting { wait_id } | Control::RejectWaiting { wait_id } => {
                        self.state.waiting.retain(|(id, _)| id != &wait_id)
                    }
                    Control::AdmitAllWaiting => self.state.waiting.clear(),
                    Control::RequestUnmute { peer_id } if peer_id == self.state.own => {
                        self.prompt(cx, "主持人邀请您发言", Prompt::Unmute)
                    }
                    _ => {}
                }
                return self.stage(cx, |s, cx| s.set_waiting(cx, self.state.waiting.clone()));
            }
            Server::HostClaimResult {
                approved,
                host_passcode,
                reason,
            } => {
                if approved {
                    self.stage(cx, |s, cx| {
                        s.set_host_passcode(cx, host_passcode.as_deref())
                    });
                }
                return self.notice(
                    cx,
                    reason.as_deref().unwrap_or(if approved {
                        "已成为主持人"
                    } else {
                        "主持人密码错误"
                    }),
                    !approved,
                );
            }
            Server::ScreenShareRequested {
                request_id,
                requester_name,
                ..
            } => {
                return self.stage(cx, |s, cx| {
                    s.set_screen_share_request(cx, Some((request_id, requester_name)))
                })
            }
            Server::ScreenShareRequestResult {
                approved, reason, ..
            } => {
                if approved {
                    self.prompt(cx, "对方已同意让出，点击开始共享屏幕", Prompt::Share);
                } else {
                    self.notice(cx, reason.as_deref().unwrap_or("对方未同意让出共享"), true);
                }
                return;
            }
            Server::RecordingStateChanged {
                recording_active,
                by_name,
                by_peer_id,
            } => {
                self.state.recording =
                    recording_active && by_peer_id.as_ref() == Some(&self.state.own);
                return self.stage(cx, |s, cx| {
                    s.set_recording_state(
                        cx,
                        self.state.recording,
                        recording_active,
                        by_name.as_deref(),
                    )
                });
            }
            Server::MeetingEnded { .. } => {
                self.reset(cx, true);
                return self.notice(cx, "会议已结束", false);
            }
            Server::Error { message, .. } => return self.notice(cx, &message, true),
            _ => return,
        }
        self.stage(cx, |s, cx| {
            if let Some(me) = self
                .state
                .peers
                .iter()
                .find(|p| p.peer_id == self.state.own)
            {
                s.set_local_role(cx, me.role);
                s.set_self_unmute_blocked(cx, me.unmute_blocked);
                s.set_hand_raised(cx, me.hand_raised);
            }
            s.set_participants(cx, self.state.peers.clone());
        });
        self.bind_videos(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use makepad_widgets::test_cx::{checkout_test_cx, on_test_cx};

    fn register(vm: &mut ScriptVm) {
        makepad_widgets::script_mod(vm);
        hagency_meet_ui::script_mod(vm);
    }

    fn test_app(cx: &mut Cx) -> App {
        let ui = cx.with_vm(|vm| {
            let view = script_eval!(vm, {use mod.widgets.* View{hub := MeetingHubView{} stage := MeetingStageView{}}});
            WidgetRef::script_from_value(vm, view)
        });
        App {
            ui,
            state: Session::default(),
        }
    }

    fn click(cx: &mut Cx, view: WidgetRef, id: LiveId) -> Action {
        let uid = view.button(cx, &[id]).widget_uid();
        let click = cx.capture_actions(|cx| {
            cx.widget_action(uid, ButtonAction::Clicked(KeyModifiers::default()))
        });
        let actions = cx.capture_actions(|cx| {
            view.handle_event(cx, &Event::Actions(click), &mut Scope::empty())
        });
        actions
            .iter()
            .find_map(|a| a.downcast_ref::<Action>())
            .unwrap()
            .clone()
    }

    #[test]
    fn fullscreen_exit_from_host_restores_stage_without_echo() {
        on_test_cx(|| {
            let mut cx = checkout_test_cx(register);
            let mut app = test_app(&mut cx);
            let stage = app.ui.widget(&cx, ids!(stage));
            let peer = serde_json::from_value(json!({
                "peer_id":"1", "display_name":"Alice", "role":"host", "audio_muted":false,
                "video_muted":true, "screen_sharing":true, "hand_raised":false, "speaking_level":0
            }))
            .unwrap();
            stage
                .borrow_mut::<MeetingStageView>()
                .unwrap()
                .set_participants(&mut cx, vec![peer]);
            assert!(matches!(
                click(&mut cx, stage.clone(), id!(landscape_btn)),
                Action::SetLandscapeFullscreen(true)
            ));
            let changes = cx.capture_actions(|cx| {
                app.receive(
                    cx,
                    json!({"v":1,"session_gen":0,"evt":"fullscreen_changed","active":false}),
                );
            });
            assert!(!stage
                .borrow::<MeetingStageView>()
                .unwrap()
                .is_landscape_fullscreen());
            assert!(!changes.iter().any(|a| matches!(
                a.downcast_ref::<Action>(),
                Some(Action::SetLandscapeFullscreen(_))
            )));
        });
    }

    #[test]
    fn saved_and_entered_guest_pins_stay_scoped_to_their_rooms() {
        on_test_cx(|| {
            let mut cx = checkout_test_cx(register);
            let mut app = test_app(&mut cx);
            let first = MeetingCode::from_prefix8("12345678").unwrap();
            let second = MeetingCode::from_prefix8("22345678").unwrap();
            app.receive(
                &mut cx,
                json!({
                    "v":1, "session_gen":0, "evt":"init", "code":first.formatted(),
                    "display_name":"Guest", "saved_passcode":"012345"
                }),
            );
            app.reset(&mut cx, false);
            assert!(app.open_lobby(&mut cx, second.digits(), None, false));
            app.join(&mut cx, "invalid", false);
            assert!(!app.state.passcodes.contains_key(second.digits()));
            app.join(&mut cx, "654321", false);
            assert_eq!(app.state.passcodes[first.digits()], "012345");
            assert_eq!(app.state.passcodes[second.digits()], "654321");
        });
    }

    #[test]
    fn share_audio_tracks_capture_feedback_and_resets_between_rooms() {
        on_test_cx(|| {
            let mut cx = checkout_test_cx(register);
            let mut app = test_app(&mut cx);
            let button = app.ui.widget(&cx, ids!(stage.share_audio_btn));
            assert!(app.state.share_audio);
            for (active, label) in [(true, "电脑声音: 开"), (false, "电脑声音: 未采集")]
            {
                app.receive(
                    &mut cx,
                    json!({
                        "v":1, "session_gen":0, "evt":"local_media_changed",
                        "sharing":true, "screen_audio":active
                    }),
                );
                assert_eq!(button.text(), label);
                assert!(app.state.share_audio);
            }
            let actions = cx.capture_actions(|cx| cx.action(Action::SetScreenShareAudio(false)));
            app.actions(&mut cx, &actions);
            assert_eq!(button.text(), "电脑声音: 关");
            assert!(!app.state.share_audio);
            app.reset(&mut cx, true);
            assert!(app.state.share_audio && !app.state.screen_audio);
        });
    }

    #[test]
    fn quick_meeting_invite_keeps_only_guest_pin_after_redacted_welcome() {
        on_test_cx(|| {
            let mut cx = checkout_test_cx(register);
            let mut app = test_app(&mut cx);
            app.state.name = "Alice".into();
            app.state.quick = true;
            let code = MeetingCode::from_prefix8("12345678").unwrap();
            let mut room = json!({
                "meeting_id":"quick", "meeting_code":code.digits(), "formatted_code":code.formatted(),
                "title":"Review", "host_display_name":"Alice", "status":"live",
                "guest_join_policy":"passcode_direct", "locked":false, "guest_screen_share_allowed":true,
                "has_passcode":true, "passcode":"012345", "has_host_passcode":true, "host_passcode":"987654",
                "join_url":format!("https://meeting.hagency.org/j/{}", code.digits()),
                "deep_link_url":"", "participant_count":1
            });
            app.receive(
                &mut cx,
                json!({"v":1,"session_gen":0,"evt":"meeting_created","meeting":room}),
            );
            assert_eq!(app.state.host_passcodes[code.digits()], "987654");
            room["passcode"] = Value::Null;
            room["host_passcode"] = Value::Null;
            app.server(
                &mut cx,
                Server::Welcome {
                    self_peer_id: "alice".into(),
                    meeting: serde_json::from_value(room.clone()).unwrap(),
                    participants: vec![],
                    ice_servers: vec![],
                },
            );
            let stage = app.ui.widget(&cx, ids!(stage));
            let Action::ShareInviteToMatrixRoom { meeting } = click(&mut cx, stage, id!(invite))
            else {
                panic!("missing stage invite");
            };
            let text = invitation(&meeting);
            assert!(text.contains("会议密码：012345"));
            assert!(text.contains("Passcode: 012345"));
            assert!(!text.contains("987654"));
            assert!(meeting.host_passcode.is_none());

            app.reset(&mut cx, true);
            app.receive(
                &mut cx,
                json!({
                    "v":1, "session_gen":1, "evt":"meetings_listed", "meetings":[room]
                }),
            );
            let hub = app.ui.widget(&cx, ids!(hub));
            let Action::EnterActiveMeeting(item) = click(&mut cx, hub, id!(join_now)) else {
                panic!("missing feed meeting");
            };
            assert_eq!(invitation(&item), text);
        });
    }
}
