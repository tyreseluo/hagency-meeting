#![cfg(feature = "makepad-ui")]
use hagency_remote_desktop::{
    AgentTelemetryEvent, BrakeDecision, MobilePointerMode, RemoteControlMode as Mode,
    RemoteCopilotUiAction as Action, RemoteDesktopCopilotView, RemoteInputEvent as Input,
    RiskCategory,
};
use makepad_widgets::{
    makepad_draw::cx_draw::CxDraw,
    test_cx::{checkout_test_cx, on_test_cx},
    *,
};

fn register(vm: &mut ScriptVm) {
    makepad_widgets::script_mod(vm);
    vm.capture_errors();
    hagency_remote_desktop::script_mod(vm);
    assert!(vm.take_errors().is_empty());
}
fn click(cx: &mut Cx, root: &WidgetRef, id: LiveId) -> Option<Action> {
    click_all(cx, root, id).into_iter().next()
}
fn click_all(cx: &mut Cx, root: &WidgetRef, id: LiveId) -> Vec<Action> {
    let uid = root.button(cx, &[id]).widget_uid();
    let actions = cx.capture_actions(|cx| {
        cx.widget_action(uid, ButtonAction::Clicked(KeyModifiers::default()))
    });
    let emitted = cx
        .capture_actions(|cx| root.handle_event(cx, &Event::Actions(actions), &mut Scope::empty()));
    emitted
        .iter()
        .filter_map(|a| a.downcast_ref::<Action>().cloned())
        .collect()
}
fn draw(cx: &mut Cx, root: &WidgetRef) {
    draw_size(cx, root, 820., 560.);
}
fn draw_size(cx: &mut Cx, root: &WidgetRef, w: f64, h: f64) {
    let pass = DrawPass::new(cx);
    let mut list = DrawList2d::new(cx);
    let size = dvec2(w, h);
    pass.set_size(cx, size);
    let event = DrawEvent::default();
    let mut draw = CxDraw::new(cx, &event);
    let mut cx = Cx2d::new(&mut draw);
    cx.begin_pass(&pass, None);
    list.begin_always(&mut cx);
    cx.begin_root_turtle(size, Layout::flow_down());
    root.draw_all(&mut cx, &mut Scope::empty());
    cx.end_pass_sized_turtle();
    list.end(&mut cx);
    cx.end_pass(&pass);
    assert!(makepad_platform::shader_error::take().is_none());
}

#[test]
fn copilot_actions_and_overlay() {
    on_test_cx(|| {
        let mut cx = checkout_test_cx(register);
        let root = cx.with_vm(|vm| {
            vm.capture_errors();
            let v = script_eval!(vm,{use mod.widgets.* RemoteDesktopCopilotView{}});
            let root = WidgetRef::script_from_value(vm, v);
            let errors = vm.take_errors();
            assert!(errors.is_empty(), "{errors:?}");
            root
        });
        draw(&mut cx, &root);
        assert_eq!(
            click(&mut cx, &root, id!(human)),
            Some(Action::RequestMode(Mode::HumanRemote))
        );
        assert_eq!(
            click(&mut cx, &root, id!(agent)),
            Some(Action::RequestMode(Mode::FreefallAutopilot))
        );
        root.widget(&cx, ids!(goal))
            .set_text(&mut cx, "点击 0.6 0.4");
        for (id, dry_run) in [(id!(preview), true), (id!(run_agent), false)] {
            assert_eq!(
                click(&mut cx, &root, id),
                Some(Action::Start {
                    goal: "点击 0.6 0.4".into(),
                    dry_run
                })
            );
        }
        for (id, decision) in [
            (id!(approve), BrakeDecision::ApproveOnce),
            (id!(abort), BrakeDecision::Abort),
            (id!(takeover), BrakeDecision::HumanTakeover),
        ] {
            root.borrow_mut::<RemoteDesktopCopilotView>()
                .unwrap()
                .telemetry(
                    &mut cx,
                    &AgentTelemetryEvent::BrakeTriggered {
                        approval_id: "a".into(),
                        action_summary: "支付".into(),
                        risk_category: RiskCategory::PaymentOrFinancial,
                        risk_reason: "确认".into(),
                        target_norm: Some((0.6, 0.4)),
                    },
                );
            draw(&mut cx, &root);
            let stage = root.widget(&cx, ids!(stage)).area().rect(&cx);
            let mark = root.widget(&cx, ids!(marker)).area().rect(&cx);
            assert!(stage.size.x > 500. && mark.size.x == 18.);
            assert!((mark.pos.x + 9. - stage.pos.x - stage.size.x * 0.6).abs() < 2.);
            assert_eq!(click(&mut cx, &root, id!(run_agent)), None);
            assert_eq!(
                click(&mut cx, &root, id),
                Some(Action::Decide {
                    approval_id: "a".into(),
                    decision
                })
            );
            assert_eq!(click(&mut cx, &root, id!(approve)), None);
        }
        root.borrow_mut::<RemoteDesktopCopilotView>()
            .unwrap()
            .set_mode(&mut cx, Mode::HumanRemote, true);
        assert_eq!(
            click(&mut cx, &root, id!(resume)),
            Some(Action::ResumeAutopilot)
        );
        assert_eq!(
            click(&mut cx, &root, id!(stop)),
            Some(Action::EmergencyStop)
        );
    });
}

fn panel(cx: &mut Cx) -> WidgetRef {
    cx.with_vm(|vm| {
        let v = script_eval!(vm,{use mod.widgets.* RemoteDesktopCopilotView{}});
        WidgetRef::script_from_value(vm, v)
    })
}
fn bounds(cx: &Cx, root: &WidgetRef, id: LiveId) -> Rect {
    root.widget(cx, &[id]).area().rect(cx)
}

#[test]
fn responsive_controls_and_sheet() {
    on_test_cx(|| {
        let mut cx = checkout_test_cx(register);
        let root = panel(&mut cx);
        root.borrow_mut::<RemoteDesktopCopilotView>()
            .unwrap()
            .set_viewport_width(&mut cx, 720.);
        assert!(!root
            .borrow::<RemoteDesktopCopilotView>()
            .unwrap()
            .is_mobile_layout());
        for (w, h) in [
            (320., 568.),
            (375., 812.),
            (667., 320.),
            (720., 580.),
            (1280., 720.),
        ] {
            root.borrow_mut::<RemoteDesktopCopilotView>()
                .unwrap()
                .set_mode(&mut cx, Mode::FreefallAutopilot, false);
            draw_size(&mut cx, &root, w, h);
            let mobile = w < 720.;
            assert_eq!(
                root.borrow::<RemoteDesktopCopilotView>()
                    .unwrap()
                    .is_mobile_layout(),
                mobile
            );
            if !mobile {
                assert!(bounds(&cx, &root, id!(stop)).size.x > 150.);
                continue;
            }
            for id in [
                id!(mobile_watch),
                id!(mobile_human),
                id!(mobile_agent),
                id!(toggle_sheet),
                id!(mobile_stop),
                id!(prompt_error),
                id!(prompt_test),
                id!(prompt_tidy),
                id!(sheet_stop),
            ] {
                let r = bounds(&cx, &root, id);
                assert!(
                    r.size.y >= 36.
                        && r.pos.x >= 0.
                        && r.pos.x + r.size.x <= w
                        && r.pos.y + r.size.y <= h,
                    "{id:?} {w}: {r:?}"
                );
            }
            click(&mut cx, &root, id!(prompt_test));
            assert_eq!(root.widget(&cx, ids!(goal)).text(), "运行测试并汇报");
            let open = bounds(&cx, &root, id!(stage));
            click(&mut cx, &root, id!(toggle_sheet));
            draw_size(&mut cx, &root, w, h);
            let large = bounds(&cx, &root, id!(stage));
            assert!(
                large.size.y > open.size.y && large.size.y >= 0.85 * h,
                "{w}: {large:?} {open:?}"
            );
            assert_eq!(
                click(&mut cx, &root, id!(mobile_stop)),
                Some(Action::EmergencyStop)
            );
            click(&mut cx, &root, id!(toggle_sheet));
            root.borrow_mut::<RemoteDesktopCopilotView>()
                .unwrap()
                .set_mode(&mut cx, Mode::HumanRemote, false);
            draw_size(&mut cx, &root, w, h);
            for row in [
                [
                    id!(left),
                    id!(right),
                    id!(double),
                    id!(wheel_up),
                    id!(wheel_down),
                ],
                [id!(esc), id!(tab), id!(modifier), id!(enter), id!(back)],
            ] {
                let mut end = 0.;
                for id in row {
                    let r = bounds(&cx, &root, id);
                    assert!(
                        r.size.x >= 51.
                            && r.size.y >= 40.
                            && r.pos.x >= end
                            && r.pos.x + r.size.x <= w
                            && r.pos.y + r.size.y <= h,
                        "{id:?} {w}: {r:?}"
                    );
                    end = r.pos.x + r.size.x;
                }
            }
        }
    });
}

#[test]
fn mobile_input_and_ime() {
    on_test_cx(|| {
        let mut cx = checkout_test_cx(register);
        let root = panel(&mut cx);
        root.borrow_mut::<RemoteDesktopCopilotView>()
            .unwrap()
            .set_mode(&mut cx, Mode::HumanRemote, false);
        draw_size(&mut cx, &root, 320., 640.);
        assert_eq!(
            root.borrow::<RemoteDesktopCopilotView>()
                .unwrap()
                .pointer_mode(),
            MobilePointerMode::Trackpad
        );
        click(&mut cx, &root, id!(pointer_mode));
        assert_eq!(
            root.borrow::<RemoteDesktopCopilotView>()
                .unwrap()
                .pointer_mode(),
            MobilePointerMode::DirectTouch
        );
        for (id, z) in [
            (id!(two), 2.),
            (id!(plus), 2.5),
            (id!(minus), 2.),
            (id!(one), 1.),
        ] {
            click(&mut cx, &root, id);
            assert_eq!(
                root.borrow::<RemoteDesktopCopilotView>()
                    .unwrap()
                    .viewport()
                    .zoom,
                z
            );
        }
        click(&mut cx, &root, id!(modifier));
        let keys = click_all(&mut cx, &root, id!(enter));
        assert_eq!(keys.len(), 2);
        for (i, a) in keys.iter().enumerate() {
            assert!(
                matches!(a,Action::Input(Input::Key{key_code,down,modifiers}) if key_code=="Enter" && *down==(i==0) && modifiers.meta && !modifiers.control)
            );
        }
        let field = root.widget(&cx, ids!(remote_text));
        field.set_text(&mut cx, "中文语音");
        assert_eq!(
            click(&mut cx, &root, id!(send_text)),
            Some(Action::Input(Input::Text {
                text: "中文语音".into()
            }))
        );
        assert!(field.text().is_empty());
        root.borrow_mut::<RemoteDesktopCopilotView>()
            .unwrap()
            .set_primary_is_control(true);
        click(&mut cx, &root, id!(modifier));
        field.set_text(&mut cx, "c");
        assert!(
            matches!(click(&mut cx,&root,id!(send_text)),Some(Action::Input(Input::Key{key_code,modifiers,..})) if key_code=="c" && modifiers.control && !modifiers.meta)
        );
        assert!(matches!(
            click(&mut cx, &root, id!(double)),
            Some(Action::Input(Input::MouseButton {
                down: true,
                click_count: 2,
                ..
            }))
        ));
    });
}

#[test]
fn mobile_brake_and_takeover_focus() {
    on_test_cx(|| {
        let mut cx = checkout_test_cx(register);
        let root = panel(&mut cx);
        for (w, h) in [(320., 568.), (667., 320.), (1280., 720.)] {
            root.borrow_mut::<RemoteDesktopCopilotView>()
                .unwrap()
                .set_mode(&mut cx, Mode::FreefallAutopilot, false);
            draw_size(&mut cx, &root, w, h);
            root.borrow_mut::<RemoteDesktopCopilotView>()
                .unwrap()
                .telemetry(
                    &mut cx,
                    &AgentTelemetryEvent::BrakeTriggered {
                        approval_id: "payment".into(),
                        action_summary: "付款".into(),
                        risk_category: RiskCategory::PaymentOrFinancial,
                        risk_reason: "确认".into(),
                        target_norm: Some((0.7, 0.3)),
                    },
                );
            draw_size(&mut cx, &root, w, h);
            let card = bounds(&cx, &root, id!(brake_card));
            let stage = bounds(&cx, &root, id!(stage));
            let a = bounds(&cx, &root, id!(approve));
            let b = bounds(&cx, &root, id!(takeover));
            let c = bounds(&cx, &root, id!(abort));
            if w >= 720. {
                assert!(a.pos.x < b.pos.x && b.pos.x < c.pos.x && (a.pos.y - c.pos.y).abs() < 1.);
                assert!((card.pos.x + card.size.x / 2. - w / 2.).abs() < 2.);
                continue;
            }
            assert!(
                (stage.pos.y + stage.size.y - card.pos.y - card.size.y).abs() <= 5.,
                "{card:?} {stage:?}"
            );
            assert!(
                a.pos.y + 44. <= b.pos.y && b.pos.y + 44. <= c.pos.y,
                "{a:?} {b:?} {c:?}"
            );
            for r in [a, b, c] {
                assert!(
                    r.size.y >= 44. && r.size.x >= w - 40. && r.pos.y + r.size.y <= h,
                    "{w} {r:?}"
                );
            }
            assert_eq!(
                click(&mut cx, &root, id!(mobile_stop)),
                Some(Action::EmergencyStop)
            );
            assert_eq!(
                click(&mut cx, &root, id!(takeover)),
                Some(Action::Decide {
                    approval_id: "payment".into(),
                    decision: BrakeDecision::HumanTakeover
                })
            );
            let mut view = root.borrow_mut::<RemoteDesktopCopilotView>().unwrap();
            view.set_mode(&mut cx, Mode::HumanRemote, true);
            assert!(view.viewport().zoom >= 2.2);
            assert_eq!(view.virtual_cursor(), (0.7, 0.3));
            assert_eq!(view.viewport().to_remote(0.5, 0.5), view.virtual_cursor());
            drop(view);
            draw_size(&mut cx, &root, w, h);
            let stage = bounds(&cx, &root, id!(stage));
            let marker = bounds(&cx, &root, id!(marker));
            assert!((marker.pos + marker.size * 0.5 - stage.pos - stage.size * 0.5).length() < 2.);
            if h < 440. {
                assert!(stage.size.y >= 0.85 * h);
            }
        }
    });
}

use makepad_widgets::makepad_draw::event::finger::{TouchPoint, TouchState, TouchUpdateEvent};
fn touch(cx: &mut Cx, root: &WidgetRef, state: TouchState, points: &[Vec2d]) -> Vec<Action> {
    let e = Event::TouchUpdate(TouchUpdateEvent {
        time: 1.,
        window_id: WindowId(0, 0),
        modifiers: KeyModifiers::default(),
        touches: points
            .iter()
            .enumerate()
            .map(|(i, &abs)| TouchPoint {
                state,
                abs,
                time: 1.,
                uid: i as u64 + 1,
                rotation_angle: 0.,
                force: 0.,
                radius: dvec2(0., 0.),
                handled: Default::default(),
                sweep_lock: Default::default(),
            })
            .collect(),
    });
    let a = cx.capture_actions(|cx| root.handle_event(cx, &e, &mut Scope::empty()));
    if let Event::TouchUpdate(update) = e {
        cx.fingers.process_touch_update_end(&update.touches);
    }
    a.iter()
        .filter_map(|a| a.downcast_ref::<Action>().cloned())
        .collect()
}
#[test]
fn trackpad_pinch_and_direct_stage_taps() {
    on_test_cx(|| {
        let mut cx = checkout_test_cx(register);
        let root = panel(&mut cx);
        root.borrow_mut::<RemoteDesktopCopilotView>()
            .unwrap()
            .set_mode(&mut cx, Mode::HumanRemote, false);
        draw_size(&mut cx, &root, 375., 720.);
        let r = root
            .borrow::<RemoteDesktopCopilotView>()
            .unwrap()
            .screen_rect(&cx);
        assert!(r.size.x > 350. && r.size.y > 400., "{r:?}");
        let p = |x: f64, y: f64| r.pos + dvec2(r.size.x * x, r.size.y * y);
        touch(&mut cx, &root, TouchState::Start, &[p(0.1, 0.2)]);
        let moves = touch(&mut cx, &root, TouchState::Move, &[p(0.3, 0.3)]);
        assert_eq!(
            moves,
            [Action::Input(Input::MouseMove {
                x_norm: 0.7,
                y_norm: 0.6
            })]
        );
        assert!(touch(&mut cx, &root, TouchState::Stop, &[p(0.3, 0.3)]).is_empty());
        touch(&mut cx, &root, TouchState::Start, &[p(0.2, 0.2)]);
        let tap = touch(&mut cx, &root, TouchState::Stop, &[p(0.2, 0.2)]);
        assert!(matches!(
            tap.first(),
            Some(Action::Input(Input::MouseButton {
                down: true,
                x_norm: 0.7,
                y_norm: 0.6,
                ..
            }))
        ));
        touch(
            &mut cx,
            &root,
            TouchState::Start,
            &[p(0.375, 0.5), p(0.625, 0.5)],
        );
        touch(
            &mut cx,
            &root,
            TouchState::Move,
            &[p(0.25, 0.5), p(0.75, 0.5)],
        );
        assert!(touch(
            &mut cx,
            &root,
            TouchState::Stop,
            &[p(0.25, 0.5), p(0.75, 0.5)]
        )
        .is_empty());
        click(&mut cx, &root, id!(pointer_mode));
        touch(&mut cx, &root, TouchState::Start, &[p(0.25, 0.75)]);
        let tap = touch(&mut cx, &root, TouchState::Stop, &[p(0.25, 0.75)]);
        assert!(
            matches!(
                tap.first(),
                Some(Action::Input(Input::MouseButton {
                    down: true,
                    x_norm: 0.375,
                    y_norm: 0.625,
                    ..
                }))
            ),
            "{tap:?}"
        );
    });
}
