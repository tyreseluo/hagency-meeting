use hagency_remote_desktop::*;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use RemoteControlMode::{FreefallAutopilot as Auto, HumanRemote as Human, ViewOnly};
const DISPLAY: DisplayBounds = DisplayBounds {
    origin_x: -100,
    origin_y: 8,
    width: 101,
    height: 51,
};

fn request(mode: RemoteControlMode) -> ControlGrantState {
    ControlGrantState::RequestControl {
        controller_peer_id: "alice".into(),
        controller_name: "Alice".into(),
        requested_mode: mode,
        reason: "demo".into(),
    }
}
fn session(mode: RemoteControlMode) -> (RemoteDesktopSession, Arc<RecordingDryRunInjector>) {
    let rec = Arc::new(RecordingDryRunInjector::default());
    let mut s = RemoteDesktopSession::new(DISPLAY, rec.clone());
    s.request_control("alice", &request(mode)).unwrap();
    s.respond_control("alice", true, mode, 60).unwrap();
    (s, rec)
}
fn text(t: &str) -> RemoteInputEvent {
    RemoteInputEvent::Text { text: t.into() }
}
fn step(t: &str) -> PlannedDesktopStep {
    PlannedDesktopStep::new("type", DesktopAction::Input { event: text(t) })
}
fn paused(s: &mut RemoteDesktopSession) -> String {
    assert!(s.advance().unwrap().is_none());
    let AutopilotState::PausedForApproval { approval_id } = s.brake().state() else {
        panic!("missing brake")
    };
    approval_id.clone()
}

#[test]
fn bounds_include_negative_origins_and_last_pixel() {
    assert_eq!(DISPLAY.map(-1., 2.), Some((-100, 58)));
    assert_eq!(DISPLAY.map(0.5, 0.5), Some((-50, 33)));
    assert_eq!(DISPLAY.map(f32::NAN, 0.), None);
    assert_eq!(
        DisplayBounds {
            width: 0,
            ..DISPLAY
        }
        .map(0., 0.),
        None
    );
    assert_eq!(
        DisplayBounds {
            origin_x: i32::MAX,
            ..DISPLAY
        }
        .map(1., 1.),
        None
    );
}
#[test]
fn bounded_recorder() {
    let rec = RecordingDryRunInjector::new(2);
    rec.inject(&text("old"), DISPLAY).unwrap();
    rec.inject(
        &RemoteInputEvent::MouseMove {
            x_norm: 2.,
            y_norm: 1.,
        },
        DISPLAY,
    )
    .unwrap();
    rec.inject(&text("你好 🌙"), DISPLAY).unwrap();
    let events = rec.drain();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].pixel, Some((0, 58)));
    assert_eq!(events[1].event, text("你好 🌙"));
}

#[test]
fn wire_and_host_only_grants() {
    let mut s = RemoteDesktopSession::new(DISPLAY, Arc::new(RecordingDryRunInjector::default()));
    let msg = RemoteDesktopMessage::Control(request(Human));
    let wire = serde_json::to_vec(&msg).unwrap();
    assert_eq!(RemoteDesktopMessage::decode(&wire).unwrap(), msg);
    assert!(s.receive("eve", msg.clone()).is_err());
    s.receive("alice", msg).unwrap();
    assert!(s.respond_control("alice", true, Auto, 5).is_err());
    assert!(s.respond_control("alice", true, Human, 0).is_err());
    assert!(s
        .respond_control("alice", true, Human, MAX_LEASE_SECS + 1)
        .is_err());
    let grant = ControlGrantState::RespondControl {
        approved: true,
        mode: Human,
        lease_ttl_secs: 5,
    };
    assert!(s
        .receive("alice", RemoteDesktopMessage::Control(grant))
        .is_err());
    s.respond_control("alice", false, Human, 0).unwrap();
    assert_eq!(s.mode(), ViewOnly);
    assert!(s.human_input("alice", text("hi")).is_err());
}

#[test]
fn clipboard_opt_in_bounded_by_bytes_and_lease() {
    let (mut s, rec) = session(Human);
    let clip = RemoteInputEvent::ClipboardSync {
        text: "好".repeat(21845),
    };
    assert!(s.human_input("alice", clip.clone()).is_err());
    s.allow_clipboard(true);
    assert!(s.human_input("bob", clip.clone()).is_err());
    s.human_input("alice", clip.clone()).unwrap();
    let large = RemoteInputEvent::ClipboardSync {
        text: "好".repeat(21846),
    };
    let data = serde_json::to_vec(&RemoteDesktopMessage::Input(large.clone())).unwrap();
    assert!(RemoteDesktopMessage::decode(&data).is_err());
    assert!(s.human_input("alice", large).is_err());
    s.revoke("done");
    s.request_control("alice", &request(Human)).unwrap();
    s.respond_control("alice", true, Human, 10).unwrap();
    assert!(s.human_input("alice", clip).is_err());
    assert_eq!(rec.drain().len(), 1);
}

#[test]
fn double_escape_sources_and_window() {
    for source in [EscSource::Host, EscSource::Controller] {
        let (mut s, _) = session(Auto);
        s.start_task("alice", vec![step("payment")], false).unwrap();
        let id = paused(&mut s);
        let now = Instant::now();
        assert!(!s.press_escape(source, now));
        assert!(!s.press_escape(source, now + Duration::from_millis(451)));
        assert!(s.press_escape(source, now + Duration::from_millis(901)));
        assert_eq!(s.mode(), ViewOnly);
        assert_eq!(s.brake().state(), &AutopilotState::Aborted);
        assert!(s.decide(&id, BrakeDecision::ApproveOnce).is_err());
    }
    let (mut s, _) = session(Human);
    let now = Instant::now();
    assert!(!s.press_escape(EscSource::Host, now));
    assert!(!s.press_escape(EscSource::Controller, now));
}

#[test]
fn held_input_released_on_stop() {
    let (mut s, rec) = session(Human);
    let key = RemoteInputEvent::Key {
        key_code: "KeyA".into(),
        down: true,
        modifiers: Default::default(),
    };
    s.human_input("alice", key).unwrap();
    assert!(s.peer_stop("bob").is_err());
    s.receive(
        "alice",
        RemoteDesktopMessage::Control(ControlGrantState::EmergencyStop),
    )
    .unwrap();
    assert!(matches!(
        rec.drain()[1].event,
        RemoteInputEvent::Key { down: false, .. }
    ));
    assert_eq!(s.mode(), ViewOnly);
}

#[test]
fn lease_expires_and_invalidates_worker() {
    let mut s = RemoteDesktopSession::new(DISPLAY, Arc::new(RecordingDryRunInjector::default()));
    s.request_control("alice", &request(Auto)).unwrap();
    s.respond_control("alice", true, Auto, 1).unwrap();
    let guard = s.task_guard("alice").unwrap();
    std::thread::sleep(Duration::from_millis(1020));
    assert!(!guard.active());
    assert!(s.poll());
    assert_eq!(s.mode(), ViewOnly);
    assert!(s.start_scripted_preview("alice", "hello").is_err());
}

#[test]
fn risks_cover_each_field() {
    use RiskCategory::*;
    for (t, risk) in [
        ("购买", PaymentOrFinancial),
        ("转账", PaymentOrFinancial),
        ("密码", CredentialOrPassword),
        ("git push --force", DestructiveFileOrGit),
        ("rm -rf data", DestructiveFileOrGit),
        ("deploy", ExternalSendOrPublish),
        ("sudo", SystemOrSecuritySetting),
    ] {
        assert_eq!(classify_step_risk(&step(t)).unwrap().0, risk);
    }
    let mut plan = step("ok");
    assert!(classify_step_risk(&plan).is_none());
    plan.target_window = "password settings".into();
    assert_eq!(classify_step_risk(&plan).unwrap().0, CredentialOrPassword);
    plan.target_window.clear();
    plan.label = "删除".into();
    assert_eq!(classify_step_risk(&plan).unwrap().0, DestructiveFileOrGit);
    plan.label.clear();
    plan.requires_confirmation = true;
    assert_eq!(classify_step_risk(&plan).unwrap().0, ExplicitConfirmation);
}

#[test]
fn approve_once_cannot_replay_or_skip() {
    let (mut s, rec) = session(Auto);
    s.start_task("alice", vec![step("付款"), step("发布")], false)
        .unwrap();
    let id = paused(&mut s);
    assert!(rec.drain().is_empty());
    assert!(s.advance().is_err());
    assert!(s.decide("wrong", BrakeDecision::ApproveOnce).is_err());
    assert!(s.decide(&id, BrakeDecision::ApproveOnce).unwrap().is_none());
    assert_eq!(rec.drain()[0].event, text("付款"));
    let id2 = paused(&mut s);
    assert_ne!(id, id2);
    assert!(s.decide(&id, BrakeDecision::ApproveOnce).is_err());
    assert!(s.decide(&id2, BrakeDecision::Abort).unwrap().is_none());
    assert_eq!(s.brake().state(), &AutopilotState::Aborted);
    assert!(rec.drain().is_empty());
}

#[test]
fn human_takeover_skips_manual_step() {
    let (mut s, rec) = session(Auto);
    s.start_task("alice", vec![step("token"), step("done")], false)
        .unwrap();
    assert!(s.human_input("alice", text("blocked")).is_err());
    let id = paused(&mut s);
    assert!(s
        .decide(&id, BrakeDecision::HumanTakeover)
        .unwrap()
        .is_none());
    assert_eq!(s.mode(), Human);
    s.human_input("alice", text("manual")).unwrap();
    s.resume_autopilot().unwrap();
    assert_eq!(s.mode(), Auto);
    assert!(s.advance().unwrap().is_none());
    assert_eq!(s.brake().state(), &AutopilotState::Finished);
    assert_eq!(
        rec.drain().into_iter().map(|e| e.event).collect::<Vec<_>>(),
        [text("manual"), text("done")]
    );
}

#[test]
fn preview_hud_never_posts_live() {
    let (mut s, rec) = session(Auto);
    s.start_scripted_preview("alice", "移动 0.2 0.5; 点击 0.7 0.3 支付；输入 Hello")
        .unwrap();
    assert!(s.advance().unwrap().is_none());
    let id = paused(&mut s);
    let mut found = false;
    while let Some(ev) = s.pop_telemetry() {
        if let AgentTelemetryEvent::BrakeTriggered {
            approval_id,
            target_norm,
            ..
        } = ev
        {
            assert_eq!(approval_id, id);
            assert_eq!(target_norm, Some((0.7, 0.3)));
            found = true;
        }
    }
    assert!(found);
    assert!(s.decide(&id, BrakeDecision::ApproveOnce).unwrap().is_none());
    assert!(s.advance().unwrap().is_none());
    assert_eq!(s.preview().drain().len(), 4);
    assert!(rec.drain().is_empty());
    assert!(scripted_plan("move NaN 0").is_err());
    assert!(s
        .start_task("alice", scripted_plan("open settings").unwrap(), false)
        .is_err());
}
