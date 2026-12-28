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
    fn radius(&mut self, id: LiveId) -> f32 {
        let mut value = [-1.];
        self.root
            .view(&self.cx, &[id])
            .borrow()
            .unwrap()
            .draw_bg
            .get_uniform(&mut self.cx, id!(border_radius), &mut value);
        value[0]
    }
    fn main_aspect(&mut self) -> f32 {
        let mut value = [-1.];
        self.root
            .view(&self.cx, ids!(main_tile))
            .borrow()
            .unwrap()
            .draw_bg
            .get_instance(&mut self.cx, id!(aspect), &mut value);
        value[0]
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
            (759., 844.),
            (760., 900.),
        ] {
            s.draw(w, h);
            let left = s.rect(id!(launch));
            let right = s.rect(id!(agenda));
            assert!(
                left.size.x > 280. && right.size.x > 280.,
                "{left:?} {right:?}"
            );
            for id in [id!(quick), id!(join), id!(schedule), id!(share)] {
                let card = s.rect(id);
                assert_eq!(card.size.y, 118.);
                assert!(
                    card.pos.x >= left.pos.x
                        && card.pos.x + card.size.x <= left.pos.x + left.size.x
                );
            }
            if w >= 760. {
                assert_eq!(left.size.x, 396.);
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
        s.draw(375., 812.);
        assert!(matches!(
            emitted(&s.click(id!(quick))),
            Some(MeetUiAction::StartQuickMeeting {
                use_pmi: false,
                with_video: false
            })
        ));
        assert!(matches!(
            emitted(&s.click(id!(join))),
            Some(MeetUiAction::OpenJoinDialog {
                share_screen_immediately: false
            })
        ));
        assert!(matches!(
            emitted(&s.click(id!(share))),
            Some(MeetUiAction::OpenJoinDialog {
                share_screen_immediately: true
            })
        ));
        assert!(matches!(
            emitted(&s.click(id!(schedule))),
            Some(MeetUiAction::ScheduleMeetingRequested)
        ));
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
        unmute_blocked: false,
        video_muted: false,
        screen_sharing: false,
        hand_raised: false,
        personal_agent_count: 0,
        personal_agents: Vec::new(),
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
fn nv12_pair_conversion_matches_scalar_reference_at_all_rotations() {
    on_test_cx(|| {
        let mut cx = checkout_test_cx(register);
        let mut texture = VideoTexture::default();
        let mut f = DecodedVideoFrame {
            width: 6,
            height: 4,
            y_plane: (0..24).map(|i| (i * 53) as u8).collect(),
            uv_plane: vec![0, 255, 128, 128, 255, 0, 104, 77, 87, 200, 0, 0],
            ..frame()
        };
        for rotation in [0, 90, 180, 270] {
            f.rotation_deg = rotation;
            texture.upload_nv12(&mut cx, &f).unwrap();
            let t = texture.texture().unwrap();
            let pixels = t.take_vec_u32(&mut cx);
            for (i, &y) in f.y_plane.iter().enumerate() {
                let (row, col) = (i / 6, i % 6);
                let uv = row / 2 * 6 + col / 2 * 2;
                let u = i32::from(f.uv_plane[uv]) - 128;
                let v = i32::from(f.uv_plane[uv + 1]) - 128;
                let channel =
                    |c: i32| (((i32::from(y) - 16) * 298 + c + 128) >> 8).clamp(0, 255) as u8;
                let expected = u32::from_be_bytes([
                    255,
                    channel(409 * v),
                    channel(-100 * u - 208 * v),
                    channel(516 * u),
                ]);
                let index = match rotation {
                    0 => i,
                    90 => 4 * col + 3 - row,
                    180 => 23 - i,
                    _ => 4 * (5 - col) + row,
                };
                assert_eq!(pixels[index], expected, "rotation {rotation}, pixel {i}");
            }
            t.put_back_vec_u32(&mut cx, pixels, None);
        }
    });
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
fn camera_keyframe_before_unmute_survives_draw_but_not_a_later_mute() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let set_muted = |s: &mut Scene, video_muted, speaking_level| {
            s.root
                .borrow_mut::<MeetingStageView>()
                .unwrap()
                .set_participants(
                    &mut s.cx,
                    vec![ParticipantSummary {
                        video_muted,
                        speaking_level,
                        ..peer(1)
                    }],
                );
            s.draw(1120., 720.);
        };
        set_muted(&mut s, true, 0.);
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            assert!(stage.visible_tracks().is_empty());
            stage.set_frame(&mut s.cx, &frame()).unwrap();
            assert_eq!(stage.visible_tracks(), [("1".into(), false)]);
        }
        s.draw(1120., 720.);
        assert_eq!(s.main_aspect(), 0.);
        set_muted(&mut s, true, 0.7);
        assert_eq!(s.main_aspect(), 0.);
        assert_eq!(
            s.root
                .borrow::<MeetingStageView>()
                .unwrap()
                .visible_tracks(),
            [("1".into(), false)]
        );
        set_muted(&mut s, false, 0.);
        assert_eq!(s.main_aspect(), 1.);
        set_muted(&mut s, true, 0.);
        set_muted(&mut s, false, 0.);
        assert_eq!(s.main_aspect(), 0.);
    });
}

#[test]
fn early_camera_expires_or_is_removed_when_a_peer_leaves() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        for leave in [false, true] {
            let mut p = peer(1);
            p.video_muted = true;
            {
                let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
                stage.set_participants(&mut s.cx, vec![p.clone()]);
                stage.set_frame(&mut s.cx, &frame()).unwrap();
                if leave {
                    stage.set_participants(&mut s.cx, vec![]);
                } else {
                    let now = Cx::monotonic_now();
                    stage.expire_early_cameras(now + 2.);
                    assert_eq!(stage.visible_tracks().len(), 1);
                    stage.expire_early_cameras(now + 3.);
                }
                assert!(stage.visible_tracks().is_empty());
                p.video_muted = false;
                stage.set_participants(&mut s.cx, vec![p]);
            }
            s.draw(1120., 720.);
            assert_eq!(s.main_aspect(), 0.);
        }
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
            assert_eq!(stage.visible_tracks()[0], ("0".to_string(), false));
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
            assert_eq!(main.size, strip.size);
            if w > h {
                assert!((main.size.x / main.size.y - 16. / 9.).abs() < 0.01);
                assert_eq!(main.pos.x + main.size.x + 8., strip.pos.x);
            } else {
                assert_eq!(main.pos.y + main.size.y + 8., strip.pos.y);
            }
            for id in [
                id!(mute),
                id!(camera),
                id!(share),
                id!(record_btn),
                id!(hand),
                id!(members),
                id!(chat),
                id!(leave),
                id!(invite),
            ] {
                let r = s.rect(id);
                assert!(
                    r.size.x >= 48.
                        && r.size.y
                            >= if id == id!(leave) {
                                40.
                            } else if w < 560. {
                                42.
                            } else {
                                48.
                            }
                        && r.pos.x + r.size.x <= w
                        && r.pos.y + r.size.y <= h - 32.,
                    "{id} {r:?} {footer:?}"
                );
            }
        }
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
        z.change(
            main,
            16. / 9.,
            true,
            false,
            main.center(),
            10.,
            dvec2(40., 60.),
        );
        assert_eq!(z.scale, 4.);
        assert_eq!(z.offset, dvec2(40., 60.));
        z.change(
            main,
            16. / 9.,
            true,
            false,
            main.center(),
            0.1,
            dvec2(0., 0.),
        );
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
        s.root
            .borrow_mut::<MeetingMiniPipView>()
            .unwrap()
            .set_controls_hovered(&mut s.cx, true);
        s.draw(390., 844.);
        assert_eq!(s.rect(id!(restore)).size.y, 32.);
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
            passcode: Some("916623".into()),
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
            assert_eq!(card.meeting_code(), Some(&code));
            assert!(!card.set_state(&mut s.cx, &state));
        }
        s.draw(390., 844.);
        assert!(s.root.widget(&s.cx, ids!(host)).is_empty());
        assert!(s.root.widget(&s.cx, ids!(passcode_row)).visible());
        assert_eq!(s.root.widget(&s.cx, ids!(passcode_value)).text(), "916623");
        assert_eq!(s.root.widget(&s.cx, ids!(status)).text(), "待开始");
        s.root
            .borrow_mut::<TimelineMeetingCard>()
            .unwrap()
            .set_joining(&mut s.cx, true);
        assert_eq!(s.root.widget(&s.cx, ids!(join)).text(), "正在加入…");
        assert!(emitted(&s.click(id!(join))).is_none());
        s.root
            .borrow_mut::<TimelineMeetingCard>()
            .unwrap()
            .set_live_status(&mut s.cx, MeetingStatus::Live, 5);
        assert_eq!(
            s.root.widget(&s.cx, ids!(status)).text(),
            "进行中 · 5 人在会"
        );
        assert_eq!(s.root.widget(&s.cx, ids!(join)).text(), "立即加入");
        for width in [800., 375.] {
            s.draw(width, 812.);
            assert_eq!(
                s.root.area().rect(&s.cx).size.x,
                if width == 800. { 376. } else { 375. }
            );
            assert_eq!(s.rect(id!(copy)).size, dvec2(96., 34.));
        }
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
            matches!(emitted(&s.click(id!(join))),Some(MeetUiAction::JoinFromTimelineCard{meeting_code,passcode:Some(pin),pwd_token:Some(t)}) if t=="signed" && pin=="916623" && meeting_code==code.digits())
        );
        let mut legacy = invite.clone();
        legacy.meeting_id = "legacy".into();
        legacy.passcode = None;
        legacy.pwd_token = None;
        s.root
            .borrow_mut::<TimelineMeetingCard>()
            .unwrap()
            .set_invite(&mut s.cx, &legacy);
        assert!(!s.root.widget(&s.cx, ids!(passcode_row)).visible());
        assert_eq!(s.root.widget(&s.cx, ids!(passcode_value)).text(), "");
        assert!(matches!(
            emitted(&s.click(id!(join))),
            Some(MeetUiAction::JoinFromTimelineCard {
                passcode: None,
                pwd_token: None,
                ..
            })
        ));
        s.root
            .borrow_mut::<TimelineMeetingCard>()
            .unwrap()
            .set_known_passcode(&mut s.cx, Some("916623"));
        assert!(s.root.widget(&s.cx, ids!(passcode_row)).visible());
        assert_eq!(s.root.widget(&s.cx, ids!(passcode_value)).text(), "916623");
        assert!(
            matches!(emitted(&s.click(id!(join))),Some(MeetUiAction::JoinFromTimelineCard{passcode:Some(pin),pwd_token:None,..}) if pin=="916623")
        );
        s.root
            .borrow_mut::<TimelineMeetingCard>()
            .unwrap()
            .set_known_passcode(&mut s.cx, Some(""));
        assert!(!s.root.widget(&s.cx, ids!(passcode_row)).visible());
        s.root
            .borrow_mut::<TimelineMeetingCard>()
            .unwrap()
            .set_invite(&mut s.cx, &invite);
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
fn dialog_back_arrows_close_from_header_and_submit_spans_content() {
    on_test_cx(|| {
        for schedule in [false, true] {
            let mut s = Scene::new(|vm| {
                if schedule {
                    script_eval!(vm,{use mod.widgets.* ScheduleMeetingDialogView{}})
                } else {
                    script_eval!(vm,{use mod.widgets.* JoinMeetingDialogView{}})
                }
            });
            s.draw(400., 520.);
            let back = s.rect(id!(cancel));
            let title = s.rect(id!(dialog_title));
            assert_eq!(s.button_icon(id!(cancel)), "arrow-left.svg");
            assert_eq!(back.size, dvec2(36., 36.));
            assert!(back.pos.x + back.size.x < title.pos.x);
            assert!((back.center().y - title.center().y).abs() < 1.);
            assert_eq!(s.rect(id!(submit)).size, dvec2(352., 42.));
            assert!(matches!(
                emitted(&s.pointer_click(back.center())),
                Some(MeetUiAction::CloseModalDialog)
            ));
        }
    });
}

#[test]
fn smart_clipboard_explicit_fill_and_share_join() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* JoinMeetingDialogView{}}));
        let code = MeetingCode::from_prefix8("83920451").unwrap();
        let link = format!(
            "https://meet.hagency.org/j/{}?pwd=opaque-token\n密码：012345",
            code.digits()
        );
        s.root
            .borrow_mut::<JoinMeetingDialogView>()
            .unwrap()
            .prepare(&mut s.cx, "Alice", true);
        s.root
            .borrow_mut::<JoinMeetingDialogView>()
            .unwrap()
            .set_clipboard_hint(&mut s.cx, &link);

        s.draw(390., 844.);
        assert!(s.root.widget(&s.cx, ids!(hint_row)).visible());
        assert!(s.root.check_box(&s.cx, ids!(share_audio_on)).active(&s.cx));
        assert!(matches!(
            emitted(&s.pointer_click(s.rect(id!(share_audio_on)).center())),
            Some(MeetUiAction::SetScreenShareAudio(false))
        ));
        s.draw(400., 520.);
        let camera = s.rect(id!(camera_on));
        assert!(camera.pos.y + camera.size.y <= s.rect(id!(submit)).pos.y);
        assert_eq!(s.root.widget(&s.cx, ids!(code)).text(), "");
        s.click(id!(fill_code));
        assert_eq!(s.root.widget(&s.cx, ids!(code)).text(), code.formatted());
        assert_eq!(s.root.widget(&s.cx, ids!(passcode)).text(), "012345");
        let event = s.click(id!(submit));
        assert!(matches!(emitted(&event),Some(MeetUiAction::JoinDirect{
            meeting_code:c,passcode:Some(p),connect_audio:true,microphone:true,camera:false,share_screen_immediately:true,..
        }) if c==code.digits() && p=="012345"));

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
        assert_eq!(s.root.widget(&s.cx, ids!(passcode)).text(), "");
        assert!(emitted(&s.click(id!(submit))).is_none());
        assert!(s
            .root
            .widget(&s.cx, ids!(error_note))
            .text()
            .contains("失败"));
    });
}

#[test]
fn schedule_default_direct_and_waiting_room_opt_in() {
    on_test_cx(|| {
        let mut s =
            Scene::new(|vm| script_eval!(vm,{use mod.widgets.* ScheduleMeetingDialogView{}}));
        for (waiting, policy) in [
            (false, GuestJoinPolicy::PasscodeDirect),
            (true, GuestJoinPolicy::WaitingRoom),
        ] {
            s.draw(420., 560.);
            let submit = s.rect(id!(submit));
            assert!(submit.pos.y + submit.size.y <= 560.);
            s.root
                .widget(&s.cx, ids!(subject))
                .set_text(&mut s.cx, "Planning");
            if waiting {
                s.root
                    .borrow_mut::<ScheduleMeetingDialogView>()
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
            if waiting {
                // Numeric input filters non-ASCII digits before form validation.
                s.enter_text(id!(host_passcode), "１２３４５６");
                assert_eq!(s.root.widget(&s.cx, ids!(host_passcode)).text(), "");
                for invalid in ["12345", "1234567", "12345a"] {
                    s.enter_text(id!(host_passcode), invalid);
                    assert!(emitted(&s.click(id!(submit))).is_none());
                    assert_eq!(
                        s.root.widget(&s.cx, ids!(error_note)).text(),
                        "主持人密码需为 6 位数字"
                    );
                }
                s.enter_text(id!(host_passcode), "004357");
            }
            let event = s.click(id!(submit));
            assert!(
                matches!(emitted(&event),Some(MeetUiAction::Schedule{policy:p,duration_minutes:60,passcode,host_passcode,matrix_room_id,..})
                        if host_passcode.as_deref()==waiting.then_some("004357") && *p==policy && passcode=="012345" && matrix_room_id.as_deref()==waiting.then_some("!meeting:example.org")),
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
        assert!(!s.root.widget(&s.cx, ids!(canvas)).visible());
        assert_eq!(s.rect(id!(drawer)).size.x, 378.);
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
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .push_chat(&mut s.cx, "A", "Hello!");
        s.draw(1120., 720.);
        assert_eq!(s.root.widget(&s.cx, ids!(messages.body)).text(), "Hello!");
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
        has_host_passcode: false,
        host_passcode: None,
        passcode: None,
        pwd_token: None,
        join_url: format!("https://meet.hagency.org/j/{}", code.digits()),
        deep_link_url: String::new(),
        participant_count: 3,
        scheduled_start_ms: Some(1234),
        scheduled_end_ms: None,
        live_started_at_ms: None,
        server_now_ms: None,
        recording_active: false,
        recording_by_name: None,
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
        assert!(!s.root.widget(&s.cx, ids!(empty_card)).visible());
        s.draw(1120., 720.);
        assert_eq!(s.rect(id!(copy)).size, dvec2(96., 36.));
        assert_eq!(s.rect(id!(join_now)).size, dvec2(108., 36.));
        assert!(s.rect(id!(join_now)).pos.x > 900.);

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
        assert!(s.root.widget(&s.cx, ids!(empty_card)).visible());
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
        let board = s.root.widget(&s.cx, ids!(board));
        let zoom = || board.borrow::<crate::board::MeetBoard>().unwrap().zoom;
        let touch = |s: &mut Scene, time, points: &[(u64, f64, TouchState)]| {
            let touches = points
                .iter()
                .map(|&(uid, x, state)| TouchPoint {
                    state,
                    abs: center + dvec2(x, 0.),
                    time,
                    uid,
                    rotation_angle: 0.,
                    force: 1.,
                    radius: Vec2d::default(),
                    handled: Cell::new(Area::Empty),
                    sweep_lock: Cell::new(Area::Empty),
                })
                .collect();
            let event = Event::TouchUpdate(TouchUpdateEvent {
                time,
                window_id: WindowId(1, 1),
                modifiers: KeyModifiers::default(),
                touches,
            });
            s.root.handle_event(&mut s.cx, &event, &mut Scope::empty());
        };
        use TouchState::{Move, Start, Stop};
        touch(&mut s, 0.9, &[(1, -2., Start), (2, 2., Start)]);
        touch(&mut s, 1., &[(1, -24., Move), (2, 24., Move)]);
        assert_eq!(zoom().scale, 1.);
        // A third finger and reordered touches must not disturb the original pair.
        touch(
            &mut s,
            1.1,
            &[(3, 106., Start), (2, 60., Move), (1, -36., Move)],
        );
        assert_eq!(zoom().scale, 1.25);
        assert_eq!(zoom().offset, dvec2(12., 0.));
        touch(
            &mut s,
            1.2,
            &[(1, -36., Stop), (2, 60., Move), (3, 106., Move)],
        );
        touch(&mut s, 1.3, &[(2, 60., Stop), (3, 106., Move)]);
        touch(&mut s, 1.4, &[(3, -110., Move)]);
        touch(&mut s, 1.5, &[(3, -110., Stop)]);
        assert_eq!(zoom().scale, 1.25);
        assert_eq!(zoom().offset, dvec2(12., 0.));
        s.draw(390., 844.);
        assert!(s.root.widget(&s.cx, ids!(zoom_reset_btn)).visible());
        s.pointer_click(s.rect(id!(zoom_reset_btn)).center());
        assert_eq!(zoom().scale, 1.);
        touch(&mut s, 2., &[(1, -36., Start), (2, 36., Start)]);
        touch(&mut s, 2.1, &[(1, -40., Move), (2, 40., Move)]);
        touch(&mut s, 2.2, &[(1, -40., Stop), (2, 40., Stop)]);
        assert!(zoom().scale > 1.);
        s.pointer_click(center);
        s.pointer_click(center);
        assert_eq!(zoom().scale, 1.);
        s.draw(390., 844.);
        assert!(!s.root.widget(&s.cx, ids!(zoom_reset_btn)).visible());
    });
}

#[test]
fn pre_join_studio_centers_and_never_clips_desktop_actions() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* PreJoinLobbyView{}}));
        let code = MeetingCode::from_prefix8("89114293").unwrap();
        {
            let mut lobby = s.root.borrow_mut::<PreJoinLobbyView>().unwrap();
            lobby.set_meeting_code(&mut s.cx, code.digits());
            lobby.set_display_name(&mut s.cx, "Alice");
        }
        assert_eq!(
            s.root.widget(&s.cx, ids!(meeting_code_badge)).text(),
            format!("会议号：{}", code.formatted())
        );
        assert_eq!(s.root.widget(&s.cx, ids!(display_name)).text(), "Alice");
        let uid = s.root.text_input(&s.cx, ids!(display_name)).widget_uid();
        let a = s
            .cx
            .capture_actions(|cx| cx.widget_action(uid, TextInputAction::Changed("Tyrese".into())));
        s.root
            .handle_event(&mut s.cx, &Event::Actions(a), &mut Scope::empty());
        assert_eq!(s.root.widget(&s.cx, ids!(name)).text(), "Tyrese");
        assert_eq!(s.root.widget(&s.cx, ids!(initial)).text(), "T");
        s.root
            .widget(&s.cx, ids!(heading))
            .set_text(&mut s.cx, "Hagency 全六端原生视频会议实测室");
        for (w, h) in [(1120., 720.), (1180., 760.), (760., 620.), (390., 844.)] {
            s.draw(w, h);
            let preview = s.rect(id!(preview));
            let form = s.rect(id!(form));
            let enter = s.rect(id!(enter));
            let cancel = s.rect(id!(cancel));
            let columns = s.rect(id!(columns));
            assert!(
                preview.size.y <= 340. && (preview.size.x / preview.size.y - 16. / 9.).abs() < 0.01
            );
            assert_eq!(cancel.size, dvec2(36., 36.));
            assert_eq!(s.button_icon(id!(cancel)), "arrow-left.svg");
            assert!(cancel.pos.x + cancel.size.x < s.rect(id!(heading)).pos.x);
            assert_eq!(enter.size, dvec2(form.size.x - 44., 42.));
            assert!(enter.pos.y + 42. <= h && cancel.pos.y < enter.pos.y);
            if w >= 760. {
                let heading = s.rect(id!(heading));
                assert!(
                    heading.size.y > 30.
                        && heading.pos.y + heading.size.y <= s.rect(id!(meeting_code_badge)).pos.y,
                    "{heading:?}"
                );
                assert!(form.pos.x >= preview.pos.x + preview.size.x && form.size.x == 340.);
                assert!((columns.center().y - h * 0.5).abs() < 2.);
                assert!(columns.pos.y > 0. && columns.pos.y + columns.size.y <= h);
            } else {
                assert!(form.pos.y >= preview.pos.y + preview.size.y);
            }
        }
        s.root
            .borrow_mut::<PreJoinLobbyView>()
            .unwrap()
            .set_meeting_code(&mut s.cx, "");
        assert!(!s.root.widget(&s.cx, ids!(meeting_code_badge)).visible());
        assert!(matches!(
            emitted(&s.pointer_click(s.rect(id!(cancel)).center())),
            Some(MeetUiAction::CancelPreJoin)
        ));
    });
}

fn companion(active: bool) -> UiPersonalAgentOption {
    UiPersonalAgentOption {
        id: "assistant".into(),
        name: "Assistant".into(),
        active,
    }
}

fn configure_companion(s: &mut Scene) {
    s.root
        .borrow_mut::<MeetingStageView>()
        .unwrap()
        .set_personal_agents(&mut s.cx, vec![companion(true)]);
}

#[test]
fn stage_pills_and_dock_are_compact_and_centered() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_meeting(&mut s.cx, meeting(MeetingStatus::Live, "12345678"));
            stage.set_security(&mut s.cx, MeetingSecurity::Tls);
            stage.set_participants(&mut s.cx, vec![peer(1)]);
        }
        configure_companion(&mut s);
        for (w, h) in [
            (1120., 720.),
            (1180., 760.),
            (820., 1180.),
            (390., 844.),
            (375., 812.),
            (320., 640.),
        ] {
            s.draw(w, h);
            let dock = s.rect(id!(dock));
            let header = s.rect(id!(header));
            let mode = s.rect(id!(mode));
            let copy = s.rect(id!(copy));
            let mini = s.rect(id!(mini));
            assert_eq!(s.root.widget(&s.cx, ids!(mini)).visible(), w >= 600.);
            if w >= 600. {
                assert_eq!(mini.size, dvec2(32., 28.));
                assert!(mini.pos.x + mini.size.x <= w);
            }
            assert_eq!(mode.size, dvec2(32., 28.));
            assert_eq!(copy.size.y, 28.);
            assert!(
                copy.pos.x + copy.size.x <= header.pos.x + header.size.x,
                "{w}: {copy:?} {header:?}"
            );
            assert_eq!(
                s.root.widget(&s.cx, ids!(route)).visible(),
                crate::common::is_mobile_width(w)
            );
            assert!(!s.root.widget(&s.cx, ids!(flip)).visible());
            assert!(dock.size.x <= w && (dock.center().x - w / 2.).abs() < 1.);
            assert_eq!(
                s.rect(id!(mute)).size,
                dvec2(
                    if w < 365. {
                        48.
                    } else if w < 760. {
                        52.
                    } else if w < 900. {
                        58.
                    } else {
                        68.
                    },
                    if w < 560. { 42. } else { 50. }
                )
            );
            assert_eq!(
                s.rect(id!(leave)).size,
                dvec2(if w < 365. { 62. } else { 84. }, 40.)
            );
            if w >= 760. {
                assert_eq!(header.size.y, 44.);
                assert!(
                    copy.pos.x + copy.size.x <= mode.pos.x
                        && mode.pos.x + mode.size.x <= mini.pos.x
                );
                assert_eq!(dock.size.y, 64.);
                assert!(dock.size.x <= 870.);
                let mut right = dock.pos.x;
                for tool in [
                    id!(mute),
                    id!(whisper_btn),
                    id!(camera),
                    id!(share),
                    id!(record_btn),
                    id!(hand),
                    id!(advisor_btn),
                    id!(invite),
                    id!(members),
                    id!(chat),
                    id!(leave),
                ] {
                    let rect = s.rect(tool);
                    assert!(
                        rect.pos.x >= right
                            && rect.pos.y >= dock.pos.y
                            && rect.pos.y + rect.size.y <= dock.pos.y + dock.size.y,
                        "{tool} {rect:?} {dock:?}"
                    );
                    right = rect.pos.x + rect.size.x;
                }
                assert!(right <= dock.pos.x + dock.size.x);
            }
        }
    });
}

#[test]
fn solo_host_dissolves_and_multi_host_can_leave_without_ending() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_host(&mut s.cx, true);
        for n in 0..=2 {
            s.root
                .borrow_mut::<MeetingStageView>()
                .unwrap()
                .set_participants(&mut s.cx, (0..n).map(peer).collect());
            s.draw(1120., 720.);
            let actions = s.click(id!(leave));
            if n < 2 {
                assert!(matches!(
                    emitted(&actions),
                    Some(MeetUiAction::LeaveOrEndMeeting { end_for_all: true })
                ));
                assert!(!s.root.widget(&s.cx, ids!(leave_panel)).visible());
            } else {
                assert!(emitted(&actions).is_none());
                assert!(s.root.widget(&s.cx, ids!(leave_panel)).visible());
                assert!(matches!(
                    emitted(&s.click(id!(leave_only))),
                    Some(MeetUiAction::LeaveOrEndMeeting { end_for_all: false })
                ));
            }
        }
    });
}

fn source(id: &str, display: bool) -> ScreenShareSource {
    ScreenShareSource::new(id, format!("Source {id}"), display)
}
#[test]
fn share_audio_picker_and_banner_follow_capture_feedback() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_screen_share_sources(
                &mut s.cx,
                vec![source("desktop", true), source("editor", false)],
            );
        s.click(id!(share));
        s.draw(1120., 720.);
        let toggle = s.root.check_box(&s.cx, ids!(share_audio_toggle));
        assert!(toggle.active(&s.cx));
        assert!(matches!(
            emitted(&s.pointer_click(s.rect(id!(share_audio_toggle)).center())),
            Some(MeetUiAction::SetScreenShareAudio(false))
        ));
        assert!(!toggle.active(&s.cx));
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_media(&mut s.cx, false, false, true);
        s.draw(1120., 720.);
        let button = s.root.widget(&s.cx, ids!(share_audio_btn));
        assert_eq!(button.text(), "电脑声音: 关");
        assert!(matches!(
            emitted(&s.pointer_click(s.rect(id!(share_audio_btn)).center())),
            Some(MeetUiAction::SetScreenShareAudio(true))
        ));
        assert!(toggle.active(&s.cx));
        assert_eq!(button.text(), "电脑声音: 未采集");
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_screen_share_audio(&mut s.cx, true, true);
        assert_eq!(button.text(), "电脑声音: 开");
        s.draw(320., 760.);
        assert_eq!(button.text(), "声音开");
        assert!(s.rect(id!(stop_share_banner_btn)).pos.x + 84. <= 320.);
        assert!(matches!(
            emitted(&s.pointer_click(s.rect(id!(share_audio_btn)).center())),
            Some(MeetUiAction::SetScreenShareAudio(false))
        ));
        assert_eq!(button.text(), "声音关");
        assert!(!toggle.active(&s.cx));
    });
}

#[test]
fn source_picker_selects_exact_target_and_stops_from_banner() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_screen_share_sources(
                &mut s.cx,
                vec![source("desktop", true), source("editor", false)],
            );
        assert!(emitted(&s.click(id!(share))).is_none());
        s.draw(1120., 720.);
        assert!(s.root.widget(&s.cx, ids!(sources_panel)).visible());
        assert!(s.rect(id!(start_share)).size.y > 40.);
        assert!(emitted(&s.click(id!(start_share))).is_none());
        let pick_window = |s: &mut Scene| {
            let uid = s
                .root
                .widget(&s.cx, ids!(windows))
                .button(&s.cx, ids!(pick_source))
                .widget_uid();
            let a = s.cx.capture_actions(|cx| {
                cx.widget_action(uid, ButtonAction::Clicked(KeyModifiers::default()))
            });
            s.root
                .handle_event(&mut s.cx, &Event::Actions(a), &mut Scope::empty());
        };
        pick_window(&mut s);
        // A window closing between selection and confirmation must not share a replacement.
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_screen_share_sources(
                &mut s.cx,
                vec![source("desktop", true), source("slides", false)],
            );
        s.draw(1120., 720.);
        assert!(emitted(&s.click(id!(start_share))).is_none());
        pick_window(&mut s);
        let actions = s.click(id!(start_share));
        assert!(
            matches!(emitted(&actions),Some(MeetUiAction::StartScreenShareWithSource{source_id}) if source_id=="slides")
        );
        assert_eq!(actions.iter().filter(|a| a.is::<MeetUiAction>()).count(), 1);
        assert!(!s.root.widget(&s.cx, ids!(sources_panel)).visible());
        s.draw(390., 844.);
        assert!(s.root.widget(&s.cx, ids!(share_banner)).visible());
        assert!(s.rect(id!(stop_share_banner_btn)).size.x > 0.);
        assert!(matches!(
            emitted(&s.click(id!(stop_share_banner_btn))),
            Some(MeetUiAction::SetScreenSharing(false))
        ));
        assert!(!s.root.widget(&s.cx, ids!(share_banner)).visible());
        assert!(emitted(&s.click(id!(stop_share_banner_btn))).is_none());
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_screen_share_sources(&mut s.cx, vec![]);
        assert!(matches!(
            emitted(&s.click(id!(share))),
            Some(MeetUiAction::SetScreenSharing(true))
        ));
        assert!(matches!(
            emitted(&s.click(id!(share))),
            Some(MeetUiAction::SetScreenSharing(false))
        ));
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_screen_share_sources(&mut s.cx, vec![source("desktop", true)]);
        assert!(
            matches!(emitted(&s.click(id!(share))),Some(MeetUiAction::StartScreenShareWithSource{source_id}) if source_id=="desktop")
        );
    });
}

#[test]
fn gallery_paginates_share_before_nine_camera_slots() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let mut participants = (0..9).map(peer).collect::<Vec<_>>();
        participants[8].screen_sharing = true;
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_participants(&mut s.cx, participants);
        s.draw(390., 844.);
        s.click(id!(mode));
        s.draw(390., 844.);
        let tracks = s
            .root
            .borrow::<MeetingStageView>()
            .unwrap()
            .visible_tracks();
        assert_eq!(tracks.len(), 9);
        assert_eq!(tracks[0], ("8".into(), true));
        assert_eq!(s.root.widget(&s.cx, ids!(page)).text(), "1 / 2");
        s.click(id!(next));
        s.draw(390., 844.);
        s.pointer_click(s.rect(id!(main_tile)).center());
        assert_eq!(
            s.root
                .borrow::<MeetingStageView>()
                .unwrap()
                .visible_tracks(),
            [("8".into(), false)]
        );
    });
}

#[test]
fn decoded_screen_precedes_signaling_and_preserves_gallery_choice() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let mut peers = vec![peer(0), peer(1)];
        let mut f = frame();
        f.is_screen_share = true;
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_participants(&mut s.cx, peers.clone());
            stage.set_frame(&mut s.cx, &f).unwrap();
            assert_eq!(stage.visible_tracks()[0], ("1".into(), true));
        }
        s.draw(1120., 720.);
        let main = s.rect(id!(main_tile));
        let board = s.rect(id!(board));
        assert!((main.size.y / board.size.y - 0.78).abs() < 0.03);
        assert!(s
            .root
            .widget(&s.cx, ids!(main_tile.name))
            .text()
            .contains("正在共享屏幕"));
        s.click(id!(mode));
        peers[1].screen_sharing = true;
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_participants(&mut s.cx, peers);
            assert_eq!(
                stage.visible_tracks(),
                [("1".into(), true), ("0".into(), false), ("1".into(), false)]
            );
        }
        s.draw(1120., 720.);
        assert_eq!(s.main_aspect(), 1.);
        assert!(!s
            .root
            .widget(&s.cx, ids!(main_tile.name))
            .text()
            .contains("缩放"));
        // A different aspect proves a fresh frame reached the gallery, too.
        f.rotation_deg = 0;
        f.width = 4;
        f.y_plane.extend_from_within(..);
        f.uv_plane.extend_from_within(..);
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_frame(&mut s.cx, &f)
            .unwrap();
        s.draw(1120., 720.);
        assert_eq!(s.main_aspect(), 2.);
        s.pointer_click(s.rect(id!(main_tile)).center());
        s.draw(1120., 720.);
        assert_eq!(s.main_aspect(), 2.);
        assert_eq!(s.rect(id!(main_tile)), main);
        assert!(s
            .root
            .widget(&s.cx, ids!(main_tile.name))
            .text()
            .contains("滚轮/双指缩放"));
    });
}

#[test]
fn avatar_index_uses_trimmed_utf8_fnv1a() {
    for (name, index) in [
        ("Alice", 11.),
        (" Bob ", 4.),
        ("李明", 2.),
        ("张三", 3.),
        ("Émilie", 7.),
        ("", 1.),
    ] {
        assert_eq!(crate::video::hue_index(name), index);
    }
}

impl Scene {
    fn search_members(&mut self, query: &str) {
        let input = self.root.text_input(&self.cx, ids!(member_search));
        input.set_text(&mut self.cx, query);
        let actions = self.cx.capture_actions(|cx| {
            cx.widget_action(input.widget_uid(), TextInputAction::Changed(query.into()))
        });
        self.root
            .handle_event(&mut self.cx, &Event::Actions(actions), &mut Scope::empty());
        self.draw(1120., 720.);
    }

    fn member_action(&mut self, button: LiveId) -> ActionsBuf {
        let uid = self
            .root
            .widget(&self.cx, ids!(people))
            .button(&self.cx, &[button])
            .widget_uid();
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
fn member_search_controls_and_live_roster_changes() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let mut guest = peer(1);
        guest.display_name = "Ada".into();
        guest.hand_raised = true;
        guest.screen_sharing = true;
        guest.audio_muted = true;
        let mut meeting = meeting(MeetingStatus::Live, "12345678");
        meeting.guest_screen_share_allowed = true;
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_meeting(&mut s.cx, meeting);
            stage.set_local_peer(&mut s.cx, "0");
            stage.set_host(&mut s.cx, true);
            stage.set_participants(&mut s.cx, vec![peer(0), guest.clone()]);
            stage.set_waiting(&mut s.cx, vec![("w".into(), "Bob".into())]);
        }
        s.click(id!(members));
        s.draw(1120., 720.);
        assert!(s.root.widget(&s.cx, ids!(waiting_dot)).visible());
        assert_eq!(
            s.root.widget(&s.cx, ids!(panel_title)).text(),
            "参会成员 (2)"
        );
        assert_eq!(
            s.root.widget(&s.cx, ids!(waiting_title)).text(),
            "等候室 (1)"
        );
        assert_eq!(
            s.root.widget(&s.cx, ids!(people.person)).text(),
            "Guest 0（我）"
        );
        assert!(matches!(
            emitted(&s.click(id!(admit_all))),
            Some(MeetUiAction::HostControl(
                HostControlCommand::AdmitAllWaiting
            ))
        ));
        assert!(matches!(
            emitted(&s.click(id!(guest_share))),
            Some(MeetUiAction::HostControl(
                HostControlCommand::SetGuestScreenShare { allowed: false }
            ))
        ));
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_guest_screen_share_allowed(&mut s.cx, false);
            stage.set_waiting(&mut s.cx, vec![]);
        }
        assert!(!s.root.widget(&s.cx, ids!(waiting_dot)).visible());
        assert!(matches!(
            emitted(&s.click(id!(guest_share))),
            Some(MeetUiAction::HostControl(
                HostControlCommand::SetGuestScreenShare { allowed: true }
            ))
        ));
        s.search_members("  ADa ");
        assert_eq!(s.root.widget(&s.cx, ids!(people.person)).text(), "Ada");
        assert_eq!(s.root.widget(&s.cx, ids!(people.role)).text(), "访客");
        assert_eq!(
            s.root.widget(&s.cx, ids!(people.activity)).text(),
            "正在共享屏幕"
        );
        assert!(s.root.widget(&s.cx, ids!(people.hand_signal)).visible());
        assert_eq!(s.root.widget(&s.cx, ids!(people.first)).text(), "邀请开麦");
        assert!(
            matches!(emitted(&s.member_action(id!(first))),Some(MeetUiAction::HostControl(HostControlCommand::RequestUnmute{peer_id})) if peer_id=="1")
        );
        let drawer = s.rect(id!(drawer));
        for id in [
            id!(member_search),
            id!(person),
            id!(signals),
            id!(first),
            id!(second),
            id!(mute_all),
            id!(lock),
            id!(guest_share),
        ] {
            let r = s.rect(id);
            assert!(
                r.size.x > 0.
                    && r.pos.x >= drawer.pos.x
                    && r.pos.x + r.size.x <= drawer.pos.x + drawer.size.x
                    && r.pos.y + r.size.y <= drawer.pos.y + drawer.size.y,
                "{id} {r:?} {drawer:?}"
            );
        }
        guest.audio_muted = false;
        guest.screen_sharing = false;
        guest.hand_raised = false;
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_participants(&mut s.cx, vec![peer(0), guest]);
        s.draw(1120., 720.);
        assert_eq!(s.root.widget(&s.cx, ids!(people.activity)).text(), "发言中");
        assert!(
            matches!(emitted(&s.member_action(id!(first))),Some(MeetUiAction::HostControl(HostControlCommand::MutePeer{peer_id})) if peer_id=="1")
        );
        s.search_members("主持人");
        assert_eq!(
            s.root.widget(&s.cx, ids!(people.person)).text(),
            "Guest 0（我）"
        );
        assert!(!s.root.widget(&s.cx, ids!(people.member_actions)).visible());
        assert!(emitted(&s.member_action(id!(first))).is_none());
        s.search_members("nobody");
        assert!(s.root.widget(&s.cx, ids!(no_matches)).visible());
        assert_eq!(
            s.root
                .view(&s.cx, ids!(people))
                .borrow()
                .unwrap()
                .children
                .len(),
            0
        );
    });
}

#[test]
fn hand_and_chat_indicators_follow_session_and_drawer() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_meeting(&mut s.cx, meeting(MeetingStatus::Live, "12345678"));
            stage.set_local_peer(&mut s.cx, "0");
            stage.set_participants(&mut s.cx, vec![peer(0), peer(1)]);
        }
        assert!(matches!(
            emitted(&s.click(id!(hand))),
            Some(MeetUiAction::SetHandRaised(true))
        ));
        s.draw(1120., 720.);
        assert!(s.root.widget(&s.cx, ids!(main_tile.raised_hand)).visible());
        assert_eq!(s.root.widget(&s.cx, ids!(hand)).text(), "手放下");
        assert!(matches!(
            emitted(&s.click(id!(hand))),
            Some(MeetUiAction::SetHandRaised(false))
        ));
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_hand_raised(&mut s.cx, true);
        s.click(id!(members));
        s.draw(1120., 720.);
        assert_eq!(s.root.widget(&s.cx, ids!(people.activity)).text(), "已举手");
        assert!(s.root.widget(&s.cx, ids!(chat_empty)).visible());
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .push_chat(&mut s.cx, "Guest 1", "Hello");
        s.draw(390., 844.);
        assert!(s.root.widget(&s.cx, ids!(unread_dot)).visible());
        let dot = s.rect(id!(unread_dot));
        let chat = s.rect(id!(chat));
        assert!(
            dot.size.x == 8.
                && dot.pos.x >= chat.pos.x
                && dot.pos.x + dot.size.x <= chat.pos.x + chat.size.x,
            "{chat:?} {dot:?}"
        );
        s.click(id!(chat));
        assert!(!s.root.widget(&s.cx, ids!(unread_dot)).visible());
        assert!(!s.root.widget(&s.cx, ids!(chat_empty)).visible());
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .push_chat(&mut s.cx, "Guest 0", "Hi");
        s.draw(1120., 720.);
        assert!(!s.root.widget(&s.cx, ids!(unread_dot)).visible());
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_meeting(&mut s.cx, meeting(MeetingStatus::Live, "34567890"));
        assert!(s.root.widget(&s.cx, ids!(chat_empty)).visible());
        assert_eq!(s.root.widget(&s.cx, ids!(hand)).text(), "举手");
        assert_eq!(s.root.widget(&s.cx, ids!(members)).text(), "成员(0)");
    });
}

#[test]
fn cohost_admission_and_role_revocation_follow_live_participants() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let mut local = peer(1);
        local.role = ParticipantRole::CoHost;
        local.hand_raised = true;
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_participants(&mut s.cx, vec![peer(0), local.clone()]);
            stage.set_local_peer(&mut s.cx, "1");
            stage.set_waiting(&mut s.cx, vec![("w".into(), "Alice".into())]);
        }
        s.click(id!(members));
        s.draw(820., 1180.);
        assert!(s.root.widget(&s.cx, ids!(waiting_section)).visible());
        assert_eq!(s.root.widget(&s.cx, ids!(hand)).text(), "手放下");
        assert!(matches!(
            emitted(&s.click(id!(admit_all))),
            Some(MeetUiAction::HostControl(
                HostControlCommand::AdmitAllWaiting
            ))
        ));
        local.role = ParticipantRole::Member;
        local.hand_raised = false;
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_participants(&mut s.cx, vec![peer(0), local]);
        s.draw(390., 844.);
        assert_eq!(s.root.widget(&s.cx, ids!(hand)).text(), "举手");
        assert!(!s.root.widget(&s.cx, ids!(waiting_section)).visible());
        assert!(!s.root.widget(&s.cx, ids!(waiting_dot)).visible());
        for id in [id!(admit_all), id!(mute_all), id!(guest_share), id!(lock)] {
            assert!(emitted(&s.click(id)).is_none());
        }
    });
}

impl Scene {
    fn pointer_click(&mut self, abs: Vec2d) -> ActionsBuf {
        let window_id = WindowId(1, 1);
        let button = MouseButton::PRIMARY;
        self.cx.fingers.first_mouse_button = Some((button, window_id));
        let down = Event::MouseDown(MouseDownEvent {
            abs,
            button,
            window_id,
            modifiers: KeyModifiers::default(),
            handled: std::cell::Cell::new(Area::Empty),
            time: 1.,
        });
        let up = Event::MouseUp(MouseUpEvent {
            abs,
            button,
            window_id,
            modifiers: KeyModifiers::default(),
            time: 1.1,
        });
        self.root
            .handle_event(&mut self.cx, &down, &mut Scope::empty());
        let actions = self
            .cx
            .capture_actions(|cx| self.root.handle_event(cx, &up, &mut Scope::empty()));
        self.cx.fingers.first_mouse_button = None;
        self.cx.capture_actions(|cx| {
            self.root
                .handle_event(cx, &Event::Actions(actions), &mut Scope::empty())
        })
    }
    fn enter_text(&mut self, id: LiveId, text: &str) {
        let input = self.root.text_input(&self.cx, &[id]);
        input.set_text(&mut self.cx, text);
        let actions = self.cx.capture_actions(|cx| {
            cx.widget_action(input.widget_uid(), TextInputAction::Changed(text.into()))
        });
        self.root
            .handle_event(&mut self.cx, &Event::Actions(actions), &mut Scope::empty());
    }
}

#[test]
fn launch_card_bottom_edge_is_clickable() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingHubView{}}));
        s.draw(375., 812.);
        let card = s.rect(id!(join));
        assert_eq!(card.size.y, 118.);
        let point = dvec2(card.center().x, card.pos.y + card.size.y - 3.);
        assert!(matches!(
            emitted(&s.pointer_click(point)),
            Some(MeetUiAction::OpenJoinDialog {
                share_screen_immediately: false
            })
        ));
    });
}

#[test]
fn join_dialog_paste_defaults_audio_gate_and_reset() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* JoinMeetingDialogView{}}));
        s.draw(400., 520.);
        assert!(s.root.check_box(&s.cx, ids!(connect_audio)).active(&s.cx));
        assert!(s.root.check_box(&s.cx, ids!(mic_on)).active(&s.cx));
        assert!(!s.root.check_box(&s.cx, ids!(camera_on)).active(&s.cx));
        let code = MeetingCode::from_prefix8("89114293").unwrap();
        s.enter_text(
            id!(code),
            &format!("https://meet.hagency.org/j/{}?pwd=secret", code.digits()),
        );
        assert_eq!(s.root.widget(&s.cx, ids!(code)).text(), code.formatted());
        assert!(emitted(&s.click(id!(submit))).is_none());
        s.enter_text(id!(display_name), " Alice ");
        s.root
            .check_box(&s.cx, ids!(connect_audio))
            .set_active(&mut s.cx, false, Animate::No);
        s.root
            .check_box(&s.cx, ids!(camera_on))
            .set_active(&mut s.cx, true, Animate::No);
        assert!(s
            .root
            .button(&s.cx, ids!(submit))
            .borrow()
            .unwrap()
            .enabled());
        assert!(
            matches!(emitted(&s.click(id!(submit))),Some(MeetUiAction::JoinDirect{meeting_code,display_name,passcode:None,connect_audio:false,microphone:false,camera:true,share_screen_immediately:false}) if meeting_code==code.digits() && display_name=="Alice")
        );
        s.enter_text(
            id!(code),
            &format!("会议号 {} 密码：654321", code.formatted()),
        );
        assert_eq!(s.root.widget(&s.cx, ids!(passcode)).text(), "654321");
        s.root
            .borrow_mut::<JoinMeetingDialogView>()
            .unwrap()
            .set_error(&mut s.cx, "入会密码错误，请重新输入");
        s.draw(400., 520.);
        assert!(s.root.widget(&s.cx, ids!(error_note)).visible());
        let camera = s.rect(id!(camera_on));
        assert!(camera.pos.y + camera.size.y <= s.rect(id!(error_note)).pos.y);
        let submit = s.rect(id!(submit));
        assert!(submit.pos.y + submit.size.y <= 520.);
        s.root
            .borrow_mut::<JoinMeetingDialogView>()
            .unwrap()
            .prepare(&mut s.cx, "Bob", true);
        assert_eq!(
            s.root.widget(&s.cx, ids!(dialog_title)).text(),
            "共享屏幕入会"
        );
        assert_eq!(s.root.widget(&s.cx, ids!(passcode)).text(), "");
        assert_eq!(s.root.widget(&s.cx, ids!(code)).text(), "");
        assert!(!s.root.widget(&s.cx, ids!(error_note)).visible());
        assert!(matches!(
            emitted(&s.click(id!(cancel))),
            Some(MeetUiAction::CloseModalDialog)
        ));
    });
}

#[test]
fn device_menu_picks_host_index_and_defaults_all_pills() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* PreJoinLobbyView{}}));
        s.draw(375., 812.);
        let enter = s.rect(id!(enter));
        assert!(enter.pos.y + enter.size.y <= 812.);
        assert!(s.rect(id!(camera)).pos.y > s.rect(id!(mic)).pos.y);
        let preview = s.rect(id!(preview));
        assert!((preview.size.y - preview.size.x * 9. / 16.).abs() < 1.);
        for key in [id!(mic), id!(speaker), id!(camera)] {
            assert!(emitted(&s.click(key)).is_none());
            s.draw(375., 812.);
            assert!(s.root.widget(&s.cx, ids!(device_menu)).visible());
            assert_eq!(
                s.root
                    .view(&s.cx, ids!(device_rows))
                    .borrow()
                    .unwrap()
                    .children
                    .len(),
                1
            );
            s.click(id!(close_devices));
        }
        s.root
            .borrow_mut::<PreJoinLobbyView>()
            .unwrap()
            .set_device_options(
                &mut s.cx,
                DeviceKind::Microphone,
                vec!["内置".into(), "USB 麦克风".into()],
                0,
            );
        s.click(id!(mic));
        s.draw(1120., 720.);
        let row = s
            .root
            .view(&s.cx, ids!(device_rows))
            .borrow()
            .unwrap()
            .children[1]
            .1
            .clone();
        let point = row.area().rect(&s.cx).center();
        assert!(s.rect(id!(device_menu)).contains(point));
        assert!(matches!(
            emitted(&s.pointer_click(point)),
            Some(MeetUiAction::PickDevice {
                kind: DeviceKind::Microphone,
                index: 1
            })
        ));
        s.draw(1120., 720.);
        assert!(!s.root.widget(&s.cx, ids!(device_menu)).visible());
        assert_eq!(s.root.widget(&s.cx, ids!(mic)).text(), "USB 麦克风");
        assert_eq!(
            s.root.widget(&s.cx, ids!(toast_text)).text(),
            "已切换至：USB 麦克风"
        );
        assert!(s.root.widget(&s.cx, ids!(toast)).visible());
    });
}

#[test]
fn recording_toast_clean_invite_and_modal_takeover() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let mut info = meeting(MeetingStatus::Live, "12345678");
        info.join_url.push_str("?pwd=secret#token");
        assert!(!crate::common::invite_text(&info).contains("pwd="));
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_meeting(&mut s.cx, info);
            stage.set_security(&mut s.cx, MeetingSecurity::EndToEnd);
            stage.set_supports_camera_flip(&mut s.cx, true);
            stage.set_recording_state(&mut s.cx, false, true, Some("Alice"));
        }
        s.draw(1120., 720.);
        assert!(s.root.widget(&s.cx, ids!(rec_pill)).visible());
        assert!(s
            .root
            .widget(&s.cx, ids!(rec_text))
            .text()
            .contains("Alice"));
        assert_eq!(s.root.widget(&s.cx, ids!(record_btn)).text(), "录制");
        assert!(matches!(
            emitted(&s.click(id!(record_btn))),
            Some(MeetUiAction::ToggleRecording)
        ));
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_recording_state(&mut s.cx, true, true, None);
        assert_eq!(s.root.widget(&s.cx, ids!(record_btn)).text(), "停止录制");
        s.click(id!(copy));
        assert!(s.root.widget(&s.cx, ids!(toast)).visible());
        s.root.borrow_mut::<MeetingStageView>().unwrap().show_toast(
            &mut s.cx,
            "申请已被拒绝",
            true,
        );
        assert!(s.root.widget(&s.cx, ids!(warning)).visible());
        for w in [375., 320., 680., 820., 1120.] {
            s.draw(w, 812.);
            let copy = s.rect(id!(copy));
            assert!(copy.pos.x + copy.size.x <= w - 12.);
            if w >= 680. {
                assert!(
                    copy.pos.x + copy.size.x <= s.rect(id!(mode)).pos.x,
                    "{copy:?} {w}"
                );
            }
            for id in [
                id!(record_btn),
                id!(copy),
                id!(rec_pill),
                id!(hand),
                id!(leave),
            ] {
                let r = s.rect(id);
                assert!(
                    r.size.x > 0. && r.pos.x >= 0. && r.pos.x + r.size.x <= w,
                    "{id} {w} {r:?}"
                );
            }
        }
        for approved in [false, true] {
            s.root
                .borrow_mut::<MeetingStageView>()
                .unwrap()
                .set_screen_share_request(&mut s.cx, Some(("token".into(), "Alice".into())));
            s.draw(375., 812.);
            assert!(s.root.widget(&s.cx, ids!(takeover)).visible());
            assert!(emitted(&s.click(id!(leave))).is_none());
            let button = if approved { id!(approve) } else { id!(reject) };
            let point = s.rect(button).center();
            assert!(
                matches!(emitted(&s.pointer_click(point)),Some(MeetUiAction::RespondScreenShareTakeover{request_id,approved:a}) if request_id=="token" && *a==approved)
            );
            assert!(!s.root.widget(&s.cx, ids!(takeover)).visible());
        }
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_recording_state(&mut s.cx, false, false, None);
        assert!(!s.root.widget(&s.cx, ids!(rec_pill)).visible());
    });
}

#[test]
fn pip_hover_icons_stop_share_and_takeover() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingMiniPipView{}}));
        s.draw(320., 200.);
        assert!(!s
            .root
            .borrow::<MeetingMiniPipView>()
            .unwrap()
            .is_controls_hovered());
        assert!(!s.root.widget(&s.cx, ids!(hover_dock)).visible());
        assert_eq!(s.rect(id!(speaker)).size, dvec2(320., 200.));
        for (x, hovered) in [(80., true), (330., false)] {
            let motion = Event::MouseMove(MouseMoveEvent {
                abs: dvec2(x, 80.),
                window_id: WindowId(1, 1),
                lock_delta: Vec2d::default(),
                modifiers: KeyModifiers::default(),
                handled: std::cell::Cell::new(Area::Empty),
                time: 1.,
            });
            s.root.handle_event(&mut s.cx, &motion, &mut Scope::empty());
            assert_eq!(
                s.root
                    .borrow::<MeetingMiniPipView>()
                    .unwrap()
                    .is_controls_hovered(),
                hovered
            );
        }
        {
            let mut pip = s.root.borrow_mut::<MeetingMiniPipView>().unwrap();
            pip.set_screen_sharing(&mut s.cx, true);
            pip.set_controls_hovered(&mut s.cx, true);
        }
        s.draw(320., 200.);
        assert!(s.root.widget(&s.cx, ids!(hover_dock)).visible());
        for id in [id!(mute), id!(restore), id!(hangup)] {
            assert!(s.root.widget(&s.cx, &[id]).text().is_empty());
            assert_eq!(s.rect(id).size, dvec2(32., 32.));
        }
        assert!(matches!(
            emitted(&s.click(id!(mute))),
            Some(MeetUiAction::SetMicrophone(false))
        ));
        assert!(s.root.widget(&s.cx, ids!(mute)).text().is_empty());
        s.root
            .borrow_mut::<MeetingMiniPipView>()
            .unwrap()
            .set_overlay(&mut s.cx, true);
        s.draw(375., 812.);
        assert!(s.rect(id!(hover_dock)).size.x <= 132.);
        assert!(s.rect(id!(pip_share_bar)).size.x <= 132.);
        s.root
            .borrow_mut::<MeetingMiniPipView>()
            .unwrap()
            .set_controls_hovered(&mut s.cx, false);
        s.draw(375., 812.);
        let stop = s.rect(id!(stop_share)).center();
        assert!(matches!(
            emitted(&s.pointer_click(stop)),
            Some(MeetUiAction::SetScreenSharing(false))
        ));
        s.root
            .borrow_mut::<MeetingMiniPipView>()
            .unwrap()
            .set_screen_share_request(&mut s.cx, Some(("abc".into(), "Bob".into())));
        s.draw(375., 812.);
        assert!(
            matches!(emitted(&s.click(id!(approve))),Some(MeetUiAction::RespondScreenShareTakeover{request_id,approved:true}) if request_id=="abc")
        );
    });
}

impl Scene {
    fn off_state(&mut self, id: LiveId) -> f32 {
        let mut state = [-1.];
        self.root
            .button(&self.cx, &[id])
            .borrow()
            .unwrap()
            .draw_bg
            .get_instance(&mut self.cx, id!(off_state), &mut state);
        state[0]
    }
}

#[test]
fn preview_tools_toggle_devices_clear_old_video_and_yield_to_menu() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* PreJoinLobbyView{}}));
        {
            let mut lobby = s.root.borrow_mut::<PreJoinLobbyView>().unwrap();
            lobby.set_devices_enabled(&mut s.cx, false, true);
            lobby.set_frame(&mut s.cx, &frame()).unwrap();
            lobby.set_device_label(&mut s.cx, DeviceKind::Microphone, "MacBook Pro Microphone");
        }
        s.draw(1120., 720.);
        assert_eq!(s.off_state(id!(preview_mic)), 1.);
        assert_eq!(s.off_state(id!(preview_cam)), 0.);
        assert!(!s.root.widget(&s.cx, ids!(avatar)).visible());
        for id in [id!(preview_mic), id!(preview_cam)] {
            let r = s.rect(id);
            assert_eq!(r.size, dvec2(36., 36.));
            assert!(s.rect(id!(preview)).contains(r.pos + r.size));
            let result = s.pointer_click(r.center());
            if id == id!(preview_mic) {
                assert!(matches!(
                    emitted(&result),
                    Some(MeetUiAction::SetMicrophone(true))
                ));
                assert!(s.root.check_box(&s.cx, ids!(audio_on)).active(&s.cx));
                assert_eq!(s.off_state(id), 0.);
            } else {
                assert!(matches!(
                    emitted(&result),
                    Some(MeetUiAction::SetCamera(false))
                ));
                assert!(!s.root.check_box(&s.cx, ids!(video_on)).active(&s.cx));
                assert_eq!(s.off_state(id), 1.);
            }
        }
        assert!(matches!(
            emitted(&s.click(id!(preview_cam))),
            Some(MeetUiAction::SetCamera(true))
        ));
        s.draw(375., 812.);
        assert!(s.root.widget(&s.cx, ids!(avatar)).visible());
        let point = s.rect(id!(audio_on)).center();
        assert!(matches!(
            emitted(&s.pointer_click(point)),
            Some(MeetUiAction::SetMicrophone(false))
        ));
        assert_eq!(s.off_state(id!(preview_mic)), 1.);
        s.click(id!(camera));
        s.draw(375., 812.);
        assert!(!s.root.widget(&s.cx, ids!(preview_controls)).visible());
        assert!(emitted(&s.click(id!(preview_mic))).is_none());
        s.click(id!(close_devices));
        assert!(s.root.widget(&s.cx, ids!(preview_controls)).visible());
    });
}

#[test]
fn moderation_uses_live_permission_and_target_role() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let mut target = peer(1);
        target.audio_muted = true;
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_local_peer(&mut s.cx, "0");
            stage.set_participants(&mut s.cx, vec![peer(0), target.clone()]);
            stage.set_local_role(&mut s.cx, ParticipantRole::Host);
        }
        s.click(id!(members));
        s.search_members("Guest 1");
        assert!(matches!(
            emitted(&s.click(id!(forbid_all_mic))),
            Some(MeetUiAction::HostControl(HostControlCommand::MuteAll {
                allow_self_unmute: false
            }))
        ));
        assert!(matches!(
            emitted(&s.click(id!(mute_all))),
            Some(MeetUiAction::HostControl(HostControlCommand::MuteAll {
                allow_self_unmute: true
            }))
        ));
        assert_eq!(s.root.widget(&s.cx, ids!(forbid_mic)).text(), "禁麦");
        assert!(
            matches!(emitted(&s.member_action(id!(forbid_mic))),Some(MeetUiAction::HostControl(HostControlCommand::SetPeerUnmuteAllowed{peer_id,allow_self_unmute:false})) if peer_id=="1")
        );
        target.unmute_blocked = true;
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_participants(&mut s.cx, vec![peer(0), target.clone()]);
        assert_eq!(s.root.widget(&s.cx, ids!(activity)).text(), "已禁麦");
        assert_eq!(s.root.widget(&s.cx, ids!(forbid_mic)).text(), "解除禁麦");
        assert!(
            matches!(emitted(&s.member_action(id!(forbid_mic))),Some(MeetUiAction::HostControl(HostControlCommand::SetPeerUnmuteAllowed{peer_id,allow_self_unmute:true})) if peer_id=="1")
        );
        assert!(
            matches!(emitted(&s.member_action(id!(cohost_btn))),Some(MeetUiAction::HostControl(HostControlCommand::SetCoHost{peer_id,is_cohost:true})) if peer_id=="1")
        );
        target.role = ParticipantRole::CoHost;
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_participants(&mut s.cx, vec![peer(0), target.clone()]);
        s.draw(1120., 720.);
        assert_eq!(s.root.widget(&s.cx, ids!(cohost_btn)).text(), "取消联席");
        assert!(
            matches!(emitted(&s.member_action(id!(cohost_btn))),Some(MeetUiAction::HostControl(HostControlCommand::SetCoHost{peer_id,is_cohost:false})) if peer_id=="1")
        );
        for (width, height) in [(1120., 720.), (375., 812.), (320., 700.)] {
            s.draw(width, height);
            let drawer = s.rect(id!(drawer));
            for id in [
                id!(first),
                id!(forbid_mic),
                id!(cohost_btn),
                id!(second),
                id!(forbid_all_mic),
                id!(lock),
                id!(guest_share),
            ] {
                let r = s.rect(id);
                assert!(
                    r.size.x > 0. && drawer.contains(r.pos) && drawer.contains(r.pos + r.size),
                    "{width} {id} {r:?} {drawer:?}"
                );
            }
        }
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_local_role(&mut s.cx, ParticipantRole::CoHost);
            stage.set_host(&mut s.cx, true);
        }
        assert!(s.root.widget(&s.cx, ids!(host_controls)).visible());
        assert!(s.root.widget(&s.cx, ids!(claim_host_open)).visible());
        assert!(!s.root.widget(&s.cx, ids!(member_actions)).visible());
        assert!(emitted(&s.member_action(id!(forbid_mic))).is_none());
        target.role = ParticipantRole::Member;
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_participants(&mut s.cx, vec![peer(0), target]);
        assert!(s.root.widget(&s.cx, ids!(member_actions)).visible());
        assert!(!s.root.widget(&s.cx, ids!(cohost_btn)).visible());
        assert!(emitted(&s.member_action(id!(cohost_btn))).is_none());
        assert!(
            matches!(emitted(&s.member_action(id!(second))),Some(MeetUiAction::HostControl(HostControlCommand::KickPeer{peer_id,ban_rejoin:false})) if peer_id=="1")
        );
        assert!(matches!(
            emitted(&s.click(id!(leave))),
            Some(MeetUiAction::LeaveOrEndMeeting { end_for_all: false })
        ));
    });
}

#[test]
fn hard_mute_claim_host_and_secret_visibility_follow_role() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let mut info = meeting(MeetingStatus::Live, "12345678");
        info.has_host_passcode = true;
        info.host_passcode = Some("991100".into());
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_meeting(&mut s.cx, info);
            stage.set_local_role(&mut s.cx, ParticipantRole::Guest);
            stage.set_self_unmute_blocked(&mut s.cx, true);
        }
        s.draw(1120., 720.);
        for _ in 0..2 {
            assert!(matches!(
                emitted(&s.click(id!(mute))),
                Some(MeetUiAction::SetMicrophone(true))
            ));
            assert_eq!(s.root.widget(&s.cx, ids!(mute)).text(), "对外麦");
            assert_eq!(s.off_state(id!(mute)), 1.);
            assert_eq!(
                s.root.widget(&s.cx, ids!(toast_text)).text(),
                "主持人已禁止您自行开麦"
            );
        }
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_self_unmute_blocked(&mut s.cx, false);
        s.click(id!(mute));
        assert_eq!(s.off_state(id!(mute)), 0.);
        s.click(id!(members));
        s.draw(375., 812.);
        assert!(!s.root.widget(&s.cx, ids!(host_pin_bar)).visible());
        assert_eq!(s.root.widget(&s.cx, ids!(host_pin)).text(), "");
        s.click(id!(claim_host_open));
        s.enter_text(id!(claim_host_input), "1234");
        assert!(emitted(&s.click(id!(claim_host_submit))).is_none());
        assert_eq!(
            s.root.widget(&s.cx, ids!(toast_text)).text(),
            "请输入 6 位数字主持人密码。"
        );
        s.click(id!(claim_host_cancel));
        assert_eq!(s.root.widget(&s.cx, ids!(claim_host_input)).text(), "");
        s.click(id!(claim_host_open));
        s.enter_text(id!(claim_host_input), " 004357 ");
        s.draw(375., 812.);
        assert!(
            matches!(emitted(&s.click(id!(claim_host_submit))),Some(MeetUiAction::ClaimHost{host_passcode}) if host_passcode=="004357")
        );
        assert_eq!(s.root.widget(&s.cx, ids!(claim_host_input)).text(), "");
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_local_role(&mut s.cx, ParticipantRole::Host);
        assert_eq!(
            s.root.widget(&s.cx, ids!(host_pin)).text(),
            "主持人密码：991100"
        );
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_host_passcode(&mut s.cx, Some("886699"));
        s.draw(1120., 720.);
        assert!(s.root.widget(&s.cx, ids!(host_pin_bar)).visible());
        assert_eq!(
            s.root.widget(&s.cx, ids!(host_pin)).text(),
            "主持人密码：886699"
        );
        assert!(!s.root.widget(&s.cx, ids!(claim_host_box)).visible());
        assert!(!s.root.widget(&s.cx, ids!(claim_host_open)).visible());
        s.click(id!(copy_host_pin));
        assert_eq!(
            s.root.widget(&s.cx, ids!(toast_text)).text(),
            "主持人密码已复制到剪贴板。"
        );
        assert!(
            matches!(emitted(&s.click(id!(invite))),Some(MeetUiAction::ShareInviteToMatrixRoom{meeting}) if meeting.host_passcode.is_none())
        );
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_host(&mut s.cx, false);
        assert!(!s.root.widget(&s.cx, ids!(host_pin_bar)).visible());
        assert_eq!(s.root.widget(&s.cx, ids!(host_pin)).text(), "");
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_host(&mut s.cx, true);
        assert!(!s.root.widget(&s.cx, ids!(host_pin_bar)).visible());
    });
}

fn advisor_task(id: &str, dispatched: bool) -> UiAgentTaskProposal {
    UiAgentTaskProposal {
        proposal_id: id.into(),
        target_label: "Muse".into(),
        title: "活动海报".into(),
        detail: "请 Muse 做一张活动海报".into(),
        meta: "03:42 · Tyrese".into(),
        dispatched,
    }
}

#[test]
fn advisor_drawer_actions_and_private_feed_reset() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_meeting(&mut s.cx, meeting(MeetingStatus::Live, "12345678"));
        s.draw(1120., 720.);
        s.pointer_click(s.rect(id!(advisor_btn)).center());
        s.draw(1120., 720.);
        assert!(s.root.widget(&s.cx, ids!(advisor_panel)).visible());
        assert_eq!(
            s.root.widget(&s.cx, ids!(panel_title)).text(),
            "AI 会议参谋"
        );
        assert!(s
            .root
            .widget(&s.cx, ids!(advisor_presence))
            .text()
            .contains("静默旁听中"));
        assert!(matches!(
            emitted(&s.click(id!(ask_advisor_btn))),
            Some(MeetUiAction::AskMeetingAdvisor { prompt: None })
        ));
        assert!(matches!(
            emitted(&s.click(id!(catch_up_btn))),
            Some(MeetUiAction::RequestAdvisorCatchUp)
        ));
        assert!(emitted(&s.click(id!(advisor_send))).is_none());
        assert!(matches!(
            emitted(&s.click(id!(advisor_pause))),
            Some(MeetUiAction::SetAdvisorListening(false))
        ));
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_advisor_state(&mut s.cx, false, false, "");
        assert_eq!(
            s.root.widget(&s.cx, ids!(advisor_presence)).text(),
            "已暂停旁听"
        );
        assert!(matches!(
            emitted(&s.click(id!(advisor_pause))),
            Some(MeetUiAction::SetAdvisorListening(true))
        ));
        s.enter_text(id!(advisor_input), " @Claude 怎么做？ ");
        assert!(
            matches!(emitted(&s.click(id!(advisor_send))),Some(MeetUiAction::AskMeetingAdvisor{prompt:Some(t)}) if t=="@Claude 怎么做？")
        );
        assert!(s.root.widget(&s.cx, ids!(advisor_input)).text().is_empty());
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_advisor_state(&mut s.cx, true, true, "版本上线");
            stage.push_advisor_reply(&mut s.cx, "建议", "先灰度", false);
            stage.push_advisor_reply(&mut s.cx, "快速回顾", "决定先灰度", true);
            stage.set_task_proposals(&mut s.cx, vec![advisor_task("A", false)]);
        }
        s.draw(1120., 720.);
        assert!(s
            .root
            .widget(&s.cx, ids!(advisor_presence))
            .text()
            .contains("响应中"));
        assert_eq!(s.root.widget(&s.cx, ids!(advisor_topic)).text(), "版本上线");
        let rows = s
            .root
            .view(&s.cx, ids!(advisor_feed))
            .borrow()
            .unwrap()
            .children
            .clone();
        assert_eq!(
            rows[0].1.widget(&s.cx, ids!(insight_label)).text(),
            "私密补课"
        );
        assert_eq!(
            rows[1].1.widget(&s.cx, ids!(insight_label)).text(),
            "参谋建议"
        );
        s.enter_text(id!(advisor_input), "private");
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_meeting(&mut s.cx, meeting(MeetingStatus::Live, "87654321"));
        s.draw(1120., 720.);
        for id in [id!(advisor_feed), id!(proposal_list)] {
            assert!(s
                .root
                .view(&s.cx, &[id])
                .borrow()
                .unwrap()
                .children
                .is_empty());
        }
        assert!(!s.root.widget(&s.cx, ids!(advisor_dot)).visible());
        assert!(s.root.widget(&s.cx, ids!(advisor_input)).text().is_empty());
    });
}

#[test]
fn advisor_cards_wait_for_confirmation_and_route_exact_ids() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        s.draw(1120., 720.);
        s.click(id!(advisor_btn));
        let set = |s: &mut Scene, items| {
            s.root
                .borrow_mut::<MeetingStageView>()
                .unwrap()
                .set_task_proposals(&mut s.cx, items)
        };
        set(
            &mut s,
            vec![advisor_task("A", false), advisor_task("B", false)],
        );
        s.draw(1120., 720.);
        assert!(s.root.widget(&s.cx, ids!(advisor_dot)).visible());
        let rows = s
            .root
            .view(&s.cx, ids!(proposal_list))
            .borrow()
            .unwrap()
            .children
            .clone();
        assert_eq!(
            rows[0].1.widget(&s.cx, ids!(task_meta)).text(),
            "03:42 · Tyrese"
        );
        assert_eq!(rows[1].1.widget(&s.cx, ids!(task_target)).text(), "Muse");
        let pos = rows[1]
            .1
            .widget(&s.cx, ids!(approve_task))
            .area()
            .rect(&s.cx)
            .center();
        assert!(
            matches!(emitted(&s.pointer_click(pos)),Some(MeetUiAction::ApproveAdvisorTask{proposal_id}) if proposal_id=="B")
        );
        assert_eq!(rows[1].1.widget(&s.cx, ids!(task_status)).text(), "处理中…");
        assert!(
            matches!(emitted(&s.click(id!(dismiss_task))),Some(MeetUiAction::DismissAdvisorTask{proposal_id}) if proposal_id=="A")
        );
        set(&mut s, vec![advisor_task("B", true)]);
        s.draw(1120., 720.);
        assert!(!s.root.widget(&s.cx, ids!(advisor_dot)).visible());
        assert_eq!(
            s.root.widget(&s.cx, ids!(task_status)).text(),
            "✓ 已派发至 Muse"
        );
        assert!(emitted(&s.click(id!(approve_task))).is_none());
    });
}

#[test]
fn advisor_dock_and_drawer_fit_phone_and_desktop() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_task_proposals(&mut s.cx, vec![advisor_task("A", false)]);
        s.click(id!(advisor_btn));
        for (w, h) in [
            (320., 640.),
            (375., 812.),
            (680., 760.),
            (760., 720.),
            (840., 720.),
            (1280., 800.),
        ] {
            s.draw(w, h);
            let dock = s.rect(id!(dock));
            assert!(
                dock.pos.x >= 11. && dock.pos.x + dock.size.x <= w - 11.,
                "{w} {dock:?}"
            );
            let drawer = s.rect(id!(drawer));
            for id in [
                id!(ask_advisor_btn),
                id!(catch_up_btn),
                id!(advisor_input),
                id!(advisor_send),
                id!(approve_task),
                id!(dismiss_task),
            ] {
                let r = s.rect(id);
                assert!(
                    r.size.x > 0.
                        && r.pos.x >= drawer.pos.x
                        && r.pos.x + r.size.x <= drawer.pos.x + drawer.size.x,
                    "{w} {id} {r:?} {drawer:?}"
                );
                if id != id!(approve_task) && id != id!(dismiss_task) {
                    assert!(r.pos.y + r.size.y <= dock.pos.y);
                }
            }
        }
    });
}

impl Scene {
    fn button_icon(&self, id: LiveId) -> String {
        let button = self.root.button(&self.cx, &[id]);
        let button = button.borrow().unwrap();
        let svg = button.draw_icon.svg.as_ref().unwrap();
        let resources = self.cx.script_data.resources.resources.borrow();
        let r = resources
            .iter()
            .find(|r| r.has_handle(svg.heap_key(), svg.as_handle()))
            .unwrap();
        assert!(r.loaded_len() > 0);
        r.dependency_path
            .as_ref()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap()
            .into()
    }
}

#[test]
fn lucide_assets_are_embedded_and_render_on_mobile_and_desktop() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingHubView{}}));
        {
            use makepad_widgets::makepad_platform::script::res::CxScriptResourceData;
            let resources = s.cx.script_data.resources.resources.borrow();
            let icons = resources
                .iter()
                .filter(|r| {
                    r.dependency_path
                        .as_deref()
                        .is_some_and(|s| s.starts_with("hagency_meet_ui/resources/icons/"))
                })
                .collect::<Vec<_>>();
            assert_eq!(icons.len(), crate::icons::ICONS.len());
            for (name, bytes) in crate::icons::ICONS {
                let r = icons
                    .iter()
                    .find(|r| r.abs_path.ends_with(&format!("/{name}")))
                    .unwrap();
                assert!(!r.is_error(), "{name}");
                assert!(
                    matches!(&r.data,CxScriptResourceData::Loaded(data) if data.as_slice()==*bytes),
                    "{name}"
                );
                let svg = std::str::from_utf8(bytes).unwrap();
                let stroke = match *name {
                    "arrow-left.svg"
                    | "layout-grid.svg"
                    | "layout-spotlight.svg"
                    | "picture-in-picture-2.svg" => "2",
                    _ => "1.75",
                };
                assert!(svg.contains(r#"viewBox="0 0 24 24""#));
                assert!(svg.contains(&format!(r#"stroke-width="{stroke}""#)));
                assert!(svg.lines().nth(1).unwrap().contains("M1 1M23 23"));
            }
        }
        for w in [320., 375., 1280.] {
            s.draw(w, 800.);
        }
        for (id, name) in [
            (id!(quick), "video.svg"),
            (id!(join), "square-plus.svg"),
            (id!(schedule), "calendar-plus.svg"),
            (id!(share), "monitor-up.svg"),
        ] {
            assert_eq!(s.button_icon(id), name);
        }
        drop(s);
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* PreJoinLobbyView{}}));
        for w in [320., 375., 1280.] {
            s.draw(w, 800.);
        }
        assert_eq!(s.button_icon(id!(speaker)), "volume-2.svg");
        s.root
            .borrow_mut::<PreJoinLobbyView>()
            .unwrap()
            .set_devices_enabled(&mut s.cx, false, true);
        assert_eq!(s.button_icon(id!(preview_mic)), "mic-off.svg");
        assert_eq!(s.button_icon(id!(preview_cam)), "video.svg");
        drop(s);
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        for w in [320., 375., 1280.] {
            s.draw(w, 800.);
        }
        assert_eq!(s.button_icon(id!(mute)), "mic-off.svg");
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_media(&mut s.cx, true, false, true);
            stage.set_recording_state(&mut s.cx, true, true, None);
        }
        s.draw(375., 812.);
        assert_eq!(s.button_icon(id!(mute)), "mic.svg");
        assert_eq!(s.button_icon(id!(camera)), "video-off.svg");
        assert_eq!(s.button_icon(id!(record_btn)), "square.svg");
        assert_eq!(s.button_icon(id!(share)), "monitor-off.svg");
        drop(s);
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingMiniPipView{}}));
        {
            let mut pip = s.root.borrow_mut::<MeetingMiniPipView>().unwrap();
            pip.set_controls_hovered(&mut s.cx, true);
            pip.set_screen_sharing(&mut s.cx, true);
            pip.set_muted(&mut s.cx, true);
        }
        for w in [320., 375., 1280.] {
            s.draw(w, 800.);
        }
        assert_eq!(s.button_icon(id!(mute)), "mic-off.svg");
        assert_eq!(s.button_icon(id!(restore)), "maximize-2.svg");
        assert_eq!(s.button_icon(id!(hangup)), "phone-off.svg");
    });
}

#[test]
fn hub_busy_guard_survives_feed_refresh_and_clears() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingHubView{}}));
        let m = meeting(MeetingStatus::Live, "12345678");
        let busy = |s: &mut Scene, action: Option<&str>| {
            s.root
                .borrow_mut::<MeetingHubView>()
                .unwrap()
                .set_busy_action(&mut s.cx, action)
        };
        busy(&mut s, Some("quick"));
        s.draw(375., 812.);
        assert_eq!(s.root.widget(&s.cx, ids!(quick)).text(), "正在创建…");
        assert!(emitted(&s.click(id!(quick))).is_none());
        busy(&mut s, Some(&m.meeting_code));
        s.root
            .borrow_mut::<MeetingHubView>()
            .unwrap()
            .set_meetings(&mut s.cx, vec![m]);
        s.draw(1280., 840.);
        assert_eq!(s.root.widget(&s.cx, ids!(quick)).text(), "快速会议");
        assert_eq!(s.root.widget(&s.cx, ids!(join_now)).text(), "正在入会…");
        assert!(emitted(&s.click(id!(join_now))).is_none());
        busy(&mut s, None);
        assert_eq!(s.root.widget(&s.cx, ids!(join_now)).text(), "立即加入");
        assert!(matches!(
            emitted(&s.click(id!(join_now))),
            Some(MeetUiAction::EnterActiveMeeting(_))
        ));
    });
}

#[test]
fn connecting_card_shows_context_and_restores_board() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let m = meeting(MeetingStatus::Live, "12345678");
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_meeting(&mut s.cx, m.clone());
            stage.set_connecting_state(&mut s.cx, true, "正在连接…");
        }
        for w in [320., 375., 1180.] {
            s.draw(w, 720.);
            let r = s.rect(id!(connecting_card));
            assert!(
                r.pos.x >= 12. && r.pos.x + r.size.x <= w - 12. && r.size.y > 100.,
                "{r:?}"
            );
            assert!(!s.root.widget(&s.cx, ids!(empty_stage)).visible());
            assert!(!s.root.widget(&s.cx, ids!(board)).visible());
            assert_eq!(
                s.root.widget(&s.cx, ids!(connecting_code)).text(),
                m.formatted_code
            );
            assert_eq!(s.root.widget(&s.cx, ids!(connecting_title)).text(), m.title);
            assert_eq!(
                s.root.widget(&s.cx, ids!(connecting_detail)).text(),
                "正在连接…"
            );
        }
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_connecting_state(&mut s.cx, false, "");
        s.draw(375., 812.);
        assert!(!s.root.widget(&s.cx, ids!(connecting_layer)).visible());
        assert!(!s.root.widget(&s.cx, ids!(connecting_card)).visible());
        assert!(s.root.widget(&s.cx, ids!(empty_stage)).visible());
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_participants(&mut s.cx, vec![peer(0)]);
        s.draw(375., 812.);
        assert!(s.root.widget(&s.cx, ids!(board)).visible());
    });
}

#[test]
fn network_hud_updates_while_open_and_fits_narrow_header() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let mut q = UiNetworkQuality {
            bars: 4,
            rtt_ms: Some(18),
            jitter_ms: Some(2),
            loss_up_pct: 0.,
            loss_down_pct: 0.4,
            bitrate_up_kbps: 1800,
            bitrate_down_kbps: 2400,
            width: 1280,
            height: 720,
            fps: 30,
            transport: "UDP".into(),
        };
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_meeting(&mut s.cx, meeting(MeetingStatus::Live, "12345678"));
            stage.set_security(&mut s.cx, MeetingSecurity::Tls);
            stage.set_recording_state(&mut s.cx, false, true, Some("Alice"));
            stage.set_supports_camera_flip(&mut s.cx, true);
            stage.set_network_quality(&mut s.cx, q.clone());
        }
        s.draw(1180., 760.);
        assert_eq!(s.root.widget(&s.cx, ids!(net_pill)).text(), "18 ms");
        assert!(!s.root.widget(&s.cx, ids!(net_popover)).visible());
        s.pointer_click(s.rect(id!(net_pill)).center());
        for w in [320., 375., 680., 760., 820., 1180.] {
            s.draw(w, 760.);
            let r = s.rect(id!(net_popover));
            let header = s.rect(id!(header));
            assert!(
                r.pos.x >= 12.
                    && r.pos.x + r.size.x <= w - 12.
                    && r.pos.y >= header.pos.y + header.size.y
                    && r.pos.y + r.size.y <= 760.,
                "{r:?} {header:?}"
            );
            for id in [
                id!(net_pill),
                id!(copy),
                id!(time_pill),
                id!(code_pill),
                id!(rec_pill),
            ] {
                let a = s.rect(id);
                assert!(
                    a.pos.x >= header.pos.x && a.pos.x + a.size.x <= header.pos.x + header.size.x,
                    "{w} {id} {a:?} {header:?}"
                );
            }
        }
        for (id, txt) in [
            (id!(net_latency), "18 ms  ·  抖动 2 ms"),
            (id!(net_rate), "↑ 1.8 Mbps  /  ↓ 2.4 Mbps"),
            (id!(net_loss), "↑ 0.0%  /  ↓ 0.4%"),
            (id!(net_media), "1280×720 @ 30fps  ·  UDP"),
        ] {
            assert_eq!(s.root.widget(&s.cx, &[id]).text(), txt);
        }
        for (bars, label) in [
            (4, "极佳"),
            (3, "良好"),
            (2, "一般"),
            (1, "较差"),
            (0, "测速中"),
        ] {
            q.bars = bars;
            q.bitrate_up_kbps = 890;
            s.root
                .borrow_mut::<MeetingStageView>()
                .unwrap()
                .set_network_quality(&mut s.cx, q.clone());
            s.draw(320., 640.);
            assert!(s.root.widget(&s.cx, ids!(net_popover)).visible());
            assert_eq!(s.root.widget(&s.cx, ids!(net_status)).text(), label);
            let mut value = [-1.];
            s.root
                .button(&s.cx, ids!(net_pill))
                .borrow()
                .unwrap()
                .draw_bg
                .get_instance(&mut s.cx, id!(bars), &mut value);
            assert_eq!(value[0], bars as f32);
        }
        assert_eq!(
            s.root.widget(&s.cx, ids!(net_rate)).text(),
            "↑ 890 kbps  /  ↓ 2.4 Mbps"
        );
        s.click(id!(net_pill));
        assert!(!s.root.widget(&s.cx, ids!(net_popover)).visible());
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_network_quality(&mut s.cx, UiNetworkQuality::default());
        assert_eq!(s.root.widget(&s.cx, ids!(net_pill)).text(), "检测中");
    });
}

fn companion_peer(i: usize) -> ParticipantSummary {
    let mut p = peer(i);
    p.personal_agents = vec!["Claude".into(), "WorkBuddy".into()];
    p.personal_agent_count = 2;
    p.display_name = "A very long participant name 测试极长的视频画面签名".into();
    p
}

#[test]
fn personal_badges_follow_live_cell_width_and_roster() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let peers = |s: &mut Scene, peers| {
            s.root
                .borrow_mut::<MeetingStageView>()
                .unwrap()
                .set_participants(&mut s.cx, peers)
        };
        peers(&mut s, vec![peer(0)]);
        s.draw(1180., 720.);
        assert!(!s.root.widget(&s.cx, ids!(main_tile.agent_badge)).visible());
        peers(&mut s, (0..9).map(companion_peer).collect());
        for w in [1180., 320., 375., 740., 1180.] {
            s.draw(w, 812.);
            for id in [id!(main_tile), id!(tile_1), id!(tile_8)] {
                let tile = s.root.widget(&s.cx, &[id]);
                let cell = tile.area().rect(&s.cx);
                let badge = tile.widget(&s.cx, ids!(agent_badge));
                let bounds = badge.area().rect(&s.cx);
                let identity = tile.widget(&s.cx, ids!(identity)).area().rect(&s.cx);
                assert!(badge.visible() && bounds.size.x > 0., "{cell:?} {bounds:?}");
                assert_eq!(tile.widget(&s.cx, ids!(agent_count)).text(), "2");
                let suffix = tile.widget(&s.cx, ids!(agent_suffix));
                assert_eq!(suffix.text(), "Agent");
                assert_eq!(suffix.visible(), cell.size.x >= 180.);
                assert!(
                    identity.pos.x + identity.size.x <= bounds.pos.x
                        && bounds.pos.x + bounds.size.x <= cell.pos.x + cell.size.x
                        && bounds.pos.y > cell.center().y,
                    "{w} {cell:?} {identity:?} {bounds:?}"
                );
            }
        }
        s.click(id!(members));
        s.draw(1180., 720.);
        assert_eq!(
            s.root.widget(&s.cx, ids!(member_agents)).text(),
            "✦ 2 Agent (Claude, WorkBuddy)"
        );
        let mut changed = companion_peer(0);
        changed.personal_agents[1] = "Muse".into();
        peers(&mut s, vec![changed]);
        s.draw(1180., 720.);
        assert!(s
            .root
            .widget(&s.cx, ids!(member_agents))
            .text()
            .contains("Muse"));
        let mut same = companion_peer(0);
        same.personal_agents = vec!["Claude".into(), "Atlas".into()];
        peers(&mut s, vec![same.clone()]);
        s.draw(1180., 720.);
        assert!(s
            .root
            .widget(&s.cx, ids!(member_agents))
            .text()
            .contains("Atlas"));
        same.personal_agents.clear();
        same.personal_agent_count = 0;
        peers(&mut s, vec![same]);
        s.draw(1180., 720.);
        assert!(!s.root.widget(&s.cx, ids!(member_agents)).visible());
        assert!(!s.root.widget(&s.cx, ids!(main_tile.agent_badge)).visible());
    });
}

#[test]
fn compact_filmstrip_and_pip_show_the_agent_count() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let mut peers: Vec<_> = (0..4).map(companion_peer).collect();
        peers[0].screen_sharing = true;
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_participants(&mut s.cx, peers);
        s.draw(320., 812.);
        assert!(s.root.widget(&s.cx, ids!(main_tile.agent_suffix)).visible());
        assert!(s.root.widget(&s.cx, ids!(tile_1.agent_badge)).visible());
        assert!(!s.root.widget(&s.cx, ids!(tile_1.agent_suffix)).visible());
        drop(s);
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingMiniPipView{}}));
        s.root
            .borrow_mut::<MeetingMiniPipView>()
            .unwrap()
            .set_speaker(&mut s.cx, companion_peer(0));
        for w in [179., 180., 132., 320.] {
            s.draw(w, 188.);
            assert_eq!(
                s.root.widget(&s.cx, ids!(agent_suffix)).visible(),
                w >= 180.
            );
            let identity = s.rect(id!(identity));
            assert!(identity.pos.x + identity.size.x <= s.rect(id!(agent_badge)).pos.x);
        }
    });
}

#[test]
fn advisor_personal_chips_emit_host_ids_without_optimistic_access() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        assert!(!s.root.widget(&s.cx, ids!(whisper_btn)).visible());
        let options: Vec<_> = ["Claude", "WorkBuddy", "Muse", "Grok Bot"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| UiPersonalAgentOption {
                id: format!("agent-{i}"),
                name: name.into(),
                active: i % 2 == 0,
            })
            .collect();
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_personal_agents(&mut s.cx, options);
        s.click(id!(advisor_btn));
        s.draw(320., 812.);
        assert!(s.root.widget(&s.cx, ids!(whisper_btn)).visible());
        assert!(s.root.widget(&s.cx, ids!(personal_card)).visible());
        assert_eq!(
            s.root.widget(&s.cx, ids!(personal_summary)).text(),
            "已带 2 个个人 Agent 入会"
        );
        let chips = s
            .root
            .view(&s.cx, ids!(personal_chips))
            .borrow()
            .unwrap()
            .children
            .clone();
        assert_eq!(chips.len(), 4);
        let card = s.rect(id!(personal_card));
        assert!(card.pos.y + card.size.y <= s.rect(id!(ask_advisor_btn)).pos.y);
        for (i, (_, chip)) in chips.iter().enumerate() {
            let rect = chip.area().rect(&s.cx);
            assert!(
                rect.pos.x >= card.pos.x && rect.pos.x + rect.size.x <= card.pos.x + card.size.x,
                "{i} {rect:?} {card:?}"
            );
            let mut selected = [-1.];
            chip.borrow::<Button>().unwrap().draw_bg.get_instance(
                &mut s.cx,
                id!(selected),
                &mut selected,
            );
            assert_eq!(selected[0], if i % 2 == 0 { 1. } else { 0. });
            let action = s.pointer_click(rect.center());
            assert!(
                matches!(emitted(&action),Some(MeetUiAction::TogglePersonalAgent{agent_id,active}) if *agent_id==format!("agent-{i}") && *active==(i%2==1)),
                "{i} {:?}",
                emitted(&action)
            );
        }
        assert_eq!(
            s.root.widget(&s.cx, ids!(personal_summary)).text(),
            "已带 2 个个人 Agent 入会"
        );
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_personal_agents(&mut s.cx, vec![]);
        assert!(!s.root.widget(&s.cx, ids!(personal_card)).visible());
        assert!(!s.root.widget(&s.cx, ids!(whisper_btn)).visible());
    });
}

#[test]
fn whisper_requires_selected_recipients_and_stops_on_last_uncheck() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_personal_agents(&mut s.cx, vec![companion(false)]);
        s.draw(1180., 720.);
        assert!(emitted(&s.click(id!(whisper_btn))).is_none());
        assert!(s.root.widget(&s.cx, ids!(advisor_panel)).visible());
        assert_eq!(
            s.root.widget(&s.cx, ids!(toast_text)).text(),
            "请先勾选至少 1 个随行个人 Agent"
        );
        let set = |s: &mut Scene, count| {
            s.root
                .borrow_mut::<MeetingStageView>()
                .unwrap()
                .set_private_whisper(&mut s.cx, true, 0.5, count)
        };
        configure_companion(&mut s);
        set(&mut s, 0);
        assert!(!s.root.widget(&s.cx, ids!(whisper_banner)).visible());
        set(&mut s, 1);
        s.draw(1180., 720.);
        assert!(s.root.widget(&s.cx, ids!(whisper_banner)).visible());
        let chip = s
            .root
            .view(&s.cx, ids!(personal_chips))
            .borrow()
            .unwrap()
            .children[0]
            .1
            .clone();
        let actions = s.pointer_click(chip.area().rect(&s.cx).center());
        assert!(actions.iter().any(|a| matches!(
            a.downcast_ref::<MeetUiAction>(),
            Some(MeetUiAction::TogglePersonalAgent { active: false, .. })
        )));
        assert!(actions.iter().any(|a| matches!(
            a.downcast_ref::<MeetUiAction>(),
            Some(MeetUiAction::SetPrivateWhisper(false))
        )));
        assert!(!s.root.widget(&s.cx, ids!(whisper_banner)).visible());
        assert_eq!(s.root.widget(&s.cx, ids!(whisper_btn)).text(), "对内说");
        set(&mut s, 1);
        assert!(!s.root.widget(&s.cx, ids!(whisper_banner)).visible());
        assert!(emitted(&s.click(id!(whisper_btn))).is_none());
        assert!(s.root.widget(&s.cx, ids!(advisor_panel)).visible());
    });
}

#[test]
fn private_whisper_meter_and_dock_fit_phone_foldable_and_desktop() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        configure_companion(&mut s);
        s.draw(1180., 720.);
        assert!(matches!(
            emitted(&s.click(id!(whisper_btn))),
            Some(MeetUiAction::SetPrivateWhisper(true))
        ));
        assert!(!s.root.widget(&s.cx, ids!(whisper_banner)).visible());
        let set = |s: &mut Scene, active, level, count| {
            s.root
                .borrow_mut::<MeetingStageView>()
                .unwrap()
                .set_private_whisper(&mut s.cx, active, level, count)
        };
        set(&mut s, true, 0.45, 2);
        assert_eq!(s.root.widget(&s.cx, ids!(whisper_btn)).text(), "结束对内");
        assert!(s
            .root
            .widget(&s.cx, ids!(whisper_text))
            .text()
            .contains("仅您的 2 个个人 Agent 可听"));
        assert_eq!(s.off_state(id!(mute)), 1.);
        for w in [320., 375., 680., 720., 740., 760., 820., 899., 900., 1180.] {
            s.draw(w, 740.);
            let dock = s.rect(id!(dock));
            let banner = s.rect(id!(whisper_banner));
            assert!(
                dock.pos.x >= 11. && dock.pos.x + dock.size.x <= w - 11.,
                "{w} {dock:?}"
            );
            let mut right = dock.pos.x;
            for id in [
                id!(mute),
                id!(whisper_btn),
                id!(camera),
                id!(share),
                id!(record_btn),
                id!(hand),
            ] {
                let r = s.rect(id);
                assert!(
                    r.size.x >= 48.
                        && r.pos.x >= right
                        && r.pos.x + r.size.x <= dock.pos.x + dock.size.x,
                    "{w} {id} {r:?} {dock:?}"
                );
                right = r.pos.x + r.size.x;
            }
            for id in [
                id!(whisper_text),
                id!(whisper_meter),
                id!(finish_whisper_btn),
            ] {
                let r = s.rect(id);
                assert!(
                    r.pos.x >= banner.pos.x
                        && r.pos.x + r.size.x <= banner.pos.x + banner.size.x
                        && r.pos.y + r.size.y <= banner.pos.y + banner.size.y
                        && r.size.x > 0.,
                    "{w} {id} {r:?} {banner:?}"
                );
            }
        }
        for (input, expected) in [(0.45, 0.45), (-0.5, 0.), (1.4, 1.), (f32::NAN, 0.)] {
            set(&mut s, true, input, 1);
            let mut level = [-1.];
            s.root
                .view(&s.cx, ids!(whisper_meter))
                .borrow()
                .unwrap()
                .draw_bg
                .get_instance(&mut s.cx, id!(level), &mut level);
            assert_eq!(level[0], expected);
        }
        assert!(matches!(
            emitted(&s.click(id!(finish_whisper_btn))),
            Some(MeetUiAction::SetPrivateWhisper(false))
        ));
        assert!(matches!(
            emitted(&s.click(id!(whisper_btn))),
            Some(MeetUiAction::SetPrivateWhisper(false))
        ));
        set(&mut s, false, 0., 0);
        assert_eq!(s.root.widget(&s.cx, ids!(whisper_btn)).text(), "对内说");
        assert!(!s.root.widget(&s.cx, ids!(whisper_banner)).visible());
    });
}

#[test]
fn option_space_is_hold_only_and_releases_on_alt_space_or_focus_loss() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        s.draw(1180., 720.);
        let send = |s: &mut Scene, event: Event| {
            s.cx.capture_actions(|cx| s.root.handle_event(cx, &event, &mut Scope::empty()))
        };
        let down = |alt, is_repeat| {
            Event::KeyDown(KeyEvent {
                key_code: KeyCode::Space,
                modifiers: KeyModifiers {
                    alt,
                    ..Default::default()
                },
                is_repeat,
                ..Default::default()
            })
        };
        let up = |key_code| {
            Event::KeyUp(KeyEvent {
                key_code,
                ..Default::default()
            })
        };
        assert!(emitted(&send(&mut s, down(true, false))).is_none());
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_personal_agents(&mut s.cx, vec![companion(false)]);
        assert!(emitted(&send(&mut s, down(true, false))).is_none());
        assert!(s.root.widget(&s.cx, ids!(advisor_panel)).visible());
        configure_companion(&mut s);
        assert!(matches!(
            emitted(&send(&mut s, down(true, false))),
            Some(MeetUiAction::SetPrivateWhisper(true))
        ));
        let removed = s.cx.capture_actions(|cx| {
            s.root
                .borrow_mut::<MeetingStageView>()
                .unwrap()
                .set_personal_agents(cx, vec![companion(false)])
        });
        assert!(matches!(
            emitted(&removed),
            Some(MeetUiAction::SetPrivateWhisper(false))
        ));
        assert!(emitted(&send(&mut s, up(KeyCode::Space))).is_none());
        configure_companion(&mut s);
        s.draw(1180., 720.);
        assert!(s.root.widget(&s.cx, ids!(whisper_btn)).visible());
        assert!(emitted(&send(&mut s, down(false, false))).is_none());
        assert!(emitted(&send(&mut s, down(true, true))).is_none());
        for release in [
            up(KeyCode::Space),
            up(KeyCode::Alt),
            Event::WindowLostFocus(WindowId(1, 1)),
            Event::Pause,
        ] {
            assert!(matches!(
                emitted(&send(&mut s, down(true, false))),
                Some(MeetUiAction::SetPrivateWhisper(true))
            ));
            assert!(emitted(&send(&mut s, down(true, true))).is_none());
            assert!(matches!(
                emitted(&send(&mut s, release)),
                Some(MeetUiAction::SetPrivateWhisper(false))
            ));
            assert!(emitted(&send(&mut s, up(KeyCode::Space))).is_none());
        }
        s.click(id!(chat));
        s.draw(1180., 720.);
        let area = s.root.widget(&s.cx, ids!(draft)).area();
        s.cx.show_text_ime(area, dvec2(0., 0.));
        assert!(emitted(&send(&mut s, down(true, false))).is_none());
        s.cx.hide_text_ime();
    });
}

#[test]
fn board_cards_fit_aspect_and_center_each_row() {
    for (w, h) in [(1280., 760.), (1600., 700.), (320., 650.), (820., 1180.)] {
        let bounds = Rect {
            pos: dvec2(12., 17.),
            size: dvec2(w, h),
        };
        for gallery in [false, true] {
            for n in 2..=if gallery { 9 } else { 6 } {
                let cells: Vec<_> = (usize::from(!gallery)..n)
                    .map(|i| crate::board::position(bounds, n, i, gallery, false, false))
                    .collect();
                for cell in &cells {
                    assert!((cell.size.x / cell.size.y - 16. / 9.).abs() < 0.02);
                    assert!(cell.pos.x >= bounds.pos.x + 3.99 && cell.pos.y >= bounds.pos.y + 3.99);
                    assert!(
                        cell.pos.x + cell.size.x <= bounds.pos.x + w - 3.99
                            && cell.pos.y + cell.size.y <= bounds.pos.y + h - 3.99
                    );
                    let mut row = cells.iter().filter(|other| other.pos.y == cell.pos.y);
                    let first = row.next().unwrap();
                    let last = row.next_back().unwrap_or(first);
                    assert!(
                        ((first.pos.x + last.pos.x + last.size.x) / 2. - bounds.center().x).abs()
                            < 0.01
                    );
                }
            }
        }
    }
}

#[test]
fn source_grid_renders_preview_selects_quality_and_double_clicks() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            assert_eq!(
                stage.screen_share_quality_mode(),
                ScreenShareQualityMode::Auto
            );
            stage.set_screen_share_sources(
                &mut s.cx,
                vec![source("one", true), source("two", true)],
            );
        }
        assert!(emitted(&s.click(id!(share))).is_none());
        assert!(s
            .root
            .borrow::<MeetingStageView>()
            .unwrap()
            .is_source_picker_open());
        assert!(!s.root.widget(&s.cx, ids!(drawer)).visible());
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_screen_share_sources(
                &mut s.cx,
                vec![
                    source("one", true).with_thumbnail(
                        2,
                        1,
                        vec![255, 0, 0, 255, 0, 255, 0, 255].into(),
                    ),
                    source("two", true).with_thumbnail(1, 1, vec![1].into()),
                    source("three", true),
                    source("editor", false),
                ],
            );
        }
        for (w, cols) in [(320., 1), (600., 2), (1280., 3)] {
            s.draw(w, 760.);
            let panel = s.rect(id!(sources_panel));
            assert!((panel.center().x - w * 0.5).abs() < 1.);
            let cards = s
                .root
                .view(&s.cx, ids!(displays))
                .borrow()
                .unwrap()
                .children
                .clone();
            let first = cards[0].1.area().rect(&s.cx);
            assert_eq!(
                cards
                    .iter()
                    .filter(|(_, card)| card.area().rect(&s.cx).pos.y == first.pos.y)
                    .count(),
                cols,
                "{w} {:?}",
                cards
                    .iter()
                    .map(|(_, c)| c.area().rect(&s.cx))
                    .collect::<Vec<_>>()
            );
            let preview = cards[0].1.view(&s.cx, ids!(thumb));
            let rect = preview.area().rect(&s.cx);
            assert!(
                (rect.size.x / rect.size.y - 16. / 9.).abs() < 0.02,
                "{rect:?}"
            );
            let mut aspect = [0.];
            preview
                .borrow()
                .unwrap()
                .draw_bg
                .get_instance(&mut s.cx, id!(aspect), &mut aspect);
            assert_eq!(aspect[0], 2.);
            assert!(!cards[0].1.widget(&s.cx, ids!(display_icon)).visible());
            assert!(cards[1].1.widget(&s.cx, ids!(display_icon)).visible());
            for id in [
                id!(quality_auto),
                id!(quality_720p),
                id!(refresh_sources),
                id!(share_audio_toggle),
                id!(close_sources),
                id!(start_share),
            ] {
                let r = s.rect(id);
                assert!(
                    r.size.x > 0.
                        && r.pos.x >= panel.pos.x
                        && r.pos.x + r.size.x <= panel.pos.x + panel.size.x
                        && r.pos.y + r.size.y <= panel.pos.y + panel.size.y,
                    "{id} {r:?} {panel:?}"
                );
            }
        }
        assert!(matches!(
            emitted(&s.click(id!(refresh_sources))),
            Some(MeetUiAction::RefreshScreenShareSources)
        ));
        assert!(matches!(
            emitted(&s.click(id!(quality_2k))),
            Some(MeetUiAction::SetScreenShareQuality(
                ScreenShareQualityMode::Ultra2K
            ))
        ));
        assert!(emitted(&s.click(id!(start_share))).is_none());
        s.click(id!(close_sources));
        assert!(!s
            .root
            .borrow::<MeetingStageView>()
            .unwrap()
            .is_source_picker_open());
        s.click(id!(share));
        s.draw(1280., 760.);
        let cards = s
            .root
            .view(&s.cx, ids!(displays))
            .borrow()
            .unwrap()
            .children
            .clone();
        let first = cards[0].1.area().rect(&s.cx).center();
        let second = cards[1].1.area().rect(&s.cx).center();
        assert!(emitted(&s.pointer_click(first)).is_none());
        assert!(emitted(&s.pointer_click(second)).is_none());
        assert!(
            matches!(emitted(&s.pointer_click(second)),Some(MeetUiAction::StartScreenShareWithSource{source_id}) if source_id=="two")
        );
        s.draw(320., 760.);
        assert!(!s
            .root
            .borrow::<MeetingStageView>()
            .unwrap()
            .is_source_picker_open());
        assert!(s.rect(id!(stop_share_banner_btn)).pos.x + 84. <= 320.);
        for mode in [
            ScreenShareQualityMode::Fhd1080p60,
            ScreenShareQualityMode::Hd720p30,
            ScreenShareQualityMode::Auto,
            ScreenShareQualityMode::Ultra2K,
        ] {
            assert!(
                matches!(emitted(&s.click(id!(share_quality_btn))),Some(MeetUiAction::SetScreenShareQuality(m)) if *m==mode)
            );
        }
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_screen_share_quality(
                &mut s.cx,
                ScreenShareQualityMode::Auto,
                ScreenShareQualityTier::Hd720p30,
            );
        assert_eq!(
            s.root.widget(&s.cx, ids!(share_quality_btn)).text(),
            "自动 · 弱网 720p"
        );
    });
}

#[test]
fn source_previews_are_released_on_close_late_refresh_and_meeting_change() {
    use std::sync::Arc;
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let refresh = |s: &mut Scene| {
            let pixels: Arc<[u8]> = vec![1, 2, 3, 255].into();
            let weak = Arc::downgrade(&pixels);
            s.root
                .borrow_mut::<MeetingStageView>()
                .unwrap()
                .set_screen_share_sources(
                    &mut s.cx,
                    vec![
                        source("screen", true).with_thumbnail(1, 1, pixels),
                        source("app", false),
                    ],
                );
            weak
        };
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_meeting(&mut s.cx, meeting(MeetingStatus::Live, "12345678"));
        assert!(refresh(&mut s).upgrade().is_none());
        s.click(id!(share));
        let open = refresh(&mut s);
        s.draw(1180., 720.);
        assert!(open.upgrade().is_some());
        s.click(id!(close_sources));
        assert!(open.upgrade().is_none());
        assert!(refresh(&mut s).upgrade().is_none());
        s.click(id!(share));
        s.draw(1180., 720.);
        assert!(s
            .root
            .widget(&s.cx, ids!(displays))
            .widget(&s.cx, ids!(display_icon))
            .visible());
        let reopened = refresh(&mut s);
        assert!(reopened.upgrade().is_some());
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_meeting(&mut s.cx, meeting(MeetingStatus::Live, "23456789"));
        assert!(reopened.upgrade().is_none());
        assert!(!s
            .root
            .borrow::<MeetingStageView>()
            .unwrap()
            .is_source_picker_open());
        assert!(matches!(
            emitted(&s.click(id!(share))),
            Some(MeetUiAction::SetScreenSharing(true))
        ));
    });
}

#[test]
fn tiny_board_bounds_contain_every_card() {
    for (w, h) in [(1000., 12.), (12., 1000.), (1., 1.), (0., 0.), (0., 3.)] {
        let bounds = Rect {
            pos: dvec2(4., 7.),
            size: dvec2(w, h),
        };
        for gallery in [true, false] {
            for n in 1..=9 {
                for i in 0..n {
                    let cell = crate::board::position(bounds, n, i, gallery, false, false);
                    assert!(cell.pos.x >= bounds.pos.x && cell.pos.y >= bounds.pos.y);
                    assert!(cell.size.x >= 0. && cell.size.y >= 0.);
                    assert!(
                        cell.pos.x + cell.size.x <= bounds.pos.x + w + 1e-9
                            && cell.pos.y + cell.size.y <= bounds.pos.y + h + 1e-9,
                        "{cell:?} {bounds:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn remembered_pin_follows_only_the_typed_meeting() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* JoinMeetingDialogView{}}));
        s.draw(400., 520.);
        let code = MeetingCode::from_prefix8("89114293").unwrap();
        let other = MeetingCode::from_prefix8("12345678").unwrap();
        let pin = s.root.widget(&s.cx, ids!(passcode));
        s.enter_text(id!(code), "891");
        assert_eq!(
            s.root
                .borrow::<JoinMeetingDialogView>()
                .unwrap()
                .typed_meeting_code(&s.cx),
            None
        );
        s.enter_text(id!(code), code.digits());
        {
            let mut dialog = s.root.borrow_mut::<JoinMeetingDialogView>().unwrap();
            assert_eq!(dialog.typed_meeting_code(&s.cx).as_ref(), Some(&code));
            dialog.set_remembered_passcode(&mut s.cx, &other, "777777");
            dialog.set_remembered_passcode(&mut s.cx, &code, "");
            assert!(pin.text().is_empty());
            dialog.set_remembered_passcode(&mut s.cx, &code, "001234");
            assert_eq!(pin.text(), "001234");
        }
        s.enter_text(id!(code), &code.formatted());
        assert_eq!(pin.text(), "001234");
        s.enter_text(id!(code), other.digits());
        assert!(pin.text().is_empty());
        s.enter_text(id!(passcode), "543210");
        s.root
            .borrow_mut::<JoinMeetingDialogView>()
            .unwrap()
            .set_remembered_passcode(&mut s.cx, &other, "012345");
        assert_eq!(pin.text(), "543210");
    });
}

#[test]
fn integrated_header_icons_and_drag_regions() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            let mut info = meeting(MeetingStatus::Live, "12345678");
            info.title = "Hagency 全六端原生视频会议测试 ".repeat(10);
            stage.set_meeting(&mut s.cx, info);
            stage.set_security(&mut s.cx, MeetingSecurity::Tls);
            stage.set_integrated_titlebar(&mut s.cx, true, 70., 0.);
        }
        for w in [320., 375., 680., 740., 760., 820., 1120., 1180.] {
            s.draw(w, 800.);
            let header = s.rect(id!(header));
            let mode = s.rect(id!(mode));
            let mini = s.rect(id!(mini));
            let copy = s.rect(id!(copy));
            let title = s.rect(id!(subject));
            assert_eq!(s.radius(id!(header)), 0.);
            assert_eq!(header.pos, dvec2(0., 0.));
            assert_eq!(header.size.x, w);
            assert!(title.pos.x >= 70., "{w} {title:?}");
            assert!(
                copy.pos.x + copy.size.x <= w && s.rect(id!(code_pill)).pos.x >= 0.,
                "{w} {copy:?}"
            );
            assert!(title.pos.x + title.size.x <= w, "{w} {title:?}");
            assert_eq!(mode.size, dvec2(32., 28.));
            assert_eq!(s.root.widget(&s.cx, ids!(mini)).visible(), w >= 600.);
            if w >= 600. {
                assert_eq!(mini.size, mode.size);
                assert!(
                    mode.pos.x + mode.size.x <= mini.pos.x && mini.pos.x + mini.size.x <= w,
                    "{w}: {mode:?} {mini:?}"
                );
            }
            assert!(
                copy.pos.x + copy.size.x <= mode.pos.x || mode.pos.y + mode.size.y <= copy.pos.y,
                "{w}: {copy:?} {mode:?}"
            );
            if w >= 760. {
                assert_eq!(header.size.y, 44.);
                assert!(title.pos.x + title.size.x <= s.rect(id!(code_pill)).pos.x);
            }
            let body = s.rect(id!(center));
            assert_eq!(body.pos, dvec2(12., header.size.y + 10.));
            assert_eq!(body.size.x, w - 24.);
            let footer = s.rect(id!(footer));
            assert_eq!(footer.pos.y + footer.size.y, 788.);
            let stage = s.root.borrow::<MeetingStageView>().unwrap();
            let hit = |pos| stage.is_header_drag_point(&s.cx, pos);
            assert_eq!(hit(dvec2(w - 2., 2.)), Some(true));
            assert_eq!(hit(dvec2(20., header.size.y + 1.)), None);
            for id in [id!(subject), id!(shield), id!(code_pill), id!(time_pill)] {
                assert_eq!(hit(s.rect(id).center()), Some(true), "{w}: {id}");
            }
            for id in [
                id!(copy),
                id!(net_pill),
                id!(mode),
                id!(mini),
                id!(route),
                id!(flip),
            ] {
                if s.root.widget(&s.cx, &[id]).visible() {
                    assert_eq!(hit(s.rect(id).center()), Some(false), "{w}: {id}");
                }
            }
        }
        for id in [id!(mode), id!(mini)] {
            assert!(s.root.widget(&s.cx, &[id]).text().is_empty());
        }
        assert_eq!(s.button_icon(id!(mini)), "picture-in-picture-2.svg");
        assert_eq!(s.button_icon(id!(mode)), "layout-spotlight.svg");
        for icon in ["layout-grid.svg", "layout-spotlight.svg"] {
            s.click(id!(mode));
            s.draw(1120., 720.);
            assert_eq!(s.button_icon(id!(mode)), icon);
        }
        s.click(id!(net_pill));
        s.draw(1120., 720.);
        assert_eq!(s.rect(id!(net_popover)).pos.y, 50.);
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_integrated_titlebar(&mut s.cx, true, 70., 110.);
            stage.set_recording_state(&mut s.cx, false, true, Some("Alice"));
            stage.set_supports_camera_flip(&mut s.cx, true);
        }
        s.draw(1120., 720.);
        let mini = s.rect(id!(mini));
        assert!(mini.pos.x + mini.size.x <= 1120. - 110.);
        assert_eq!(
            s.root
                .borrow::<MeetingStageView>()
                .unwrap()
                .is_header_drag_point(&s.cx, s.rect(id!(rec_pill)).center()),
            Some(true)
        );
        assert_eq!(
            s.root
                .borrow::<MeetingStageView>()
                .unwrap()
                .is_header_drag_point(&s.cx, s.rect(id!(flip)).center()),
            Some(false)
        );
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_integrated_titlebar(&mut s.cx, false, 0., 0.);
        s.draw(1120., 720.);
        assert_eq!(s.rect(id!(header)).pos, dvec2(12., 12.));
        assert_eq!(s.radius(id!(header)), 5.);
        let point = s.rect(id!(header)).center();
        s.root
            .widget(&s.cx, ids!(header))
            .set_visible(&mut s.cx, false);
        assert_eq!(
            s.root
                .borrow::<MeetingStageView>()
                .unwrap()
                .is_header_drag_point(&s.cx, point),
            None
        );
    });
}

#[test]
fn pip_uses_one_rounded_surface_even_during_takeover() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingMiniPipView{}}));
        {
            let mut pip = s.root.borrow_mut::<MeetingMiniPipView>().unwrap();
            assert!(!pip.show_bg);
            pip.set_controls_hovered(&mut s.cx, true);
            pip.set_screen_sharing(&mut s.cx, true);
            pip.set_screen_share_request(&mut s.cx, Some(("abc".into(), "Bob".into())));
        }
        s.draw(320., 180.);
        let mut corner = [-1.];
        s.root
            .view(&s.cx, ids!(speaker))
            .borrow()
            .unwrap()
            .draw_bg
            .get_instance(&mut s.cx, id!(corner), &mut corner);
        assert_eq!(corner[0], 11.);
        assert_eq!(s.radius(id!(takeover)), corner[0]);
        let overlay = s.rect(id!(takeover));
        assert_eq!(overlay.pos, dvec2(1.5, 1.5));
        assert_eq!(overlay.size, dvec2(317., 177.));
        assert_eq!(s.radius(id!(pip_share_bar)), 14.);
        assert_eq!(s.rect(id!(pip_share_bar)).pos.y, 8.);
        assert_eq!(s.radius(id!(hover_dock)), 22.);
    });
}

impl Scene {
    fn header_drag(&self, point: Vec2d) -> Option<bool> {
        self.root
            .borrow::<MeetingStageView>()
            .unwrap()
            .is_header_drag_point(&self.cx, point)
    }
}

#[test]
fn header_drag_ignores_undrawn_hidden_and_empty_headers() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        assert_eq!(s.header_drag(dvec2(0., 0.)), None);
        s.draw(1120., 720.);
        let header = s.root.widget(&s.cx, ids!(header));
        let point = s.rect(id!(subject)).center();
        for parent in [
            s.root.clone(),
            s.root.widget(&s.cx, ids!(stage_content)),
            header.clone(),
        ] {
            assert_eq!(s.header_drag(point), Some(true));
            parent.set_visible(&mut s.cx, false);
            assert_eq!(s.header_drag(point), None);
            parent.set_visible(&mut s.cx, true);
        }
        let rect = header.area().rect(&s.cx);
        for size in [dvec2(0., rect.size.y), dvec2(rect.size.x, 0.)] {
            header.area().set_rect(
                &mut s.cx,
                &Rect {
                    pos: rect.pos,
                    size,
                },
            );
            assert_eq!(s.header_drag(rect.pos), None);
        }
    });
}

#[test]
fn header_drag_yields_to_source_picker_and_takeover_until_dismissed() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        {
            let mut stage = s.root.borrow_mut::<MeetingStageView>().unwrap();
            stage.set_integrated_titlebar(&mut s.cx, true, 70., 0.);
            stage.set_screen_share_sources(
                &mut s.cx,
                vec![source("desktop", true), source("editor", false)],
            );
        }
        s.draw(680., 600.);
        let bare = dvec2(675., 5.);
        assert_eq!(s.header_drag(bare), Some(true));
        s.click(id!(share));
        assert_eq!(s.header_drag(bare), Some(false));
        s.draw(680., 600.);
        let refresh = s.rect(id!(refresh_sources)).center();
        let close = s.rect(id!(close_sources)).center();
        for point in [refresh, close] {
            assert!(s.rect(id!(header)).contains(point));
            assert_eq!(s.header_drag(point), Some(false));
        }
        assert_eq!(s.header_drag(s.rect(id!(start_share)).center()), None);
        assert!(matches!(
            emitted(&s.pointer_click(refresh)),
            Some(MeetUiAction::RefreshScreenShareSources)
        ));
        s.pointer_click(close);
        assert_eq!(s.header_drag(bare), Some(true));
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_screen_share_request(&mut s.cx, Some(("request".into(), "Bob".into())));
        assert_eq!(s.header_drag(bare), Some(false));
        s.draw(680., 600.);
        assert_eq!(s.header_drag(bare), Some(false));
        assert!(matches!(
            emitted(&s.pointer_click(s.rect(id!(reject)).center())),
            Some(MeetUiAction::RespondScreenShareTakeover {
                approved: false,
                ..
            })
        ));
        assert_eq!(s.header_drag(bare), Some(true));
    });
}

#[test]
fn header_drag_only_yields_to_the_network_popover_where_it_overlaps() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        s.draw(1120., 720.);
        s.click(id!(net_pill));
        s.draw(1120., 720.);
        let title = s.rect(id!(subject));
        assert_eq!(s.header_drag(title.center()), Some(true));
        // Simulate a host repositioning the floating details over the title.
        s.root
            .widget(&s.cx, ids!(net_popover))
            .area()
            .set_rect(&mut s.cx, &title);
        assert_eq!(s.header_drag(title.center()), Some(false));
        assert_eq!(
            s.header_drag(s.rect(id!(header)).pos + dvec2(2., 2.)),
            Some(true)
        );
        s.click(id!(net_close));
        assert_eq!(s.header_drag(title.center()), Some(true));
    });
}

impl Scene {
    fn assert_video(&mut self, id: LiveId, texture: Option<&Texture>, aspect: f32, share: bool) {
        self.draw(1120., 720.);
        let view = self.root.view(&self.cx, &[id]);
        let tile = view.borrow().unwrap();
        let slot = tile.draw_bg.texture_slots[0].as_ref();
        assert_eq!(
            slot.map(Texture::texture_id),
            texture.map(Texture::texture_id)
        );
        assert_eq!(
            tile.widget(&self.cx, ids!(avatar)).visible(),
            texture.is_none()
        );
        for (field, expected) in [(id!(aspect), aspect), (id!(is_share), f32::from(share))] {
            let mut value = [-1.];
            tile.draw_bg.get_instance(&mut self.cx, field, &mut value);
            assert_eq!(value[0], expected);
        }
    }
}

#[test]
fn lobby_external_video_binds_clears_and_switches_to_cpu() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* PreJoinLobbyView{}}));
        let lobby = s.root.as_pre_join_lobby_view();
        let video = Texture::new_with_format(&mut s.cx, TextureFormat::VideoExternal);
        let external = || Some((video.clone(), 1920, 1080));
        lobby.set_local_external_video(&mut s.cx, external());
        s.assert_video(id!(preview), Some(&video), 16. / 9., false);
        lobby.set_local_external_video(&mut s.cx, None);
        s.assert_video(id!(preview), None, 0., false);
        lobby.set_local_external_video(&mut s.cx, external());
        lobby
            .borrow_mut()
            .unwrap()
            .set_devices_enabled(&mut s.cx, true, false);
        lobby.set_local_external_video(&mut s.cx, external());
        s.assert_video(id!(preview), None, 0., false);
        lobby
            .borrow_mut()
            .unwrap()
            .set_devices_enabled(&mut s.cx, true, true);
        lobby.set_local_external_video(&mut s.cx, external());
        lobby
            .borrow_mut()
            .unwrap()
            .set_frame(&mut s.cx, &frame())
            .unwrap();
        s.draw(1120., 720.);
        let preview = s.root.view(&s.cx, ids!(preview));
        let cpu = preview.borrow().unwrap().draw_bg.texture_slots[0]
            .clone()
            .unwrap();
        assert_ne!(cpu.texture_id(), video.texture_id());
        assert!(video.get_format(&mut s.cx).is_video_external());
        s.assert_video(id!(preview), Some(&cpu), 1., false);
        lobby.set_local_external_video(&mut s.cx, Some((video, 0, 1)));
        s.assert_video(id!(preview), None, 0., false);
    });
}

#[test]
fn stage_external_video_clears_on_mute_leave_and_replacement() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let stage = s.root.as_meeting_stage_view();
        let video = Texture::new_with_format(&mut s.cx, TextureFormat::VideoExternal);
        let external = || Some((video.clone(), 640, 480));
        let camera = |cx: &mut Cx, muted| {
            stage.borrow_mut().unwrap().set_participants(
                cx,
                vec![ParticipantSummary {
                    video_muted: muted,
                    ..peer(1)
                }],
            )
        };
        camera(&mut s.cx, false);
        stage.set_external_video_frame(&mut s.cx, "1", external());
        s.assert_video(id!(main_tile), Some(&video), 4. / 3., false);
        camera(&mut s.cx, true);
        s.assert_video(id!(main_tile), None, 0., false);
        camera(&mut s.cx, false);
        s.assert_video(id!(main_tile), None, 0., false);
        stage.set_external_video_frame(&mut s.cx, "1", external());
        stage
            .borrow_mut()
            .unwrap()
            .set_participants(&mut s.cx, vec![]);
        s.draw(1120., 720.);
        assert!(s
            .root
            .view(&s.cx, ids!(main_tile))
            .borrow()
            .unwrap()
            .draw_bg
            .texture_slots[0]
            .is_none());
        camera(&mut s.cx, false);
        s.assert_video(id!(main_tile), None, 0., false);
        stage.set_external_video_frame(&mut s.cx, "1", external());
        stage.set_external_video_frame(&mut s.cx, "1", Some((video, 640, 0)));
        s.assert_video(id!(main_tile), None, 0., false);
    });
}

#[test]
fn stage_external_video_routes_local_and_remote_screen_independently() {
    on_test_cx(|| {
        let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
        let stage = s.root.as_meeting_stage_view();
        let camera = Texture::new_with_format(&mut s.cx, TextureFormat::VideoExternal);
        let screen = Texture::new_with_format(&mut s.cx, TextureFormat::VideoExternal);
        stage.borrow_mut().unwrap().set_local_peer(&mut s.cx, "1");
        stage
            .borrow_mut()
            .unwrap()
            .set_participants(&mut s.cx, vec![peer(1), peer(2)]);
        stage.set_external_video_frame(&mut s.cx, "local", Some((camera.clone(), 480, 640)));
        s.assert_video(id!(main_tile), Some(&camera), 0.75, false);
        stage.set_external_video_frame(
            &mut s.cx,
            "local-screen",
            Some((screen.clone(), 2560, 1600)),
        );
        s.assert_video(id!(main_tile), Some(&screen), 1.6, true);
        stage.clear_video_frame(&mut s.cx, "local-screen");
        s.assert_video(id!(main_tile), Some(&camera), 0.75, false);
        stage.borrow_mut().unwrap().set_participants(
            &mut s.cx,
            vec![
                peer(1),
                ParticipantSummary {
                    screen_sharing: true,
                    ..peer(2)
                },
            ],
        );
        stage.set_external_video_frame(&mut s.cx, "2-screen", Some((screen.clone(), 1280, 720)));
        s.assert_video(id!(main_tile), Some(&screen), 16. / 9., true);
        stage.set_external_video_frame(&mut s.cx, "2-screen", None);
        s.assert_video(id!(main_tile), None, 0., true);
        stage
            .borrow_mut()
            .unwrap()
            .set_participants(&mut s.cx, vec![peer(1)]);
        s.assert_video(id!(main_tile), Some(&camera), 0.75, false);
        stage
            .borrow_mut()
            .unwrap()
            .set_media(&mut s.cx, false, false, false);
        stage.set_external_video_frame(&mut s.cx, "local", Some((camera, 480, 640)));
        s.assert_video(id!(main_tile), None, 0., false);
    });
}

#[test]
fn share_zoom_respects_letterbox_and_rotated_pan_bounds() {
    use crate::video::Zoom;
    let portrait = Rect {
        pos: dvec2(6., 72.),
        size: dvec2(366., 460.),
    };
    let aspect = 16. / 9.;
    let mut zoom = Zoom::default();
    zoom.change(
        portrait,
        aspect,
        true,
        false,
        portrait.pos,
        1.5,
        dvec2(0., 10000.),
    );
    assert_eq!(zoom.offset.y, 0.);
    for sign in [1., -1.] {
        let corner = portrait.center() + portrait.size * (0.5 * sign);
        zoom.change(
            portrait,
            aspect,
            true,
            false,
            corner,
            20.,
            dvec2(sign, sign) * 10000.,
        );
        assert_eq!(zoom.scale, 4.);
        let fit_y = portrait.size.y * aspect / portrait.size.x;
        for (offset, size, fit) in [
            (zoom.offset.x, portrait.size.x, 1.),
            (zoom.offset.y, portrait.size.y, fit_y),
        ] {
            let uv = |p: f64| (p - 0.5 - offset / size) * fit / zoom.scale + 0.5;
            assert!(uv(0.) >= -1e-9 && uv(1.) <= 1. + 1e-9);
            assert!((uv(0.5) - 0.5).abs() < 0.5);
        }
    }
    let glass = Rect {
        pos: Vec2d::default(),
        size: dvec2(390., 844.),
    };
    zoom.clamp_to(glass, aspect, true, true);
    zoom.change(
        glass,
        aspect,
        true,
        true,
        glass.center(),
        0.1,
        Vec2d::default(),
    );
    assert_eq!(zoom.scale, 1.);
    assert_eq!(zoom.offset, Vec2d::default());
    let drag = dvec2(26., -17.);
    zoom.change(glass, aspect, true, true, glass.center(), 2., drag);
    assert_eq!(zoom.offset, drag);
    zoom.change(
        glass,
        aspect,
        true,
        true,
        glass.center(),
        10.,
        dvec2(10000., -10000.),
    );
    assert_eq!(zoom.scale, 4.);
    assert_eq!(zoom.offset.x, 585.);
    assert!((zoom.offset.y + (4. * aspect * 390. - 844.) / 2.).abs() < 1e-8);
    zoom.clamp_to(portrait, aspect, true, false);
    assert!(zoom.offset.y.abs() < portrait.size.y / 2.);
    zoom.change(glass, 0., true, true, glass.center(), 2., drag);
    assert_eq!(zoom.scale, 1.);
    assert_eq!(zoom.offset, Vec2d::default());
}

fn presentation_scene() -> Scene {
    let mut s = Scene::new(|vm| script_eval!(vm,{use mod.widgets.* MeetingStageView{}}));
    let mut presenter = peer(1);
    presenter.screen_sharing = true;
    let texture = Texture::new_with_format(&mut s.cx, TextureFormat::VideoExternal);
    {
        let mut v = s.root.borrow_mut::<MeetingStageView>().unwrap();
        let mut info = meeting(MeetingStatus::Live, "12345678");
        info.title = "超长会议标题测试".repeat(10);
        v.set_meeting(&mut s.cx, info);
        v.set_security(&mut s.cx, MeetingSecurity::Tls);
        v.set_supports_camera_flip(&mut s.cx, true);
        v.set_participants(&mut s.cx, vec![presenter, peer(2)]);
        v.set_external_video_frame(&mut s.cx, "1-screen", Some((texture, 1920, 1080)));
    }
    s
}

#[test]
fn landscape_presentation_rotates_only_on_portrait_glass_and_exits_on_stop() {
    on_test_cx(|| {
        let mut s = presentation_scene();
        s.cx.display_context.safe_area_insets.bottom = 34.;
        s.cx.display_context.safe_area_insets.right = 18.;
        s.draw(390., 844.);
        let button = s.root.widget(&s.cx, ids!(landscape_btn));
        assert_eq!(button.text(), "横屏全屏");
        assert!(matches!(
            emitted(&s.pointer_click(s.rect(id!(landscape_btn)).center())),
            Some(MeetUiAction::SetLandscapeFullscreen(true))
        ));
        for (w, h, rotated) in [
            (390., 844., true),
            (844., 390., false),
            (1280., 800., false),
        ] {
            s.draw(w, h);
            assert!(s
                .root
                .borrow::<MeetingStageView>()
                .unwrap()
                .is_landscape_fullscreen());
            let board = s.root.widget(&s.cx, ids!(board));
            let board = board.borrow::<crate::board::MeetBoard>().unwrap();
            assert_eq!(board.rotate_90, rotated);
            assert!(board.immersive);
            assert_eq!(board.main_aspect, 16. / 9.);
            let main = s.rect(id!(main_tile));
            assert_eq!(main.pos, Vec2d::default());
            assert_eq!(main.size, dvec2(w, h));
            let tile = s.root.view(&s.cx, ids!(main_tile));
            let tile = tile.borrow().unwrap();
            for (field, expected) in [(id!(rotate_90), f32::from(rotated)), (id!(corner), 0.)] {
                let mut value = [-1.];
                tile.draw_bg.get_instance(&mut s.cx, field, &mut value);
                assert_eq!(value[0], expected);
            }
            for id in [
                id!(header),
                id!(footer),
                id!(dock),
                id!(share_banner),
                id!(pager),
                id!(drawer),
                id!(tile_1),
                id!(caption),
                id!(agent_corner),
            ] {
                assert!(!s.root.widget(&s.cx, &[id]).visible(), "{id}");
            }
            let exit = s.rect(id!(landscape_btn));
            assert!(
                exit.pos.x + exit.size.x <= w - 18. && exit.pos.y + exit.size.y <= h - 34.,
                "{exit:?}"
            );
        }
        assert_eq!(button.text(), "退出全屏");
        assert!(matches!(
            emitted(&s.pointer_click(s.rect(id!(immersive_mic_btn)).center())),
            Some(MeetUiAction::SetMicrophone(true))
        ));
        let actions = s.cx.capture_actions(|cx| {
            s.root.handle_event(
                cx,
                &Event::KeyDown(KeyEvent {
                    key_code: KeyCode::Escape,
                    ..Default::default()
                }),
                &mut Scope::empty(),
            );
        });
        assert!(matches!(
            emitted(&actions),
            Some(MeetUiAction::SetLandscapeFullscreen(false))
        ));
        s.draw(390., 844.);
        assert!(s.root.widget(&s.cx, ids!(header)).visible());
        s.click(id!(landscape_btn));
        let actions = s.cx.capture_actions(|cx| {
            s.root
                .borrow_mut::<MeetingStageView>()
                .unwrap()
                .set_participants(cx, vec![peer(1), peer(2)]);
        });
        assert!(matches!(
            emitted(&actions),
            Some(MeetUiAction::SetLandscapeFullscreen(false))
        ));
        s.draw(390., 844.);
        assert!(!s
            .root
            .borrow::<MeetingStageView>()
            .unwrap()
            .is_landscape_fullscreen());
        assert!(!s.root.widget(&s.cx, ids!(stage_hud)).visible());
        assert!(s.root.widget(&s.cx, ids!(dock)).visible());
    });
}

#[test]
fn phone_stage_chrome_fits_both_orientations() {
    on_test_cx(|| {
        let mut s = presentation_scene();
        configure_companion(&mut s);
        s.root
            .borrow_mut::<MeetingStageView>()
            .unwrap()
            .set_recording_state(&mut s.cx, false, true, Some("Alice"));
        for (w, h) in [
            (390., 844.),
            (320., 700.),
            (844., 390.),
            (667., 375.),
            (560., 360.),
        ] {
            s.draw(w, h);
            let header = s.rect(id!(header));
            let dock = s.rect(id!(dock));
            let main = s.rect(id!(main_tile));
            let tools = s.rect(id!(tools));
            let title = s.rect(id!(title_group));
            let meta = s.rect(id!(metadata));
            assert_eq!(header.pos, dvec2(6., 6.));
            assert!(!s.root.widget(&s.cx, ids!(mini)).visible());
            let recording = s.rect(id!(rec_pill));
            assert!(
                recording.pos.x + recording.size.x <= tools.pos.x,
                "{w} {recording:?} {tools:?}"
            );
            assert!(
                title.pos.x + title.size.x <= tools.pos.x,
                "{w} {title:?} {tools:?}"
            );
            assert!(
                tools.pos.x + tools.size.x <= w - 6. && meta.pos.x + meta.size.x <= w - 6.,
                "{w} {meta:?} {tools:?}"
            );
            assert!(
                header.pos.y + header.size.y <= main.pos.y
                    && main.pos.y + main.size.y <= dock.pos.y
            );
            assert!(
                dock.pos.x >= 6. && dock.pos.x + dock.size.x <= w - 6.,
                "{w} {dock:?}"
            );
            if w < h {
                assert_eq!(header.size.y, 72.);
                assert!(
                    tools.pos.y + tools.size.y <= meta.pos.y,
                    "{tools:?} {meta:?}"
                );
                assert_eq!(dock.size.y, 98.);
                let strip = s.rect(id!(tile_1));
                assert!(strip.pos.y >= main.pos.y + main.size.y && strip.size.y <= 56.);
                assert!(s.rect(id!(media)).pos.y + 42. <= s.rect(id!(session)).pos.y);
            } else {
                assert_eq!(header.size.y, 40.);
                assert_eq!(dock.size.y, 54.);
                assert!(
                    title.pos.x + title.size.x <= meta.pos.x
                        && meta.pos.x + meta.size.x <= tools.pos.x,
                    "{w} {title:?} {meta:?} {tools:?}"
                );
                assert!(!s.root.widget(&s.cx, ids!(tile_1)).visible());
                assert_eq!(s.rect(id!(media)).pos.y, s.rect(id!(session)).pos.y);
            }
            let hud = s.rect(id!(landscape_btn));
            let caption = s.rect(id!(main_tile.identity));
            assert!(
                main.contains(hud.center()) && caption.pos.x + caption.size.x <= hud.pos.x,
                "{w} {main:?} {caption:?} {hud:?}"
            );
        }
    });
}
