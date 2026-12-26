//! One authenticated capture binding per companion. Run audio on a worker
//! separate from the model and the synchronous, human-controlled task sink.
use crate::{
    AdvisorBackend, AdvisorReply, AgentTaskProposal, MeetingAgentSession, Presence, ProposalStatus,
    ReplyAudience, RollingMeetingMemory, RuleAndContextAdvisorBackend, TaskDispatchRouter,
    TranscriptTurn,
};
use fluxrtc_agent::{
    audio_bus, ActionDispatchSink, ActionDraft, ActionGate, AgentSession, AudioConsumer,
    AudioProducer, CaptureStep, GateError, PacedAudioInjector, PacedProducer, PlaybackPacket,
    StreamKey, TurnError, TurnToken,
};
use fluxrtc_proto::{
    ActionApprovalDecision, ActionProposal, ActionProposalStatus, ActionReceipt, BargeInNotice,
    PcmFrame10ms, PeerKey, SendOutcome, Tick, TurnId,
};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::Instant,
};

/// Both halves share a revocable identity. Move them to separate workers
/// after validating the room, recipient and scope grant in the host.
pub struct FluxVoiceCompanion<B = RuleAndContextAdvisorBackend> {
    pub audio: FluxVoiceStream,
    pub advisor: FluxVoiceAdvisor<B>,
}

impl<B: AdvisorBackend> FluxVoiceCompanion<B> {
    /// Install the Hagency dispatch sink before transferring the meeting here.
    /// Use a fresh meeting session for each whisper scope.
    pub fn new(
        mut meeting: MeetingAgentSession<B>,
        key: StreamKey,
        pacer: PacedAudioInjector,
    ) -> Result<Self, TurnError> {
        let route = pacer.route();
        if key.source == PeerKey::INVALID
            || route.room_id != meeting.room_id
            || !meeting.is_listening()
            || !pacer.token_ref().is_current()
        {
            return Err(TurnError::WrongStream);
        }
        let owner = route.owner_peer_id.clone();
        let gate = ActionGate::new(
            &route.room_id,
            &owner,
            &route.agent_id,
            ApprovedTaskSink(std::mem::take(&mut meeting.router)),
        );
        let runtime = AgentSession::new(key, pacer)?;
        let live = Arc::new(AtomicBool::new(true));
        let response = Arc::new(AtomicU64::new(0));
        Ok(Self {
            audio: FluxVoiceStream {
                runtime,
                input: None,
                response: response.clone(),
                playing: false,
                armed: false,
                live: live.clone(),
            },
            advisor: FluxVoiceAdvisor {
                meeting,
                gate,
                owner,
                private: key.private,
                response,
                live,
            },
        })
    }
}

/// ASR callbacks carry both the stream identity and the exact turn.
/// Independent streams can have identical numeric epochs and turn IDs.
#[derive(Clone)]
pub struct FluxVoiceTurn {
    live: Arc<AtomicBool>,
    token: TurnToken,
}

impl FluxVoiceTurn {
    pub fn token(&self) -> &TurnToken {
        &self.token
    }
}

/// A producer held by the microphone thread, bound to the capture generation.
pub struct FluxVoiceInput {
    producer: AudioProducer,
    turn: FluxVoiceTurn,
}

impl FluxVoiceInput {
    pub fn try_push_frame(&mut self, frame: PcmFrame10ms) -> SendOutcome {
        if !self.turn.live.load(Ordering::Acquire) {
            return SendOutcome::ScopeRevoked;
        }
        if !self.turn.token.is_current() {
            return SendOutcome::Expired;
        }
        self.producer.try_push_frame(frame)
    }

    pub fn gap_frames(&self) -> u64 {
        self.producer.gap_frames()
    }
}

// FluxRTC uses nonzero turn IDs. Arm only when the wake detector actually
// requests advice. Dropping the future must not disarm a newer generation.
struct PendingResponse<'a> {
    active: &'a AtomicU64,
    turn: TurnId,
    acquired: bool,
    handed_off: bool,
}

impl<'a> PendingResponse<'a> {
    fn arm(active: &'a AtomicU64, turn: TurnId) -> Self {
        // A previous callback on this turn may still own the spoken handoff.
        let acquired = active
            .compare_exchange(0, turn.0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok();
        Self {
            active,
            turn,
            acquired,
            handed_off: false,
        }
    }
}

impl Drop for PendingResponse<'_> {
    fn drop(&mut self) {
        if self.acquired && !self.handed_off {
            let _ =
                self.active
                    .compare_exchange(self.turn.0, 0, Ordering::AcqRel, Ordering::Acquire);
        }
    }
}

pub struct FluxVoiceStream {
    response: Arc<AtomicU64>,
    playing: bool,
    armed: bool,
    runtime: AgentSession,
    input: Option<AudioConsumer>,
    live: Arc<AtomicBool>,
}

impl FluxVoiceStream {
    pub fn turn(&self) -> FluxVoiceTurn {
        FluxVoiceTurn {
            live: self.live.clone(),
            token: self.runtime.token(),
        }
    }

    /// Bind a wait-free microphone producer on the control path. Rebind on
    /// generation changes. Replacing the receiver revokes the old producer.
    pub fn bind_input(&mut self, capacity: usize) -> Result<FluxVoiceInput, TurnError> {
        if !(1..=1024).contains(&capacity) {
            return Err(TurnError::TooLarge);
        }
        let token = self.injector().token_ref();
        if !token.is_current() {
            return Err(TurnError::Cancelled);
        }
        let (tx, rx) = audio_bus(self.runtime.key(), token.id(), capacity);
        self.input = Some(rx);
        Ok(FluxVoiceInput {
            producer: tx,
            turn: self.turn(),
        })
    }

    /// Consume a single 10 ms block. A SpeechStart callback can emit up to
    /// 30 pre-roll blocks plus the onset, all in capture order.
    pub fn process_next(
        &mut self,
        partial: Option<&str>,
        now: Tick,
        emit: impl FnMut(PcmFrame10ms),
    ) -> Result<Option<CaptureStep>, TurnError> {
        let rx = self.input.as_mut().ok_or(TurnError::Closed)?;
        match rx.try_pop_frame() {
            Some(frame) => self.push_frame(frame, partial, now, emit).map(Some),
            None => Ok(None),
        }
    }

    /// Direct worker input when capture is already queued by the host.
    pub fn push_frame(
        &mut self,
        frame: PcmFrame10ms,
        partial: Option<&str>,
        now: Tick,
        emit: impl FnMut(PcmFrame10ms),
    ) -> Result<CaptureStep, TurnError> {
        // FluxRTC uses the TTS flag for its two-frame interruption detector.
        // Preserve the detector candidate across the model-to-audio handoff.
        let current = self.injector().turn_id();
        let responding = self.response.load(Ordering::Acquire) == current.0;
        self.set_armed(self.playing || responding);
        let result = self.runtime.push_frame(frame, partial, now, emit)?;
        if result.notice.is_some() {
            self.clear_response(current);
        }
        Ok(result)
    }

    fn set_armed(&mut self, active: bool) {
        if self.armed != active {
            self.runtime.set_tts_active(active);
            self.armed = active;
        }
    }

    // Called after FluxRTC has rotated the generation and reset its detector.
    fn clear_response(&mut self, turn: TurnId) {
        self.playing = false;
        self.armed = false;
        let _ = self
            .response
            .compare_exchange(turn.0, 0, Ordering::AcqRel, Ordering::Acquire);
    }

    pub fn injector(&self) -> &PacedAudioInjector {
        self.runtime.injector()
    }

    fn check_turn(&self, turn: &FluxVoiceTurn) -> Result<(), TurnError> {
        if !Arc::ptr_eq(&self.live, &turn.live) {
            return Err(TurnError::WrongStream);
        }
        if !turn.token.is_current() {
            return Err(TurnError::Cancelled);
        }
        Ok(())
    }

    /// Keep this generation-bound producer with its encoder until playback ends.
    pub fn start_tts(&mut self, source: &FluxVoiceTurn) -> Result<PacedProducer, TurnError> {
        self.check_turn(source)?;
        self.playing = true;
        self.set_armed(true);
        Ok(self.injector().producer())
    }

    pub fn poll_audio(&mut self, now: Tick) -> Option<PlaybackPacket> {
        self.runtime.poll_audio(now)
    }

    pub fn finish_turn(&mut self, source: &FluxVoiceTurn) -> Result<TurnId, TurnError> {
        self.check_turn(source)?;
        let next = self.runtime.finish_turn();
        self.clear_response(source.token.id());
        Ok(next)
    }

    pub fn revoke(&mut self, now: Tick) -> BargeInNotice {
        self.live.store(false, Ordering::Release);
        let notice = self.runtime.revoke(now);
        self.clear_response(notice.cancelled_turn);
        self.input = None;
        notice
    }
}
impl Drop for FluxVoiceStream {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
    }
}

/// A gate can receive only drafts serialized from this meeting's pending
/// tasks. Neither model output nor the UI supplies a dispatch destination.
struct ApprovedTaskSink(TaskDispatchRouter);
impl ActionDispatchSink for ApprovedTaskSink {
    fn dispatch(&self, approved: &ActionProposal) -> Result<String, String> {
        let mut task: AgentTaskProposal =
            serde_json::from_str(&approved.payload_json).map_err(|e| e.to_string())?;
        if task.proposal_id != approved.proposal_id
            || task.status != ProposalStatus::PendingApproval
        {
            return Err("Mismatched task snapshot".into());
        }
        self.0.approve(&mut task).map(|receipt| receipt.delivery_id)
    }
}

pub struct FluxVoiceAdvisor<B = RuleAndContextAdvisorBackend> {
    meeting: MeetingAgentSession<B>,
    gate: ActionGate<ApprovedTaskSink>,
    owner: String,
    private: bool,
    response: Arc<AtomicU64>,
    live: Arc<AtomicBool>,
}

impl<B: AdvisorBackend> FluxVoiceAdvisor<B> {
    pub fn memory(&self) -> &RollingMeetingMemory {
        self.meeting.memory()
    }

    pub fn presence(&self) -> Presence {
        self.meeting.presence()
    }

    /// Feed finalized ASR through the existing wake detector and contextual
    /// advisor. The media worker can cancel a blocked model at any time.
    pub async fn ingest_transcript(
        &mut self,
        source: &FluxVoiceTurn,
        transcript: TranscriptTurn,
        deadline: Instant,
    ) -> Result<Option<AdvisorReply>, String> {
        if !Arc::ptr_eq(&self.live, &source.live)
            || !self.live.load(Ordering::Acquire)
            || (self.private && transcript.peer_id != self.owner)
        {
            return Err("Transcript outside the authorized voice scope".into());
        }
        let mut pending = None;
        let advice = self.meeting.ingest_transcript_with_wake(transcript, || {
            pending = Some(PendingResponse::arm(&self.response, source.token.id()));
        });
        let mut reply = source
            .token
            .run_until(deadline.into(), advice)
            .await
            .map_err(|e| format!("Voice turn {e:?}"))??;
        if let Some(r) = &mut reply {
            // Keep interruption armed until start_tts/finish_turn, even if
            // the UI has not yet handed the reply to its encoder.
            if let Some(guard) = &mut pending {
                guard.handed_off = !r.spoken_brief.trim().is_empty();
            }
            if self.private {
                r.audience = ReplyAudience::Private {
                    peer_id: self.owner.clone(),
                };
            }
        }
        Ok(reply)
    }

    /// Present the returned immutable snapshot to the authenticated owner.
    /// Only Hagency-extracted tasks can enter this gate.
    pub fn propose_task(
        &self,
        id: &str,
        expires_at: Tick,
        now: Tick,
    ) -> Result<ActionProposal, GateError> {
        if !self.live.load(Ordering::Acquire) {
            return Err(GateError::Unauthorized);
        }
        let task = self
            .memory()
            .proposals
            .iter()
            .find(|p| p.proposal_id == id && p.status == ProposalStatus::PendingApproval)
            .ok_or(GateError::UnknownProposal)?;
        let draft = ActionDraft {
            proposal_id: task.proposal_id.clone(),
            title: task.title.clone(),
            summary: task.instruction.clone(),
            action_kind: "org.hagency.meeting.task".into(),
            payload_json: serde_json::to_string(task).map_err(|_| GateError::InvalidDraft)?,
        };
        self.gate.propose(draft, expires_at, now)
    }

    /// authenticated_peer comes from the connection. The gate commits a
    /// decision once and replays the receipt without re-running delivery.
    pub fn decide_task(
        &mut self,
        authenticated_peer: &str,
        decision: &ActionApprovalDecision,
        now: Tick,
    ) -> Result<ActionReceipt, GateError> {
        if !self.live.load(Ordering::Acquire) {
            return Err(GateError::Unauthorized);
        }
        let receipt = self.gate.decide(authenticated_peer, decision, now)?;
        if let Some(task) = self
            .meeting
            .memory
            .proposals
            .iter_mut()
            .find(|task| task.proposal_id == receipt.proposal_id)
        {
            task.status = match receipt.status {
                ActionProposalStatus::Approved => ProposalStatus::Dispatched,
                ActionProposalStatus::Dismissed => ProposalStatus::Dismissed,
                _ => return Err(GateError::Conflict),
            };
        }
        Ok(receipt)
    }
}

#[cfg(test)]
mod tests;
