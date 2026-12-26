//! One quiet, room-scoped observer. Only explicit questions produce replies.
//! The host owns transport, microphone, TTS, and human approval events.
#![forbid(unsafe_code)]

pub use fluxrtc_agent;
pub use fluxrtc_proto;

mod advisor;
mod memory;
mod tasks;
pub mod voice_runtime;
mod wake;
pub use advisor::*;
use hagency_meet_proto::{ClientSignalMsg, ServerSignalMsg};
pub use memory::*;
use rand::RngCore;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
pub use tasks::*;
pub use voice_runtime::*;
pub use wake::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentPresenceMode {
    #[default]
    ShadowListener,
    AwakenedAdvisor,
}

/// Clone before awaiting a model request to observe its progress from the UI.
#[derive(Default, Clone)]
pub struct Presence(Arc<AtomicBool>);
impl Presence {
    pub fn mode(&self) -> AgentPresenceMode {
        if self.0.load(Ordering::Acquire) {
            AgentPresenceMode::AwakenedAdvisor
        } else {
            AgentPresenceMode::ShadowListener
        }
    }
    fn awaken(&self) -> Awakening {
        self.0.store(true, Ordering::Release);
        Awakening(self.0.clone())
    }
}
struct Awakening(Arc<AtomicBool>);
impl Drop for Awakening {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub struct MeetingAgentSession<B = RuleAndContextAdvisorBackend> {
    room_id: String,
    self_peer_id: String,
    backend: B,
    memory: RollingMeetingMemory,
    presence: Presence,
    wake: WakeDetector,
    router: TaskDispatchRouter,
    last_brief: String,
    last_markdown: String,
    session_nonce: u64,
    sequence: u64,
    ended: bool,
    listening: bool,
}

impl MeetingAgentSession {
    /// Send on the meeting WebSocket after obtaining a session ticket.
    pub fn auth(session_ticket: String) -> ClientSignalMsg {
        ClientSignalMsg::Auth { session_ticket }
    }

    pub fn new(room_id: impl Into<String>, self_peer_id: impl Into<String>) -> Self {
        Self::with_backend(room_id, self_peer_id, RuleAndContextAdvisorBackend)
    }
}
impl<B: AdvisorBackend> MeetingAgentSession<B> {
    pub fn with_backend(
        room_id: impl Into<String>,
        self_peer_id: impl Into<String>,
        backend: B,
    ) -> Self {
        Self {
            room_id: room_id.into(),
            self_peer_id: self_peer_id.into(),
            backend,
            memory: Default::default(),
            presence: Default::default(),
            wake: Default::default(),
            router: Default::default(),
            last_brief: String::new(),
            last_markdown: String::new(),
            session_nonce: rand::rngs::OsRng.next_u64(),
            sequence: 0,
            ended: false,
            listening: true,
        }
    }
    pub fn memory(&self) -> &RollingMeetingMemory {
        &self.memory
    }
    pub fn presence(&self) -> Presence {
        self.presence.clone()
    }
    pub fn mode(&self) -> AgentPresenceMode {
        self.presence.mode()
    }
    pub fn set_wake_detector(&mut self, wake: WakeDetector) {
        self.wake = wake;
    }
    pub fn is_listening(&self) -> bool {
        self.listening && !self.ended
    }
    pub fn set_listening(&mut self, listening: bool) {
        self.listening = listening;
        if !listening {
            self.memory.screen = None;
        }
    }
    pub fn set_screen_context(&mut self, screen: Option<ScreenContextHint>) {
        if self.listening && !self.ended {
            self.memory.screen(screen);
        }
    }
    pub fn set_dispatch_sink(&mut self, sink: impl TaskDispatchSink + 'static) {
        self.router.set_sink(sink);
    }
    pub fn approve_proposal(&mut self, proposal_id: &str) -> Result<DispatchReceipt, String> {
        let task = pending(&mut self.memory, proposal_id)?;
        self.router.approve(task)
    }
    pub fn dismiss_proposal(&mut self, proposal_id: &str) -> Result<(), String> {
        pending(&mut self.memory, proposal_id)?.status = ProposalStatus::Dismissed;
        Ok(())
    }
    pub async fn ingest_transcript(
        &mut self,
        t: TranscriptTurn,
    ) -> Result<Option<AdvisorReply>, String> {
        self.ingest_transcript_with_wake(t, || {}).await
    }
    async fn ingest_transcript_with_wake(
        &mut self,
        t: TranscriptTurn,
        on_wake: impl FnOnce(),
    ) -> Result<Option<AdvisorReply>, String> {
        self.ingest(
            MeetingTurn {
                peer_id: t.peer_id,
                speaker_name: t.speaker_name,
                text: t.text,
                elapsed_secs: t.elapsed_secs,
                is_chat: false,
            },
            on_wake,
        )
        .await
    }
    pub async fn ingest_chat(&mut self, t: ChatTurn) -> Result<Option<AdvisorReply>, String> {
        self.ingest(
            MeetingTurn {
                peer_id: t.sender_peer_id,
                speaker_name: t.sender_name,
                text: t.text,
                elapsed_secs: t.elapsed_secs,
                is_chat: true,
            },
            || {},
        )
        .await
    }
    async fn ingest(
        &mut self,
        mut t: MeetingTurn,
        on_wake: impl FnOnce(),
    ) -> Result<Option<AdvisorReply>, String> {
        let text = t.text.trim();
        if self.ended
            || !self.listening
            || t.peer_id == self.self_peer_id
            || text.is_empty()
            || text == self.last_brief
            || text == self.last_markdown
        {
            return Ok(None);
        }
        // Never turn a truncated assignment (e.g. losing a final negation)
        // into an approvable instruction.
        if text.chars().count() > 4096 || t.peer_id.len() > 256 {
            return Err("Turn too long; split it at the source".into());
        }
        t.text = text.to_owned();
        t.speaker_name = clip(&t.speaker_name, 96);
        let query = self.wake.is_query(&t.text);
        let wake = query && self.wake.accept(t.elapsed_secs);
        let request = wake.then(|| AdvisorRequest::GiveOpinion {
            requester_name: t.speaker_name.clone(),
            custom_prompt: Some(t.text.clone()),
            include_screen_context: false,
        });
        self.sequence += 1;
        self.memory.record(
            t,
            query,
            format!("{:016x}-{}", self.session_nonce, self.sequence),
        );
        if let Some(request) = request {
            on_wake();
            return self.request(request).await.map(Some);
        }
        Ok(None)
    }

    pub async fn request(&mut self, request: AdvisorRequest) -> Result<AdvisorReply, String> {
        if self.ended {
            return Err("Meeting ended".into());
        }
        let _response = self.presence.awaken();
        let m = &self.memory;
        let (audience, text) = match request {
            AdvisorRequest::CatchMeUp {
                requester_peer_id, ..
            } => {
                if requester_peer_id.trim().is_empty() {
                    return Err("A private recipient is required".into());
                }
                (
                    ReplyAudience::Private {
                        peer_id: requester_peer_id,
                    },
                    advisor::catch_up(m),
                )
            }
            AdvisorRequest::GiveOpinion {
                requester_name,
                custom_prompt,
                include_screen_context,
            } => {
                let prompt = custom_prompt.map(|s| clip(&s, 2048));
                let context = AdviceContext {
                    requester_name: &requester_name,
                    prompt: prompt.as_deref(),
                    topic: &m.current_topic,
                    key_points: &m.key_points,
                    decisions: &m.decisions,
                    open_questions: &m.open_questions,
                    screen: m.screen.as_ref().filter(|_| include_screen_context),
                };
                (ReplyAudience::Room, self.backend.advise(context).await?)
            }
        };
        let reply = AdvisorReply {
            audience,
            spoken_brief: clip(&text.spoken_brief, 120),
            detailed_markdown: clip(&text.detailed_markdown, 12000),
        };
        if reply.audience == ReplyAudience::Room {
            self.last_brief.clone_from(&reply.spoken_brief);
            self.last_markdown.clone_from(&reply.detailed_markdown);
        }
        Ok(reply)
    }

    /// On Welcome send the returned muted state. Chat replies are delivered
    /// separately so the host can choose text, TTS or local-only rendering.
    pub async fn observe_signal(
        &mut self,
        signal: &ServerSignalMsg,
        elapsed_secs: u64,
    ) -> Result<SignalOutcome, String> {
        let mut out = SignalOutcome::default();
        if self.ended {
            return Ok(out);
        }
        match signal {
            ServerSignalMsg::Welcome {
                self_peer_id,
                meeting,
                ..
            } => {
                if meeting.meeting_id != self.room_id {
                    return Err("Unexpected room".into());
                }
                self.self_peer_id.clone_from(self_peer_id);
                if self.memory.current_topic.is_empty() {
                    self.memory.current_topic = clip(&meeting.title, 100);
                }
                out.send = Some(ClientSignalMsg::UpdateMediaState {
                    audio_muted: true,
                    video_muted: true,
                    screen_sharing: false,
                });
            }
            ServerSignalMsg::ChatBroadcast {
                sender_peer_id,
                sender_name,
                text,
                ..
            } => {
                out.reply = self
                    .ingest_chat(ChatTurn {
                        sender_peer_id: sender_peer_id.clone(),
                        sender_name: sender_name.clone(),
                        text: text.clone(),
                        elapsed_secs,
                    })
                    .await?;
            }
            ServerSignalMsg::MeetingEnded { .. } => {
                self.ended = true;
                self.set_listening(false);
            }
            _ => {}
        }
        Ok(out)
    }
}

#[derive(Default)]
pub struct SignalOutcome {
    pub send: Option<ClientSignalMsg>,
    pub reply: Option<AdvisorReply>,
}
fn pending<'a>(
    m: &'a mut RollingMeetingMemory,
    id: &str,
) -> Result<&'a mut AgentTaskProposal, String> {
    m.proposals
        .iter_mut()
        .find(|p| p.proposal_id == id && p.status == ProposalStatus::PendingApproval)
        .ok_or_else(|| "Proposal is not pending in this meeting".to_owned())
}

#[cfg(test)]
mod tests;
