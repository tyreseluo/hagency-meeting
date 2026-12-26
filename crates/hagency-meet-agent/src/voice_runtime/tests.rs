use super::*;
use crate::{AdviceContext, AdvisorText, AgentPresenceMode, DispatchReceipt, TaskDispatchSink};
use fluxrtc_agent::{AudioRoute, PaceError, TurnStep};
use fluxrtc_proto::{CodecKind, PacedAudioChunk, ScopeEpoch, VoiceScope};
use std::{sync::Mutex, time::Duration};

fn key(private: bool) -> StreamKey {
    StreamKey {
        source: PeerKey::new(5, 3),
        epoch: ScopeEpoch(7),
        private,
    }
}

fn pacer(private: bool) -> PacedAudioInjector {
    let scope = if private {
        VoiceScope::EarPiece {
            agent_id: "bot".into(),
            owner_peer_id: "alice".into(),
            owner_device_id: Some("phone".into()),
            scope_epoch: key(true).epoch,
        }
    } else {
        VoiceScope::Public
    };
    PacedAudioInjector::new(
        AudioRoute {
            room_id: "room".into(),
            agent_id: "bot".into(),
            owner_peer_id: "alice".into(),
            target_scope: scope,
            codec: CodecKind::Opus,
        },
        Tick::ZERO,
        500,
        32,
    )
    .unwrap()
}

fn companion(private: bool) -> FluxVoiceCompanion {
    FluxVoiceCompanion::new(
        MeetingAgentSession::new("room", "bot"),
        key(private),
        pacer(private),
    )
    .unwrap()
}

fn block(n: u64, private: bool, voiced: bool) -> PcmFrame10ms {
    let mut f = PcmFrame10ms {
        source_peer: key(private).source,
        is_private: private,
        scope_epoch: key(private).epoch,
        turn_id: TurnId(1),
        pts_us: n * 10_000,
        ..Default::default()
    };
    if voiced {
        f.samples = std::array::from_fn(|i| if i % 40 < 20 { 3500 } else { -3500 });
    }
    f
}

fn chunk(n: u8) -> PacedAudioChunk {
    PacedAudioChunk {
        room_id: "room".into(),
        source_agent_id: "bot".into(),
        target_scope: VoiceScope::Public,
        codec: CodecKind::Opus,
        turn_id: TurnId(1),
        samples_per_frame: 960,
        payload: vec![n],
    }
}

fn transcript(text: &str) -> TranscriptTurn {
    TranscriptTurn {
        peer_id: "alice".into(),
        speaker_name: "Alice".into(),
        text: text.into(),
        elapsed_secs: 45,
    }
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(2)
}

#[test]
fn invalid_room_or_private_output_rejected() {
    for (room, k, private) in [
        ("other", key(false), false),
        ("room", key(true), false),
        ("room", key(false), true),
        (
            "room",
            StreamKey {
                epoch: ScopeEpoch(8),
                ..key(true)
            },
            true,
        ),
    ] {
        assert!(matches!(
            FluxVoiceCompanion::new(MeetingAgentSession::new(room, "bot"), k, pacer(private)),
            Err(TurnError::WrongStream)
        ));
    }
}

#[test]
fn scopes_and_generations_do_not_share_pre_roll() {
    for private in [true, false] {
        let mut c = companion(private);
        let mut tx = c.audio.bind_input(4).unwrap();
        let f = block(0, private, false);
        for foreign in [
            block(0, !private, false),
            PcmFrame10ms {
                scope_epoch: ScopeEpoch(8),
                ..f
            },
            PcmFrame10ms {
                source_peer: PeerKey::new(5, 2),
                ..f
            },
        ] {
            assert_eq!(tx.try_push_frame(foreign), SendOutcome::ScopeRevoked);
            assert_eq!(
                c.audio
                    .push_frame(foreign, None, Tick::ZERO, |_| panic!())
                    .unwrap_err(),
                TurnError::WrongStream
            );
        }
        assert_eq!(
            tx.try_push_frame(PcmFrame10ms {
                turn_id: TurnId(2),
                ..f
            }),
            SendOutcome::Expired
        );
        let onset = block(1, private, true);
        assert_eq!(tx.try_push_frame(onset), SendOutcome::Queued);
        let mut out = Vec::new();
        c.audio
            .process_next(None, Tick(1), |b| out.push(b))
            .unwrap();
        assert_eq!(out, [onset]);
    }
}

#[test]
fn full_pre_roll_and_exact_onset_through_bounded_bus() {
    let mut c = companion(false);
    let mut tx = c.audio.bind_input(41).unwrap();
    for n in 0..42 {
        let result = tx.try_push_frame(block(n, false, n == 40));
        assert_eq!(
            result,
            if n < 41 {
                SendOutcome::Queued
            } else {
                SendOutcome::QueueFull
            }
        );
    }
    assert_eq!(tx.gap_frames(), 1);
    let mut out = Vec::new();
    for i in 0..41 {
        let event = c
            .audio
            .process_next(None, Tick(1234), |b| out.push(b))
            .unwrap()
            .unwrap();
        assert_eq!(
            event.step,
            if i == 40 {
                TurnStep::SpeechStart
            } else {
                TurnStep::Idle
            }
        );
    }
    assert_eq!(out.len(), 31);
    assert_eq!(out[0], block(10, false, false));
    assert_eq!(out[30], block(40, false, true));
    assert!(c
        .audio
        .process_next(None, Tick(1234), |_| panic!())
        .unwrap()
        .is_none());
}

#[test]
fn paced_tts_rechecks_gains_and_drops_stale_generation_on_same_tick() {
    let mut c = companion(false);
    let turn = c.audio.turn();
    let mut mic = c.audio.bind_input(2).unwrap();
    let tts = c.audio.start_tts(&turn).unwrap();
    for i in 0..8 {
        tts.try_push_chunk(chunk(i)).unwrap();
    }
    let issued = c.audio.poll_audio(Tick::ZERO).unwrap();
    for i in 0..2 {
        assert_eq!(
            mic.try_push_frame(block(i, false, true)),
            SendOutcome::Queued
        );
    }
    let now = Tick(19_000);
    c.audio.process_next(None, now, |_| panic!()).unwrap();
    assert_eq!(issued.playback().unwrap().1, 0.15);
    let mut out = Vec::new();
    let event = c
        .audio
        .process_next(None, now, |b| out.push(b))
        .unwrap()
        .unwrap();
    assert_eq!(event.step, TurnStep::BargeInInterrupt);
    assert_eq!(event.notice.unwrap().detected_at, now);
    assert_eq!(out.len(), 2);
    assert!(out.iter().all(|b| b.turn_id == TurnId(2)));
    assert_eq!(c.audio.injector().queued(), 0);
    assert_eq!(c.audio.injector().metrics().purged, 7);
    assert!(issued.playback().is_none());
    assert_eq!(tts.try_push_chunk(chunk(9)), Err(PaceError::StaleTurn));
    assert_eq!(
        mic.try_push_frame(block(2, false, true)),
        SendOutcome::Expired
    );
    assert!(matches!(
        c.audio.start_tts(&turn),
        Err(TurnError::Cancelled)
    ));
    assert_eq!(c.audio.finish_turn(&turn), Err(TurnError::Cancelled));
}

#[test]
fn paced_packets_follow_absolute_clock_and_normal_finish_rejects_old_producer() {
    let mut c = companion(false);
    let turn = c.audio.turn();
    let tts = c.audio.start_tts(&turn).unwrap();
    for i in 0..6 {
        tts.try_push_chunk(chunk(i)).unwrap();
    }
    for n in 0..4 {
        let now = Tick(1_999_999 + n * 20_000);
        let p = c.audio.poll_audio(now).unwrap();
        assert_eq!(p.playback().unwrap().0.payload, [n as u8]);
        assert_eq!(p.rtp_timestamp, 500 + (99 + n as u32) * 960);
        assert!(c.audio.poll_audio(now.saturating_add_us(19_999)).is_none());
    }
    assert_eq!(c.audio.finish_turn(&turn), Ok(TurnId(2)));
    assert_eq!(tts.try_push_chunk(chunk(6)), Err(PaceError::StaleTurn));
    assert_eq!(c.audio.injector().queued(), 0);
}

#[test]
fn whisper_output_stays_owner_bound_and_revocation_is_terminal() {
    let mut c = companion(true);
    let turn = c.audio.turn();
    let mut tx = c.audio.bind_input(2).unwrap();
    let tts = c.audio.start_tts(&turn).unwrap();
    assert_eq!(tts.try_push_chunk(chunk(0)), Err(PaceError::WrongRoute));
    let private = PacedAudioChunk {
        target_scope: c.audio.injector().route().target_scope.clone(),
        ..chunk(0)
    };
    tts.try_push_chunk(private).unwrap();
    let packet = c.audio.poll_audio(Tick::ZERO).unwrap();
    assert!(packet.playback().is_some());
    c.audio.revoke(Tick(500));
    assert!(!turn.token().is_current());
    assert!(packet.playback().is_none());
    assert_eq!(
        tx.try_push_frame(block(2, true, false)),
        SendOutcome::ScopeRevoked
    );
    assert!(matches!(c.audio.bind_input(4), Err(TurnError::Cancelled)));
}

#[tokio::test]
async fn scoped_final_transcripts_keep_whisper_replies_private() {
    let mut private = companion(true);
    let mut public = companion(false);
    let turn = private.audio.turn();
    let request = transcript("@参谋 请给些建议？");
    assert!(public
        .advisor
        .ingest_transcript(&turn, request.clone(), deadline())
        .await
        .is_err());
    assert!(public.advisor.memory().turns.is_empty());
    let other = TranscriptTurn {
        peer_id: "bob".into(),
        ..request.clone()
    };
    assert!(private
        .advisor
        .ingest_transcript(&turn, other, deadline())
        .await
        .is_err());
    let reply = private
        .advisor
        .ingest_transcript(&turn, request.clone(), deadline())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        reply.audience,
        ReplyAudience::Private {
            peer_id: "alice".into()
        }
    );
    assert!(reply.public_signal().is_none());
    let public_reply = public
        .advisor
        .ingest_transcript(&public.audio.turn(), request, deadline())
        .await
        .unwrap()
        .unwrap();
    assert!(public_reply.public_signal().is_some());
    private.audio.finish_turn(&turn).unwrap();
    assert!(private
        .advisor
        .ingest_transcript(&turn, transcript("late"), deadline())
        .await
        .is_err());
    assert_eq!(private.advisor.memory().turns.len(), 1);
}

struct Blocked;
impl AdvisorBackend for Blocked {
    async fn advise(&self, _: AdviceContext<'_>) -> Result<AdvisorText, String> {
        std::future::pending().await
    }
}

#[tokio::test]
async fn speech_cancels_pending_hagency_advice() {
    let mut c = FluxVoiceCompanion::new(
        MeetingAgentSession::with_backend("room", "bot", Blocked),
        key(false),
        pacer(false),
    )
    .unwrap();
    let presence = c.advisor.presence();
    let turn = c.audio.turn();
    let _producer = c.audio.start_tts(&turn).unwrap();
    let mut reply = Box::pin(c.advisor.ingest_transcript(
        &turn,
        transcript("Claude, what do you think?"),
        deadline(),
    ));
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(std::future::Future::poll(reply.as_mut(), &mut cx).is_pending());
    assert_eq!(presence.mode(), AgentPresenceMode::AwakenedAdvisor);
    for n in 0..2 {
        c.audio
            .push_frame(block(n, false, true), None, Tick(7), |_| {})
            .unwrap();
    }
    assert!(reply.await.unwrap_err().contains("Cancelled"));
    assert_eq!(presence.mode(), AgentPresenceMode::ShadowListener);
}

#[test]
fn measure_synchronous_barge_in_with_full_encoder_queue() {
    let mut timings = Vec::new();
    for _ in 0..128 {
        let mut c = companion(false);
        let tx = c.audio.start_tts(&c.audio.turn()).unwrap();
        for j in 0..32 {
            tx.try_push_chunk(chunk(j)).unwrap();
        }
        let packet = c.audio.poll_audio(Tick::ZERO).unwrap();
        c.audio
            .push_frame(block(0, false, true), None, Tick(7), |_| {})
            .unwrap();
        let next = block(1, false, true);
        let start = Instant::now();
        let step = c.audio.push_frame(next, None, Tick(7), |_| {}).unwrap();
        assert!(packet.playback().is_none());
        timings.push(start.elapsed());
        assert_eq!(step.step, TurnStep::BargeInInterrupt);
        assert_eq!(c.audio.injector().metrics().purged, 31);
    }
    // Report hardware-dependent timing separately from correctness.
    timings.sort_unstable();
    eprintln!(
        "128 cuts including VAD, queue swap, ring reset and playback check: p50 {:?}, p99 {:?}",
        timings[63], timings[126]
    );
}

#[derive(Default, Clone)]
struct Recorder(Arc<Mutex<Vec<AgentTaskProposal>>>);
impl TaskDispatchSink for Recorder {
    fn dispatch(&self, task: &AgentTaskProposal) -> Result<DispatchReceipt, String> {
        self.0.lock().unwrap().push(task.clone());
        Ok(DispatchReceipt {
            delivery_id: "delivery-1".into(),
        })
    }
}

async fn with_task() -> (
    FluxVoiceCompanion,
    Recorder,
    ActionProposal,
    ActionApprovalDecision,
) {
    let sink = Recorder::default();
    let mut meeting = MeetingAgentSession::new("room", "bot");
    meeting.set_dispatch_sink(sink.clone());
    let mut c = FluxVoiceCompanion::new(meeting, key(false), pacer(false)).unwrap();
    assert!(c
        .advisor
        .ingest_transcript(
            &c.audio.turn(),
            transcript("请 @Muse 负责生成活动海报"),
            deadline()
        )
        .await
        .unwrap()
        .is_none());
    let task = &c.advisor.memory().proposals[0];
    let proposal = c
        .advisor
        .propose_task(&task.proposal_id, Tick(100), Tick(1))
        .unwrap();
    assert_eq!(proposal.owner_peer_id, "alice");
    assert_eq!(proposal.status, ActionProposalStatus::Pending);
    assert_eq!(proposal.payload_json, serde_json::to_string(task).unwrap());
    let d = ActionApprovalDecision {
        proposal_id: proposal.proposal_id.clone(),
        room_id: "room".into(),
        approver_peer_id: "alice".into(),
        expected_version: proposal.version,
        expected_payload_sha256: proposal.payload_sha256.clone(),
        approved: true,
        decided_at_us: 2,
    };
    assert!(sink.0.lock().unwrap().is_empty());
    (c, sink, proposal, d)
}

#[tokio::test]
async fn authenticated_gate_dispatches_original_task_once_and_replays_receipt() {
    let (mut c, sink, _, d) = with_task().await;
    let original = c.advisor.memory().proposals[0].clone();
    let receipt = c.advisor.decide_task("alice", &d, Tick(3)).unwrap();
    assert_eq!(receipt.dispatch_id.as_deref(), Some("delivery-1"));
    assert_eq!(
        c.advisor.decide_task("alice", &d, Tick(4)).unwrap(),
        receipt
    );
    assert_eq!(&*sink.0.lock().unwrap(), &[original]);
    assert_eq!(
        c.advisor.memory().proposals[0].status,
        ProposalStatus::Dispatched
    );
}

#[tokio::test]
async fn forged_stale_and_expired_decisions_cannot_dispatch() {
    let (mut c, sink, p, mut d) = with_task().await;
    assert_eq!(
        c.advisor.decide_task("mallory", &d, Tick(3)),
        Err(GateError::Unauthorized)
    );
    d.expected_payload_sha256.clear();
    assert_eq!(
        c.advisor.decide_task("alice", &d, Tick(3)),
        Err(GateError::WrongDigest)
    );
    d.expected_payload_sha256 = p.payload_sha256;
    let fresh = c
        .advisor
        .propose_task(&d.proposal_id, Tick(101), Tick(3))
        .unwrap();
    assert_eq!(
        c.advisor.decide_task("alice", &d, Tick(4)),
        Err(GateError::WrongVersion)
    );
    d.expected_version = fresh.version;
    assert_eq!(
        c.advisor.decide_task("alice", &d, Tick(101)),
        Err(GateError::Expired)
    );
    assert!(sink.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn dismissal_or_scope_revocation_prevents_dispatch() {
    let (mut c, sink, _, mut d) = with_task().await;
    d.approved = false;
    let receipt = c.advisor.decide_task("alice", &d, Tick(4)).unwrap();
    assert_eq!(receipt.status, ActionProposalStatus::Dismissed);
    assert_eq!(
        c.advisor.memory().proposals[0].status,
        ProposalStatus::Dismissed
    );
    d.approved = true;
    assert_eq!(
        c.advisor.decide_task("alice", &d, Tick(5)),
        Err(GateError::Conflict)
    );
    assert!(sink.0.lock().unwrap().is_empty());
    let (mut c, sink, _, d) = with_task().await;
    c.audio.revoke(Tick(4));
    assert_eq!(
        c.advisor.decide_task("alice", &d, Tick(5)),
        Err(GateError::Unauthorized)
    );
    assert!(sink.0.lock().unwrap().is_empty());
}
