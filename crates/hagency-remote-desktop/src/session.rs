use crate::*;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::sync::watch;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, PartialEq, Eq)]
pub enum SessionError {
    Denied,
    Invalid,
    Busy,
    Expired,
    StaleApproval,
    Injection(InjectorError),
}
impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for SessionError {}
type Result<T> = std::result::Result<T, SessionError>;

/// Clone this into a planning worker. It is invalidated on revoke, stop, or expiry.
#[derive(Clone)]
pub struct TaskGuard {
    pub(crate) cancelled: watch::Receiver<bool>,
    pub(crate) deadline: Instant,
}
impl TaskGuard {
    pub fn active(&self) -> bool {
        Instant::now() < self.deadline
            && !*self.cancelled.borrow()
            && self.cancelled.has_changed().is_ok()
    }
    pub async fn cancelled(&mut self) {
        if self.active() {
            tokio::select! {
                _=self.cancelled.changed()=>{},
                _=tokio::time::sleep_until(self.deadline.into())=>{},
            }
        }
    }
}

/// Single-use external effect, constructed only after the safety check.
#[must_use]
pub struct ApprovedAction {
    pub(crate) id: u64,
    pub(crate) action: DesktopAction,
    pub(crate) guard: TaskGuard,
}
impl ApprovedAction {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn action(&self) -> &DesktopAction {
        &self.action
    }
    pub fn active(&self) -> bool {
        self.guard.active()
    }
}

struct Lease {
    peer: String,
    deadline: Instant,
}
pub struct RemoteDesktopSession {
    display: DisplayBounds,
    injector: Arc<dyn DesktopInputInjector>,
    preview: RecordingDryRunInjector,
    pending: Option<(String, RemoteControlMode)>,
    lease: Option<Lease>,
    mode: RemoteControlMode,
    clipboard: bool,
    escape: [DoubleEscape; 2],
    held: Vec<RemoteInputEvent>,
    brake: SafetyBrakeController,
    telemetry: VecDeque<AgentTelemetryEvent>,
    cancel: watch::Sender<bool>,
}
impl RemoteDesktopSession {
    pub fn new(display: DisplayBounds, injector: Arc<dyn DesktopInputInjector>) -> Self {
        Self {
            display,
            injector,
            preview: Default::default(),
            pending: None,
            lease: None,
            mode: RemoteControlMode::ViewOnly,
            clipboard: false,
            escape: Default::default(),
            held: Vec::new(),
            brake: Default::default(),
            telemetry: VecDeque::new(),
            cancel: watch::channel(false).0,
        }
    }
    pub fn mode(&self) -> RemoteControlMode {
        if self
            .lease
            .as_ref()
            .is_some_and(|l| l.deadline > Instant::now())
        {
            self.mode
        } else {
            RemoteControlMode::ViewOnly
        }
    }
    pub fn brake(&self) -> &SafetyBrakeController {
        &self.brake
    }
    pub fn preview(&self) -> &RecordingDryRunInjector {
        &self.preview
    }
    pub fn pop_telemetry(&mut self) -> Option<AgentTelemetryEvent> {
        self.telemetry.pop_front()
    }
    fn emit(&mut self, event: AgentTelemetryEvent) {
        if self.telemetry.len() >= 256 {
            self.telemetry.pop_front();
        }
        self.telemetry.push_back(event);
    }

    /// Only accept requests over an authenticated channel. The local host must
    /// call respond_control separately. A peer cannot grant itself a lease.
    pub fn request_control(
        &mut self,
        authenticated_peer: &str,
        msg: &ControlGrantState,
    ) -> Result<()> {
        self.poll();
        let ControlGrantState::RequestControl {
            controller_peer_id,
            controller_name,
            requested_mode,
            reason,
        } = msg
        else {
            return Err(SessionError::Invalid);
        };
        if authenticated_peer.is_empty()
            || authenticated_peer != controller_peer_id
            || controller_name.len() > 256
            || reason.len() > 2048
            || *requested_mode == RemoteControlMode::ViewOnly
        {
            return Err(SessionError::Denied);
        }
        if self.lease.is_some() || self.pending.is_some() {
            return Err(SessionError::Busy);
        }
        self.pending = Some((authenticated_peer.to_owned(), *requested_mode));
        Ok(())
    }
    pub fn respond_control(
        &mut self,
        peer: &str,
        approved: bool,
        mode: RemoteControlMode,
        lease_ttl_secs: u32,
    ) -> Result<ControlGrantState> {
        let Some((id, requested)) = &self.pending else {
            return Err(SessionError::Denied);
        };
        if id != peer
            || (approved && (mode != *requested || !(1..=MAX_LEASE_SECS).contains(&lease_ttl_secs)))
        {
            return Err(SessionError::Denied);
        }
        self.pending = None;
        if approved {
            self.lease = Some(Lease {
                peer: peer.to_owned(),
                deadline: Instant::now() + Duration::from_secs(lease_ttl_secs.into()),
            });
            self.mode = mode;
            self.cancel = watch::channel(false).0;
        }
        Ok(ControlGrantState::RespondControl {
            approved,
            mode: self.mode,
            lease_ttl_secs: if approved { lease_ttl_secs } else { 0 },
        })
    }
    /// Called by the host only. Consent resets at the end of the lease.
    pub fn allow_clipboard(&mut self, allow: bool) {
        self.clipboard = allow && self.mode() != RemoteControlMode::ViewOnly
    }
    /// Call from the host timer, even during input silence, to release held keys.
    pub fn poll(&mut self) -> bool {
        if self
            .lease
            .as_ref()
            .is_some_and(|l| Instant::now() >= l.deadline)
        {
            self.revoke("Lease expired");
            true
        } else {
            false
        }
    }
    fn authorize(&mut self, peer: &str) -> Result<()> {
        if self.poll() {
            return Err(SessionError::Expired);
        }
        if !self.lease.as_ref().is_some_and(|l| l.peer == peer) {
            return Err(SessionError::Denied);
        }
        Ok(())
    }
    pub fn task_guard(&mut self, peer: &str) -> Result<TaskGuard> {
        self.authorize(peer)?;
        if self.mode != RemoteControlMode::FreefallAutopilot {
            return Err(SessionError::Denied);
        }
        Ok(TaskGuard {
            deadline: self.lease.as_ref().unwrap().deadline,
            cancelled: self.cancel.subscribe(),
        })
    }
    pub fn revoke(&mut self, reason: &str) -> ControlGrantState {
        self.abort();
        self.release_held();
        self.pending = None;
        self.lease = None;
        self.clipboard = false;
        self.mode = RemoteControlMode::ViewOnly;
        self.escape = Default::default();
        ControlGrantState::RevokeControl {
            reason: reason.into(),
        }
    }
    pub fn emergency_stop(&mut self) -> ControlGrantState {
        self.revoke("Emergency stop");
        ControlGrantState::EmergencyStop
    }
    pub fn press_escape(&mut self, source: EscSource, now: Instant) -> bool {
        if self.escape[source as usize].press(now) {
            self.emergency_stop();
            true
        } else {
            false
        }
    }
    pub fn peer_stop(&mut self, peer: &str) -> Result<()> {
        self.authorize(peer)?;
        self.emergency_stop();
        Ok(())
    }
    /// Host-side wire dispatch. The caller binds peer to the authenticated
    /// transport. Grants, approvals and telemetry are not trusted inbound input.
    pub fn receive(&mut self, peer: &str, message: RemoteDesktopMessage) -> Result<()> {
        use ControlGrantState as Grant;
        use RemoteDesktopMessage as Msg;
        match message {
            Msg::Control(request @ Grant::RequestControl { .. }) => {
                self.request_control(peer, &request)
            }
            Msg::Control(Grant::EmergencyStop | Grant::RevokeControl { .. }) => {
                self.peer_stop(peer)
            }
            Msg::Input(event) => self.human_input(peer, event),
            _ => Err(SessionError::Denied),
        }
    }
    pub fn human_input(&mut self, peer: &str, event: RemoteInputEvent) -> Result<()> {
        self.authorize(peer)?;
        if matches!(&event,RemoteInputEvent::Key{key_code,down:true,..} if key_code=="Escape" || key_code=="Esc")
            && self.press_escape(EscSource::Controller, Instant::now())
        {
            return Ok(());
        }
        if self.mode != RemoteControlMode::HumanRemote {
            return Err(SessionError::Denied);
        }
        let preview = self.brake.state == AutopilotState::HumanTakeover && self.brake.dry_run;
        self.inject(event, preview)
    }
    fn inject(&mut self, event: RemoteInputEvent, dry: bool) -> Result<()> {
        if self.poll() {
            return Err(SessionError::Expired);
        }
        if !event.valid() {
            return Err(SessionError::Invalid);
        }
        if matches!(event, RemoteInputEvent::ClipboardSync { .. }) && !self.clipboard {
            return Err(SessionError::Denied);
        }
        if dry {
            return self
                .preview
                .inject(&event, self.display)
                .map_err(SessionError::Injection);
        }
        if !self.injector.is_accessibility_trusted() {
            return Err(SessionError::Injection(
                InjectorError::AccessibilityPermissionRequired,
            ));
        }
        let mut release = event.clone();
        let down = match &mut release {
            RemoteInputEvent::Key {
                down, modifiers, ..
            } => {
                *modifiers = Default::default();
                Some(std::mem::take(down))
            }
            RemoteInputEvent::MouseButton { down, .. } => Some(std::mem::take(down)),
            _ => None,
        };
        let index = self.held.iter().position(|prev| same_input(prev, &event));
        if down == Some(true) && index.is_none() && self.held.len() >= 64 {
            return Err(SessionError::Invalid);
        }
        self.injector
            .inject(&event, self.display)
            .map_err(SessionError::Injection)?;
        if let Some(down) = down {
            if let Some(i) = index {
                self.held.swap_remove(i);
            }
            if down {
                self.held.push(release)
            }
        }
        Ok(())
    }
    fn release_held(&mut self) {
        for event in self.held.drain(..).rev() {
            let _ = self.injector.inject(&event, self.display);
        }
    }
    pub fn start_task(
        &mut self,
        peer: &str,
        steps: Vec<PlannedDesktopStep>,
        dry_run: bool,
    ) -> Result<()> {
        self.authorize(peer)?;
        if self.mode != RemoteControlMode::FreefallAutopilot {
            return Err(SessionError::Denied);
        }
        if !matches!(
            self.brake.state,
            AutopilotState::Idle | AutopilotState::Aborted | AutopilotState::Finished
        ) {
            return Err(SessionError::Busy);
        }
        if steps.is_empty()
            || steps.len() > 256
            || steps
                .iter()
                .any(|s| !s.valid() || (!dry_run && matches!(s.action, DesktopAction::Preview)))
        {
            return Err(SessionError::Invalid);
        }
        self.cancel = watch::channel(false).0;
        self.brake = SafetyBrakeController {
            total: steps.len() as u32,
            queue: steps.into(),
            state: AutopilotState::Running,
            dry_run,
        };
        Ok(())
    }
    pub fn start_scripted_preview(&mut self, peer: &str, goal: &str) -> Result<()> {
        self.start_task(
            peer,
            scripted_plan(goal).map_err(|_| SessionError::Invalid)?,
            true,
        )
    }
    /// Advance exactly one step. The pending step is immutable while paused.
    pub fn advance(&mut self) -> Result<Option<ApprovedAction>> {
        if self.poll() {
            return Err(SessionError::Expired);
        }
        if self.brake.state != AutopilotState::Running {
            return Err(SessionError::Busy);
        }
        let step = self.brake.queue.front().ok_or(SessionError::Invalid)?;
        let target = step.target();
        let risk = classify_step_risk(step);
        let label = if matches!(risk, Some((RiskCategory::CredentialOrPassword, _))) {
            String::new()
        } else {
            step.label.clone()
        };
        let summary = match (&step.action, risk) {
            (_, Some((RiskCategory::CredentialOrPassword, _))) => {
                "Sensitive input · review locally".to_owned()
            }
            (DesktopAction::Mcp { line }, _) => format!("Freefall · {line}"),
            (DesktopAction::Cli { goal }, _) => format!("Freefall CLI · {goal}"),
            _ => step.summary.clone(),
        };
        if let Some((x_norm, y_norm)) = target {
            self.emit(AgentTelemetryEvent::CursorTarget {
                x_norm,
                y_norm,
                label,
            })
        }
        self.emit(AgentTelemetryEvent::StepProgress {
            step_index: self.brake.total - self.brake.queue.len() as u32 + 1,
            total_steps: Some(self.brake.total),
            summary: summary.clone(),
            dry_run: self.brake.dry_run,
        });
        if let Some((risk_category, reason)) = risk {
            let approval_id = next_id().to_string();
            self.brake.state = AutopilotState::PausedForApproval {
                approval_id: approval_id.clone(),
            };
            self.emit(AgentTelemetryEvent::BrakeTriggered {
                approval_id,
                action_summary: summary,
                risk_category,
                risk_reason: reason.into(),
                target_norm: target,
            });
            return Ok(None);
        }
        self.execute()
    }
    /// Local trusted human decision, never an agent tool call.
    pub fn decide(&mut self, id: &str, decision: BrakeDecision) -> Result<Option<ApprovedAction>> {
        if self.poll() {
            return Err(SessionError::Expired);
        }
        if !matches!(&self.brake.state,AutopilotState::PausedForApproval{approval_id} if approval_id==id)
        {
            return Err(SessionError::StaleApproval);
        }
        match decision {
            BrakeDecision::ApproveOnce => return self.execute(),
            BrakeDecision::HumanTakeover => {
                self.release_held();
                self.brake.queue.pop_front();
                self.mode = RemoteControlMode::HumanRemote;
                self.brake.state = AutopilotState::HumanTakeover;
            }
            BrakeDecision::Abort => self.abort(),
        }
        Ok(None)
    }
    pub fn resume_autopilot(&mut self) -> Result<()> {
        if self.poll() {
            return Err(SessionError::Expired);
        }
        if self.brake.state != AutopilotState::HumanTakeover {
            return Err(SessionError::Denied);
        }
        self.release_held();
        self.mode = RemoteControlMode::FreefallAutopilot;
        self.after_step();
        Ok(())
    }
    fn execute(&mut self) -> Result<Option<ApprovedAction>> {
        let dry = self.brake.dry_run;
        let step = self.brake.queue.pop_front().ok_or(SessionError::Invalid)?;
        let result = match step.action {
            DesktopAction::Input { event } => self.inject(event, dry),
            DesktopAction::Click { x_norm, y_norm } => {
                [true, false].into_iter().try_for_each(|down| {
                    self.inject(
                        RemoteInputEvent::MouseButton {
                            button: PointerButton::Left,
                            down,
                            x_norm,
                            y_norm,
                            click_count: 1,
                        },
                        dry,
                    )
                })
            }
            action @ (DesktopAction::Mcp { .. } | DesktopAction::Cli { .. }) if !dry => {
                let id = next_id();
                let lease = self.lease.as_ref().ok_or(SessionError::Expired)?;
                self.brake.state = AutopilotState::Executing { job_id: id };
                return Ok(Some(ApprovedAction {
                    id,
                    action,
                    guard: TaskGuard {
                        cancelled: self.cancel.subscribe(),
                        deadline: lease.deadline,
                    },
                }));
            }
            _ => Ok(()),
        };
        if let Err(error) = result {
            self.abort();
            return Err(error);
        }
        self.after_step();
        Ok(None)
    }
    pub fn complete_action(&mut self, id: u64, success: bool) -> Result<()> {
        if self.poll() {
            return Err(SessionError::Expired);
        }
        if self.brake.state != (AutopilotState::Executing { job_id: id }) {
            return Err(SessionError::StaleApproval);
        }
        self.cancel = watch::channel(false).0;
        if success {
            self.after_step()
        } else {
            self.abort()
        }
        Ok(())
    }
    fn after_step(&mut self) {
        if self.brake.queue.is_empty() {
            self.release_held();
            self.brake.state = AutopilotState::Finished;
            self.emit(AgentTelemetryEvent::TaskFinished {
                success: true,
                summary: "Task complete".into(),
            });
        } else {
            self.brake.state = AutopilotState::Running
        }
    }
    pub fn abort(&mut self) {
        self.cancel.send_replace(true);
        self.cancel = watch::channel(false).0;
        if !matches!(
            self.brake.state,
            AutopilotState::Idle | AutopilotState::Finished | AutopilotState::Aborted
        ) {
            self.release_held();
            if self.brake.state == AutopilotState::HumanTakeover {
                self.mode = RemoteControlMode::FreefallAutopilot
            }
            self.brake.queue.clear();
            self.brake.state = AutopilotState::Aborted;
            self.emit(AgentTelemetryEvent::TaskFinished {
                success: false,
                summary: "Task aborted".into(),
            });
        }
    }
}
impl Drop for RemoteDesktopSession {
    fn drop(&mut self) {
        self.abort();
        self.release_held();
    }
}
fn same_input(a: &RemoteInputEvent, b: &RemoteInputEvent) -> bool {
    use RemoteInputEvent::*;
    match (a, b) {
        (Key { key_code: a, .. }, Key { key_code: b, .. }) => a == b,
        (MouseButton { button: a, .. }, MouseButton { button: b, .. }) => a == b,
        _ => false,
    }
}
