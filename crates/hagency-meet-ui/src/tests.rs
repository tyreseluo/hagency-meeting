use super::*;
use makepad_widgets::{
    makepad_draw::cx_draw::CxDraw,
    test_cx::{checkout_test_cx, on_test_cx, PooledCx},
};

fn register(vm: &mut ScriptVm) {
    makepad_widgets::script_mod(vm);
    vm.capture_errors();
    crate::script_mod(vm);
    let errors = vm.take_errors();
    assert!(errors.is_empty(), "{errors:?}");
}
struct Scene {
    cx: PooledCx,
    root: WidgetRef,
    pass: DrawPass,
    list: DrawList2d,
}
impl Scene {
    fn new(create: impl FnOnce(&mut ScriptVm) -> ScriptValue) -> Self {
        let mut cx = checkout_test_cx(register);
        cx.display_context.safe_area_insets = Default::default();
        let root = cx.with_vm(|vm| {
            vm.capture_errors();
            let value = create(vm);
            let root = WidgetRef::script_from_value(vm, value);
            let errors = vm.take_errors();
            assert!(errors.is_empty(), "{errors:?}");
            root
        });
        let pass = DrawPass::new(&mut cx);
        let list = DrawList2d::new(&mut cx);
        Self {
            cx,
            root,
            pass,
            list,
        }
    }
    fn draw(&mut self, w: f64, h: f64) {
        let size = dvec2(w, h);
        self.cx.with_vm(|vm| vm.capture_errors());
        self.pass.set_size(&mut self.cx, size);
        {
            let event = DrawEvent::default();
            let mut draw = CxDraw::new(&mut self.cx, &event);
            let mut cx = Cx2d::new(&mut draw);
            cx.begin_pass(&self.pass, None);
            self.list.begin_always(&mut cx);
            cx.begin_root_turtle(size, Layout::flow_down());
            self.root.draw_all(&mut cx, &mut Scope::empty());
            cx.end_pass_sized_turtle();
            self.list.end(&mut cx);
            cx.end_pass(&self.pass);
        }
        let errors = self.cx.with_vm(|vm| vm.take_errors());
        assert!(errors.is_empty(), "{errors:?}");
        let shaders = makepad_platform::shader_error::take();
        assert!(shaders.is_none(), "{shaders:?}");
    }
    fn rect(&self, id: LiveId) -> Rect {
        self.root.widget(&self.cx, &[id]).area().rect(&self.cx)
    }
    fn click(&mut self, id: LiveId) -> ActionsBuf {
        let uid = self.root.button(&self.cx, &[id]).widget_uid();
        let actions = self.cx.capture_actions(|cx| {
            cx.widget_action(uid, ButtonAction::Clicked(KeyModifiers::default()))
        });
        self.cx.capture_actions(|cx| {
            self.root
                .handle_event(cx, &Event::Actions(actions), &mut Scope::empty())
        })
    }
}
#[test]
fn hub_reflows_during_fold() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingHubView{}}));
        for (w, h) in [
            (1120., 720.),
            (390., 844.),
            (820., 1180.),
            (719., 844.),
            (720., 900.),
        ] {
            s.draw(w, h);
            let left = s.rect(id!(launch));
            let right = s.rect(id!(agenda));
            assert!(
                left.size.x > 280. && right.size.x > 280.,
                "{left:?} {right:?}"
            );
            if w >= 720. {
                assert!(
                    right.pos.x >= left.pos.x + left.size.x - 1.,
                    "{left:?} {right:?}"
                );
            } else {
                assert!(
                    right.pos.y >= left.pos.y + left.size.y - 1.,
                    "{left:?} {right:?}"
                );
            }
        }
        s.click(id!(join));
        s.draw(390., 844.);
        assert!(s.rect(id!(code)).size.x > 200.);
    });
}
#[test]
fn lobby_keeps_camera_aspect_ratio() {
    on_test_cx(|| {
        let mut scene = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* PreJoinLobbyView{}}));
        for (w, h) in [(390., 844.), (1120., 720.)] {
            scene.draw(w, h);
            let p = scene.rect(id!(preview));
            assert!((p.size.x / p.size.y - 16. / 9.).abs() < 0.01, "{p:?}");
        }
    });
}
use hagency_meet_proto::{
    MatrixMeetingInviteContent, MatrixMeetingStateContent, MeetingCode, MeetingStatus,
    ParticipantRole, ParticipantSummary,
};
use hagency_rtc::DecodedVideoFrame;

fn peer(i: usize) -> ParticipantSummary {
    ParticipantSummary {
        peer_id: i.to_string(),
        display_name: format!("Guest {i}"),
        user_id: None,
        avatar_url: None,
        role: if i == 0 {
            ParticipantRole::Host
        } else {
            ParticipantRole::Guest
        },
        audio_muted: false,
        video_muted: false,
        screen_sharing: false,
        hand_raised: false,
        speaking_level: if i == 1 { 0.9 } else { 0. },
    }
}

fn frame() -> DecodedVideoFrame {
    DecodedVideoFrame {
        peer_id: "1".into(),
        is_screen_share: false,
        width: 2,
        height: 2,
        y_plane: vec![16, 235, 16, 235],
        uv_plane: vec![128, 128],
        rotation_deg: 90,
        pts_us: 42,
    }
}

fn emitted(actions: &Actions) -> Option<&MeetUiAction> {
    actions.iter().find_map(|a| a.downcast_ref())
}

#[test]
fn upload_nv12_rotates_and_reuses_texture() {
    on_test_cx(|| {
        let mut cx = checkout_test_cx(register);
        let mut texture = VideoTexture::default();
        let mut f = frame();
        texture.upload_nv12(&mut cx, &f).unwrap();
        let t = texture.texture().unwrap();
        let id = t.texture_id();
        let pixels = t.take_vec_u32(&mut cx);
        assert_eq!(pixels, [0xff000000, 0xff000000, 0xffffffff, 0xffffffff]);
        t.put_back_vec_u32(&mut cx, pixels, None);
        f.uv_plane.clear();
        assert_eq!(texture.upload_nv12(&mut cx, &f), Err(FrameError::PlaneSize));
        texture.upload_rgba(&mut cx, 1, 1, &[1, 2, 3, 255]).unwrap();
        assert_eq!(texture.texture().unwrap().texture_id(), id);
        assert_eq!(
            texture.texture().unwrap().take_vec_u32(&mut cx),
            [0xff010203]
        );
    });
}

#[test]
fn stage_layout_safe_areas_gallery_and_drag_zoom() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_participants(&mut s.cx, vec![peer(0), peer(1)]);
            stage.set_frame(&mut s.cx, &frame()).unwrap();
            stage.set_security(&mut s.cx, MeetingSecurity::Tls);
            stage.set_elapsed(&mut s.cx, 125);
            assert_eq!(stage.visible_tracks()[0], ("1".to_string(), false));
        }
        for (w, h) in [(1120., 720.), (390., 844.), (820., 1180.)] {
            s.cx.display_context.safe_area_insets.top = 44.;
            s.cx.display_context.safe_area_insets.bottom = 32.;
            s.draw(w, h);
            let header = s.rect(id!(header));
            let footer = s.rect(id!(footer));
            let main = s.rect(id!(main_tile));
            let strip = s.rect(id!(tile_1));
            assert!(
                header.pos.y >= 44. && footer.pos.y + footer.size.y <= h - 32.,
                "{header:?} {footer:?}"
            );
            assert!(
                main.size.y > strip.size.y && main.pos.y + main.size.y <= strip.pos.y,
                "{main:?} {strip:?}"
            );
            for id in [
                id!(mute),
                id!(camera),
                id!(share),
                id!(members),
                id!(chat),
                id!(leave),
                id!(invite),
            ] {
                let r = s.rect(id);
                assert!(
                    r.size.x >= 48.
                        && r.size.y >= 48.
                        && r.pos.x + r.size.x <= w
                        && r.pos.y + r.size.y <= h - 32.,
                    "{id} {r:?} {footer:?}"
                );
            }
        }
        s.click(id!(mode));
        s.draw(390., 844.);
        let main = s.rect(id!(main_tile));
        let second = s.rect(id!(tile_1));
        assert_eq!(main.size, second.size);
        assert!(main.pos.y + main.size.y <= second.pos.y);
        for (n, last) in [(4, id!(tile_3)), (9, id!(tile_8))] {
            s.root
                .borrow_mut::<MeetingStageView>()
                .unwrap()
                .set_participants(&mut s.cx, (0..n).map(peer).collect());
            s.draw(820., 1180.);
            let end = s.rect(last);
            let start = s.rect(id!(main_tile));
            assert!(
                end.pos.x >= start.pos.x + start.size.x
                    && end.pos.y >= start.pos.y + start.size.y
                    && end.pos.y + end.size.y <= s.rect(id!(footer)).pos.y,
                "{start:?} {end:?}"
            );
        }
        let mut z = crate::video::Zoom::default();
        z.change(main, main.center(), 10., dvec2(40., 60.));
        assert_eq!(z.scale, 8.);
        assert_eq!(z.offset, dvec2(40., 60.));
        z.change(main, main.center(), 0.1, dvec2(0., 0.));
        assert_eq!(z.offset, dvec2(0., 0.));
    });
}

#[test]
fn pip_center_drag_clamps_snaps_and_reflows() {
    let mut pip = crate::pip::Placement::default();
    let phone = Rect {
        pos: dvec2(0., 44.),
        size: dvec2(390., 766.),
    };
    let r = pip.layout(phone);
    assert_eq!(r.size, dvec2(132., 188.));
    pip.down(r.center());
    pip.motion(dvec2(130., 330.));
    assert_eq!(pip.pos, Some(dvec2(64., 236.)));
    pip.up(dvec2(130., 330.));
    assert_eq!(pip.pos, Some(dvec2(8., 236.)));
    pip.down(dvec2(10., 240.));
    pip.up(dvec2(500., 999.));
    assert_eq!(pip.pos, Some(dvec2(250., 614.)));
    assert_eq!(
        pip.layout(Rect {
            size: dvec2(820., 1180.),
            ..phone
        })
        .pos
        .x,
        680.
    );
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingMiniPipView{}}));
        s.draw(320., 200.);
        assert_eq!(s.root.area().rect(&s.cx).size, dvec2(320., 200.));
        s.root
            .borrow_mut::<MeetingMiniPipView>()
            .unwrap()
            .set_overlay(&mut s.cx, true);
        s.draw(390., 844.);
        assert_eq!(s.root.area().rect(&s.cx).size, dvec2(132., 188.));
        assert_eq!(s.rect(id!(restore)).size.y, 48.);
        assert!(matches!(
            emitted(&s.click(id!(restore))),
            Some(MeetUiAction::RestoreFromPiP)
        ));
    });
}

#[test]
fn timeline_state_is_scoped_and_ended_cards_cannot_join() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* TimelineMeetingCard{}}));
        let code = MeetingCode::from_prefix8("83920451").unwrap();
        let invite = MatrixMeetingInviteContent {
            meeting_id: "m".into(),
            meeting_code: code.digits().into(),
            title: "同步".into(),
            host_user_id: "@a:example.org".into(),
            host_display_name: "A".into(),
            scheduled_start_ts: Some(42),
            scheduled_end_ts: None,
            has_passcode: true,
            pwd_token: Some("signed".into()),
            join_url: String::new(),
            body: String::new(),
        };
        let mut state = MatrixMeetingStateContent {
            meeting_code: "invalid".into(),
            status: MeetingStatus::Live,
            participant_count: 12,
            participant_user_ids: vec![],
            duration_secs: None,
            summary_event_id: None,
        };
        {
            let mut card = s.root.borrow_mut::<TimelineMeetingCard>().unwrap();
            card.set_invite(&mut s.cx, &invite);
            assert!(!card.set_state(&mut s.cx, &state));
        }
        s.draw(390., 844.);
        assert_eq!(s.root.widget(&s.cx, ids!(status)).text(), "待开始");
        state.meeting_code = code.formatted();
        assert!(s
            .root
            .borrow_mut::<TimelineMeetingCard>()
            .unwrap()
            .set_state(&mut s.cx, &state));
        assert_eq!(
            s.root.widget(&s.cx, ids!(status)).text(),
            "进行中 · 12 人在会"
        );
        assert!(
            matches!(emitted(&s.click(id!(join))),Some(MeetUiAction::OpenPreJoin{pwd_token:Some(t),..}) if t=="signed")
        );
        state.status = MeetingStatus::Ended;
        s.root
            .borrow_mut::<TimelineMeetingCard>()
            .unwrap()
            .set_state(&mut s.cx, &state);
        s.root
            .borrow_mut::<TimelineMeetingCard>()
            .unwrap()
            .set_invite(&mut s.cx, &invite);
        assert_eq!(s.root.widget(&s.cx, ids!(status)).text(), "已结束");
        assert!(emitted(&s.click(id!(join))).is_none());
    });
}

#[test]
fn smart_clipboard_explicit_fill_and_share_join() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingHubView{}}));
        let code = MeetingCode::from_prefix8("83920451").unwrap();
        let link = format!(
            "https://meet.hagency.org/j/{}?pwd=opaque-token\n密码：012345",
            code.digits()
        );
        s.root
            .borrow_mut::<MeetingHubView>()
            .unwrap()
            .set_clipboard_hint(&mut s.cx, &link);
        s.click(id!(share));
        s.draw(390., 844.);
        assert!(s.root.widget(&s.cx, ids!(hint)).visible());
        assert_eq!(s.root.widget(&s.cx, ids!(code)).text(), "");
        s.click(id!(fill_code));
        assert_eq!(s.root.widget(&s.cx, ids!(code)).text(), code.formatted());
        assert_eq!(s.root.widget(&s.cx, ids!(pass)).text(), "012345");
        let event = s.click(id!(submit));
        assert!(matches!(emitted(&event),Some(MeetUiAction::OpenPreJoin{
            meeting_code:Some(c),passcode:Some(p),pwd_token:Some(t),share_screen_immediately:true,..
        }) if c==code.digits() && p=="012345" && t=="opaque-token"));
        s.click(id!(join));
        let code_input = s.root.text_input(&s.cx, ids!(code));
        let raw = "123456789";
        code_input.set_text(&mut s.cx, raw);
        let a = s.cx.capture_actions(|cx| {
            cx.widget_action(
                code_input.widget_uid(),
                TextInputAction::Changed(raw.into()),
            )
        });
        s.root
            .handle_event(&mut s.cx, &Event::Actions(a), &mut Scope::empty());
        assert_eq!(code_input.text(), "123-456-789");
        assert!(emitted(&s.click(id!(submit))).is_none());
        assert!(s.root.widget(&s.cx, ids!(feedback)).text().contains("失败"));
    });
}

#[test]
fn schedule_default_direct_and_waiting_room_opt_in() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingHubView{}}));
        for (waiting, policy) in [
            (false, GuestJoinPolicy::PasscodeDirect),
            (true, GuestJoinPolicy::WaitingRoom),
        ] {
            s.click(id!(schedule));
            s.draw(390., 844.);
            s.root
                .widget(&s.cx, ids!(schedule_fields.subject))
                .set_text(&mut s.cx, "Planning");
            if waiting {
                s.root
                    .borrow_mut::<MeetingHubView>()
                    .unwrap()
                    .set_matrix_room(&mut s.cx, Some(("!meeting:example.org", "Planning")));
                s.root
                    .check_box(&s.cx, ids!(matrix))
                    .set_active(&mut s.cx, true, Animate::No);
                s.root
                    .check_box(&s.cx, ids!(waiting))
                    .set_active(&mut s.cx, true, Animate::No);
            }
            s.root
                .widget(&s.cx, ids!(schedule_pass))
                .set_text(&mut s.cx, "abc123");
            assert!(emitted(&s.click(id!(submit))).is_none());
            s.root
                .widget(&s.cx, ids!(schedule_pass))
                .set_text(&mut s.cx, "012345");
            let event = s.click(id!(submit));
            assert!(
                matches!(emitted(&event),Some(MeetUiAction::Schedule{policy:p,duration_minutes:60,passcode,matrix_room_id,..})
                        if *p==policy && passcode=="012345" && matrix_room_id.as_deref()==waiting.then_some("!meeting:example.org")),
                "{event:?}"
            );
        }
    });
}

#[test]
fn stage_drawer_controls_and_host_confirmation() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_participants(&mut s.cx, vec![peer(0), peer(1)]);
            stage.set_local_peer(&mut s.cx, "0");
            stage.set_host(&mut s.cx, true);
            stage.set_waiting(&mut s.cx, vec![("w1".into(), "Bob".into())]);
        }
        s.draw(390., 844.);
        s.click(id!(members));
        s.draw(390., 844.);
        assert!(
            s.rect(id!(drawer)).pos.y >= s.rect(id!(canvas)).pos.y + s.rect(id!(canvas)).size.y
        );
        let first = s
            .root
            .widget(&s.cx, ids!(waiting_list))
            .button(&s.cx, ids!(first));
        let actions = s.cx.capture_actions(|cx| {
            cx.widget_action(
                first.widget_uid(),
                ButtonAction::Clicked(KeyModifiers::default()),
            )
        });
        let result = s.cx.capture_actions(|cx| {
            s.root
                .handle_event(cx, &Event::Actions(actions), &mut Scope::empty())
        });
        assert!(
            matches!(emitted(&result),Some(MeetUiAction::HostControl(HostControlCommand::AdmitWaiting{wait_id})) if wait_id=="w1")
        );
        assert!(matches!(
            emitted(&s.click(id!(lock))),
            Some(MeetUiAction::HostControl(HostControlCommand::SetLocked {
                locked: true
            }))
        ));
        s.click(id!(chat));
        s.draw(1120., 720.);
        assert!(
            s.rect(id!(drawer)).pos.x >= s.rect(id!(canvas)).pos.x + s.rect(id!(canvas)).size.x
        );
        s.root
            .widget(&s.cx, ids!(draft))
            .set_text(&mut s.cx, "hello");
        assert!(
            matches!(emitted(&s.click(id!(send))),Some(MeetUiAction::SendChat(text)) if text=="hello")
        );
        assert!(emitted(&s.click(id!(leave))).is_none());
        s.draw(390., 844.);
        assert!(matches!(
            emitted(&s.click(id!(end_all))),
            Some(MeetUiAction::LeaveOrEndMeeting { end_for_all: true })
        ));
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_host(&mut s.cx, false);
        assert!(emitted(&s.click(id!(end_all))).is_none());
        assert!(matches!(
            emitted(&s.click(id!(leave))),
            Some(MeetUiAction::LeaveOrEndMeeting { end_for_all: false })
        ));
    });
}

fn meeting(status: MeetingStatus, prefix: &str) -> MeetingInfo {
    let code = MeetingCode::from_prefix8(prefix).unwrap();
    MeetingInfo {
        meeting_id: prefix.into(),
        meeting_code: code.digits().into(),
        formatted_code: code.formatted(),
        title: "Design review".into(),
        host_user_id: None,
        host_display_name: "Alice".into(),
        status,
        guest_join_policy: GuestJoinPolicy::PasscodeDirect,
        locked: false,
        guest_screen_share_allowed: false,
        has_passcode: true,
        passcode: None,
        pwd_token: None,
        join_url: format!("https://meet.hagency.org/j/{}", code.digits()),
        deep_link_url: String::new(),
        participant_count: 3,
        scheduled_start_ms: Some(1234),
        scheduled_end_ms: None,
        matrix_room_id: None,
    }
}

#[test]
fn live_feed_reorders_and_removes_ended_rows() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingHubView{}}));
        let rows = vec![
            meeting(MeetingStatus::Scheduled, "11567788"),
            meeting(MeetingStatus::Ended, "12345678"),
            meeting(MeetingStatus::Live, "54321123"),
        ];
        {
            let mut hub = s.root.borrow_mut::<MeetingHubView>().unwrap();
            hub.set_meetings(&mut s.cx, rows);
            hub.set_personal_meeting_id(
                &mut s.cx,
                Some(MeetingCode::from_prefix8("92345678").unwrap()),
            );
            hub.set_server_url(&mut s.cx, "https://local.test");
        }
        s.draw(390., 844.);
        let feed = s.root.view(&s.cx, ids!(feed));
        assert_eq!(feed.child_count(), 2);
        let live = feed.borrow().unwrap().children[0].1.clone();
        assert_eq!(live.widget(&s.cx, ids!(status)).text(), "进行中 · 3 人在会");
        assert_eq!(
            s.root.widget(&s.cx, ids!(server)).text(),
            "https://local.test"
        );
        assert!(s
            .root
            .widget(&s.cx, ids!(personal))
            .text()
            .starts_with("923-"));
        s.root
            .borrow_mut::<MeetingHubView>()
            .unwrap()
            .set_meetings(&mut s.cx, vec![]);
        s.draw(1120., 720.);
        assert_eq!(feed.child_count(), 0);
    });
}

#[test]
fn stage_screen_share_preempts_gallery_and_limits_subscriptions() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let mut peers = (0..11).map(peer).collect::<Vec<_>>();
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_meeting(&mut s.cx, meeting(MeetingStatus::Live, "12345678"));
            stage.set_participants(&mut s.cx, peers.clone());
            stage.set_elapsed(&mut s.cx, 125);
        }
        s.click(id!(mode));
        s.draw(390., 844.);
        assert_eq!(s.root.widget(&s.cx, ids!(clock)).text(), "02:05");
        assert_eq!(
            s.root
                .borrow::<MeetingStageView>()
                .unwrap()
                .visible_tracks()
                .len(),
            9
        );
        s.click(id!(next));
        assert_eq!(
            s.root
                .borrow::<MeetingStageView>()
                .unwrap()
                .visible_tracks()
                .len(),
            2
        );
        peers[10].screen_sharing = true;
        peers[10].video_muted = true;
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_participants(&mut s.cx, peers);
        s.draw(390., 844.);
        let tracks = s
            .root
            .borrow::<MeetingStageView>()
            .unwrap()
            .visible_tracks();
        assert_eq!(tracks[0], ("10".into(), true));
        assert_eq!(tracks.len(), 4);
    });
}

#[test]
fn pip_pointer_events_snap_without_taking_the_underlying_screen() {
    use std::cell::Cell;
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingMiniPipView{}}));
        s.root
            .borrow_mut::<MeetingMiniPipView>()
            .unwrap()
            .set_overlay(&mut s.cx, true);
        s.draw(390., 844.);
        let abs = s.rect(id!(speaker)).center();
        let window_id = WindowId(1, 1);
        let button = MouseButton::PRIMARY;
        s.cx.fingers.first_mouse_button = Some((button, window_id));
        let down = Event::MouseDown(MouseDownEvent {
            abs,
            button,
            window_id,
            modifiers: KeyModifiers::default(),
            handled: Cell::new(Area::Empty),
            time: 1.,
        });
        s.root.handle_event(&mut s.cx, &down, &mut Scope::empty());
        let abs = dvec2(100., 440.);
        let motion = Event::MouseMove(MouseMoveEvent {
            abs,
            window_id,
            lock_delta: Vec2d::default(),
            modifiers: KeyModifiers::default(),
            handled: Cell::new(Area::Empty),
            time: 1.1,
        });
        s.root.handle_event(&mut s.cx, &motion, &mut Scope::empty());
        s.draw(390., 844.);
        let moved = s.rect(id!(speaker));
        assert_eq!(moved.center(), abs);
        let up = Event::MouseUp(MouseUpEvent {
            abs,
            button,
            window_id,
            modifiers: KeyModifiers::default(),
            time: 1.2,
        });
        s.root.handle_event(&mut s.cx, &up, &mut Scope::empty());
        s.cx.fingers.first_mouse_button = None;
        s.draw(390., 844.);
        let snapped = s.rect(id!(speaker));
        assert_eq!(snapped.pos.x, 8.);
        assert_eq!(snapped.pos.y, moved.pos.y);
    });
}
#[test]
fn lobby_shows_preview_only_when_enabled_and_confirms_settings() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* PreJoinLobbyView{}}));
        {
            let mut lobby = s.root.borrow_mut::<PreJoinLobbyView>().unwrap();
            lobby.set_frame(&mut s.cx, &frame()).unwrap();
            lobby.set_devices_enabled(&mut s.cx, true, false);
            lobby.set_microphone_level(&mut s.cx, 0.7);
        }
        s.draw(390., 844.);
        assert!(s.root.widget(&s.cx, ids!(avatar)).visible());
        s.root
            .borrow_mut::<PreJoinLobbyView>()
            .unwrap()
            .set_devices_enabled(&mut s.cx, false, true);
        s.draw(390., 844.);
        assert!(!s.root.widget(&s.cx, ids!(avatar)).visible());
        assert!(matches!(
            emitted(&s.click(id!(enter))),
            Some(MeetUiAction::Join {
                microphone: false,
                camera: true
            })
        ));
    });
}

#[test]
fn shared_screen_pinch_tracks_both_fingers() {
    use makepad_widgets::makepad_draw::event::finger::{TouchPoint, TouchState, TouchUpdateEvent};
    use std::cell::Cell;
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let mut presenter = peer(1);
        presenter.screen_sharing = true;
        let mut share = frame();
        share.is_screen_share = true;
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_participants(&mut s.cx, vec![presenter]);
            stage.set_frame(&mut s.cx, &share).unwrap();
        }
        s.draw(390., 844.);
        let center = s.rect(id!(main_tile)).center();
        for (time, state, span, dx) in [
            (1., TouchState::Start, 24., 0.),
            (1.1, TouchState::Move, 48., 12.),
        ] {
            let point = |uid, offset| TouchPoint {
                state,
                abs: center + dvec2(dx + offset, 0.),
                time,
                uid,
                rotation_angle: 0.,
                force: 1.,
                radius: Vec2d::default(),
                handled: Cell::new(Area::Empty),
                sweep_lock: Cell::new(Area::Empty),
            };
            let event = Event::TouchUpdate(TouchUpdateEvent {
                time,
                window_id: WindowId(1, 1),
                modifiers: KeyModifiers::default(),
                touches: vec![point(1, -span), point(2, span)],
            });
            s.root.handle_event(&mut s.cx, &event, &mut Scope::empty());
        }
        s.draw(390., 844.);
        let board = s.root.widget(&s.cx, ids!(board));
        let zoom = board.borrow::<crate::board::MeetBoard>().unwrap().zoom;
        assert_eq!(zoom.scale, 2.);
        assert_eq!(zoom.offset, dvec2(12., 0.));
    });
}
