#![cfg(all(
    unix,
    any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    )
))]
use hagency_remote_desktop::*;
use std::{path::Path, sync::Arc, time::Duration};
use tokio::process::Command;
use RemoteControlMode::FreefallAutopilot;

fn binary() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/freefall"
    ))
}
fn session() -> RemoteDesktopSession {
    let mut session = RemoteDesktopSession::new(
        DisplayBounds {
            origin_x: 0,
            origin_y: 0,
            width: 600,
            height: 400,
        },
        Arc::new(RecordingDryRunInjector::default()),
    );
    session
        .request_control(
            "a",
            &ControlGrantState::RequestControl {
                controller_peer_id: "a".into(),
                controller_name: "A".into(),
                requested_mode: FreefallAutopilot,
                reason: "test".into(),
            },
        )
        .unwrap();
    session
        .respond_control("a", true, FreefallAutopilot, 60)
        .unwrap();
    session
}
fn approve(s: &mut RemoteDesktopSession, plan: Vec<PlannedDesktopStep>) -> ApprovedAction {
    s.start_task("a", plan, false).unwrap();
    assert!(s.advance().unwrap().is_none());
    let AutopilotState::PausedForApproval { approval_id } = s.brake().state().clone() else {
        panic!("external actions require confirmation")
    };
    s.decide(&approval_id, BrakeDecision::ApproveOnce)
        .unwrap()
        .unwrap()
}
#[tokio::test]
async fn mcp_handshake_observe_plan_and_execute() {
    let mut s = session();
    let mut mcp = FreefallMcpSession::start(binary()).await.unwrap();
    assert!(mcp.tools().iter().any(|t| t == "freefall_act"));
    let mut guard = s.task_guard("a").unwrap();
    assert_eq!(
        mcp.observe(&mut guard).await.unwrap()["content"][0]["text"],
        "frame"
    );
    let steps = mcp.plan(&mut guard, "inspect").await.unwrap();
    let action = approve(&mut s, steps);
    let id = action.id();
    assert_eq!(
        mcp.execute(action).await.unwrap()["content"][0]["text"],
        "moved"
    );
    s.complete_action(id, true).unwrap();
    assert!(s.complete_action(id, true).is_err());
    assert_eq!(s.brake().state(), &AutopilotState::Finished);
    mcp.stop().await;
}

#[tokio::test]
async fn timeout_and_bad_rpc_fail_closed() {
    let mut hanging = Command::new("sleep");
    hanging.arg("30");
    assert!(
        FreefallMcpSession::spawn(hanging, Duration::from_millis(80))
            .await
            .is_err()
    );
    let mut wrong = Command::new("sh");
    wrong.args([
        "-c",
        r#"read -r line; echo '{"jsonrpc":"2.0","id":42,"result":{}}'"#,
    ]);
    assert!(FreefallMcpSession::spawn(wrong, Duration::from_secs(1))
        .await
        .is_err());
}

#[tokio::test]
async fn emergency_interrupts_running_mcp() {
    let mut s = session();
    let mut mcp = FreefallMcpSession::start(binary()).await.unwrap();
    let job = approve(
        &mut s,
        vec![PlannedDesktopStep::new(
            "Wait",
            DesktopAction::Mcp {
                line: "stall".into(),
            },
        )],
    );
    let id = job.id();
    let stop = async {
        tokio::time::sleep(Duration::from_millis(80)).await;
        s.emergency_stop();
    };
    let (result, _) = tokio::join!(
        tokio::time::timeout(Duration::from_secs(2), mcp.execute(job)),
        stop
    );
    assert_eq!(
        result.unwrap().unwrap_err().kind(),
        std::io::ErrorKind::Interrupted
    );
    assert!(s.complete_action(id, true).is_err());
    assert_eq!(s.mode(), RemoteControlMode::ViewOnly);
}

#[tokio::test]
async fn cli_probe_stream_and_approved_adapter() {
    let mut s = session();
    assert!(
        matches!(FreefallProbe::check(binary()).await,FreefallStatus::Ready{version,..} if version=="0.3.0")
    );
    let mut steps = vec![];
    let mut guard = s.task_guard("a").unwrap();
    FreefallCliRunner::new(binary())
        .plan(&mut guard, "hello world", |step| steps.push(step))
        .await
        .unwrap();
    assert_eq!(steps.len(), 2);
    assert!(steps[1].requires_confirmation);
    let job = approve(
        &mut s,
        vec![PlannedDesktopStep::new(
            "One",
            DesktopAction::Cli {
                goal: "one action".into(),
            },
        )],
    );
    let id = job.id();
    let mut lines = 0;
    FreefallCliRunner::positional(binary())
        .execute(job, |_| lines += 1)
        .await
        .unwrap();
    assert_eq!(lines, 2);
    s.complete_action(id, true).unwrap();
}

#[tokio::test]
async fn cancelled_ticket_cannot_start_child() {
    let mut s = session();
    let job = approve(
        &mut s,
        vec![PlannedDesktopStep::new(
            "One",
            DesktopAction::Cli {
                goal: "one action".into(),
            },
        )],
    );
    s.abort();
    assert!(!job.active());
    let error = FreefallCliRunner::positional("missing-binary")
        .execute(job, |_| panic!())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
}

#[tokio::test]
async fn stock_async_preview_never_promotes_notes_to_actions() {
    let mut s = session();
    let mut cmd = Command::new(binary());
    cmd.arg("stock");
    let mut mcp = FreefallMcpSession::spawn(cmd, Duration::from_secs(2))
        .await
        .unwrap();
    let steps = mcp
        .plan(&mut s.task_guard("a").unwrap(), "inspect")
        .await
        .unwrap();
    assert_eq!(steps.len(), 2);
    assert!(steps
        .iter()
        .all(|step| matches!(step.action, DesktopAction::Preview)));
    assert_eq!(
        classify_step_risk(&steps[1]).unwrap().0,
        RiskCategory::ExternalSendOrPublish
    );
    assert!(s.start_task("a", steps, false).is_err());
    mcp.stop().await;
}

#[tokio::test]
async fn emergency_interrupts_running_cli() {
    let mut s = session();
    let job = approve(
        &mut s,
        vec![PlannedDesktopStep::new(
            "Wait",
            DesktopAction::Cli {
                goal: "stall".into(),
            },
        )],
    );
    let runner = FreefallCliRunner::positional(binary());
    let stop = async {
        tokio::time::sleep(Duration::from_millis(80)).await;
        s.emergency_stop();
    };
    let (result, _) = tokio::join!(
        tokio::time::timeout(Duration::from_secs(2), runner.execute(job, |_| panic!())),
        stop
    );
    assert_eq!(
        result.unwrap().unwrap_err().kind(),
        std::io::ErrorKind::Interrupted
    );
    assert_eq!(s.mode(), RemoteControlMode::ViewOnly);
}
