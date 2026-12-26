use super::*;
use serde_json::{json, Value};
use std::sync::Mutex;

fn speech(text: &str, elapsed_secs: u64) -> TranscriptTurn {
    TranscriptTurn {
        peer_id: "t".into(),
        speaker_name: "Tyrese".into(),
        text: text.into(),
        elapsed_secs,
    }
}
fn chat(text: &str, elapsed_secs: u64) -> ChatTurn {
    ChatTurn {
        sender_peer_id: "a".into(),
        sender_name: "Alice".into(),
        text: text.into(),
        elapsed_secs,
    }
}
fn screen() -> ScreenContextHint {
    ScreenContextHint {
        presenter_name: "Alice".into(),
        title_or_ocr_summary: "新版预览".into(),
        width: 1920,
        height: 1080,
    }
}
fn advice(include_screen_context: bool) -> AdvisorRequest {
    AdvisorRequest::GiveOpinion {
        requester_name: "Alice".into(),
        custom_prompt: Some("架构风险".into()),
        include_screen_context,
    }
}
fn recap() -> AdvisorRequest {
    AdvisorRequest::CatchMeUp {
        requester_peer_id: "late".into(),
        requester_name: "Bob".into(),
    }
}

#[test]
fn only_direct_questions_wake_the_advisor() {
    let detector = WakeDetector::default();
    for text in [
        "Claude 你根据我们的会议能给出一些什么意见吗",
        "@参谋 刚才方案有什么风险",
        "Claude, what do you think?",
        "AI参谋请分析",
        "智能体你怎么看",
        "Agent, any suggestions",
        "@CLAUDE 如何推进",
        "请问参谋，你怎么看",
    ] {
        assert!(detector.is_query(text), "{text}");
    }
    for text in [
        "Claude 今天参会",
        "有人用过 Claude 吗？",
        "subagent 怎么用",
        "agentic AI?",
        "@Claude 不用回答好吗",
        "Claude 的报价是多少？",
        "Claude API 怎么部署？",
        "我们安排智能体做海报吗",
    ] {
        assert!(!detector.is_query(text), "{text}");
    }
    let mut detector = WakeDetector::new(["@松鼠"], 5);
    assert!(!detector.detect("me", "me", "@松鼠 如何推进", 0));
    assert!(!detector.detect("me", "u", "@Claude 如何推进", 0));
    assert!(detector.detect("me", "u", "@松鼠 如何推进", 1));
    assert!(!detector.detect("me", "v", "@松鼠 如何推进", 5));
    assert!(detector.detect("me", "v", "@松鼠 如何推进", 6));
}

#[tokio::test]
async fn silent_chatter_echo_filter_and_room_scoped_cooldown() {
    let mut session = MeetingAgentSession::new("room", "bot");
    assert_eq!(session.mode(), AgentPresenceMode::ShadowListener);
    assert!(session
        .ingest_chat(chat("大家好", 0))
        .await
        .unwrap()
        .is_none());
    let mut echo = speech("@参谋 怎么办", 0);
    echo.peer_id = "bot".into();
    assert!(session.ingest_transcript(echo).await.unwrap().is_none());
    assert_eq!(session.memory().turns.len(), 1);
    let response = session
        .ingest_transcript(speech("Claude 你根据我们的会议能给出一些什么意见吗", 1))
        .await
        .unwrap()
        .unwrap();
    assert!(response.spoken_brief.chars().count() <= 120);
    assert!(matches!(
        response.public_signal(),
        Some(ClientSignalMsg::ChatMessage { .. })
    ));
    assert_eq!(session.mode(), AgentPresenceMode::ShadowListener);
    let ask = chat("@参谋 刚才方案有什么风险", 3);
    assert!(session.ingest_chat(ask.clone()).await.unwrap().is_none());
    let mut other = MeetingAgentSession::new("room2", "bot");
    assert!(other.ingest_chat(ask).await.unwrap().is_some());
    assert!(session
        .ingest_chat(chat(&response.detailed_markdown, 25))
        .await
        .unwrap()
        .is_none());
    assert!(session
        .ingest_chat(chat("Claude, what do you think?", 26))
        .await
        .unwrap()
        .is_some());
    session.set_listening(false);
    session.set_screen_context(Some(screen()));
    assert!(session
        .ingest_chat(chat("@参谋 怎么做？", 48))
        .await
        .unwrap()
        .is_none());
    assert!(session.memory().screen.is_none());
    assert_eq!(session.memory().turns.len(), 4);
}

#[tokio::test]
async fn memory_and_private_recap_survive_turn_eviction() {
    let mut s = MeetingAgentSession::new("room", "bot");
    s.ingest_transcript(speech("议题：API 迁移", 0))
        .await
        .unwrap();
    s.ingest_transcript(speech("尚未决定上线时间", 1))
        .await
        .unwrap();
    s.ingest_transcript(speech("我们决定先在内网灰度", 62))
        .await
        .unwrap();
    s.ingest_chat(chat("风险是高峰延迟", 66)).await.unwrap();
    for i in 67..290 {
        s.ingest_chat(chat(&format!("样本 {i}"), i)).await.unwrap();
    }
    let m = s.memory();
    assert_eq!(m.current_topic, "API 迁移");
    assert_eq!(m.turns.len(), 200);
    assert_eq!(m.key_points.len(), 32);
    assert_eq!(m.decisions.len(), 1);
    assert_eq!(m.decisions[0].elapsed_secs, 62);
    assert_eq!(m.decisions[0].speaker_name, "Tyrese");
    assert_eq!(m.open_questions, ["尚未决定上线时间", "风险是高峰延迟"]);
    s.set_screen_context(Some(screen()));
    let private = s.request(recap()).await.unwrap();
    assert_eq!(
        private.audience,
        ReplyAudience::Private {
            peer_id: "late".into()
        }
    );
    assert!(private.public_signal().is_none());
    assert_eq!(
        private
            .detailed_markdown
            .lines()
            .filter(|s| s.starts_with("- "))
            .count(),
        3
    );
    for quote in [
        "API 迁移",
        "Tyrese",
        "01:02",
        "Alice",
        "新版预览",
        "内网灰度",
    ] {
        assert!(private.detailed_markdown.contains(quote));
    }
    let response = s.request(advice(true)).await.unwrap();
    for quote in ["高峰延迟", "P95", "1920×1080", "内网灰度"] {
        assert!(response.detailed_markdown.contains(quote));
    }
    assert!(!s
        .request(advice(false))
        .await
        .unwrap()
        .detailed_markdown
        .contains("新版预览"));
}

#[tokio::test]
async fn proposal_routing_is_grounded_and_rejects_negations_and_ambiguity() {
    let mut s = MeetingAgentSession::new("room", "bot");
    for text in [
        "Muse 是做什么的",
        "请不要让 Grok 调研",
        "WorkBuddy 能修一下吗",
        "我们已经让 Muse 做了海报",
        "请做一个调研海报",
        "请 @Muse 和 @WorkBuddy 做一下",
        "请问能让 WorkBuddy 提个PR 吗？",
    ] {
        s.ingest_transcript(speech(text, 10)).await.unwrap();
    }
    assert!(s.memory().proposals.is_empty());
    for (text, target) in [
        ("请 Muse 做一张海报", AgentTarget::Muse),
        ("让 Grok Bot 盯一下竞品", AgentTarget::GrokBot),
        ("Work Buddy 修一下登录问题", AgentTarget::WorkBuddy),
        (
            "请 @Aster 跟进文案",
            AgentTarget::HagencyAgent("Aster".into()),
        ),
        ("请改代码，提个PR", AgentTarget::WorkBuddy),
        ("请整理一下情报", AgentTarget::GrokBot),
        ("请出一版设计稿", AgentTarget::Muse),
    ] {
        assert!(s
            .ingest_transcript(speech(text, 222))
            .await
            .unwrap()
            .is_none());
        let p = s.memory().proposals.last().unwrap();
        assert_eq!(p.target, target);
        assert_eq!(p.instruction, text);
        assert_eq!(p.source_quote, text);
        assert_eq!(p.meta(), "03:42 · Tyrese");
        assert_eq!(p.status, ProposalStatus::PendingApproval);
    }
    s.ingest_transcript(speech("请出一版设计稿", 223))
        .await
        .unwrap();
    assert_eq!(s.memory().proposals.len(), 7);
}

#[tokio::test]
async fn dispatch_requires_approval_retries_errors_and_never_replays_a_receipt() {
    let mut s = MeetingAgentSession::new("room", "bot");
    let sent = Arc::new(Mutex::new(Vec::new()));
    let captured = sent.clone();
    s.set_dispatch_sink(MatrixAndWebhookDispatcher::new(move |payload| {
        let mut calls = captured.lock().unwrap();
        calls.push(payload);
        if calls.len() == 1 {
            Err("offline".into())
        } else {
            Ok(DispatchReceipt {
                delivery_id: "evt".into(),
            })
        }
    }));
    s.ingest_chat(chat("请 Muse 起草文案", 16)).await.unwrap();
    s.ingest_chat(chat("请 WorkBuddy 修一下", 17))
        .await
        .unwrap();
    let id = s.memory().proposals[0].proposal_id.clone();
    let other = s.memory().proposals[1].proposal_id.clone();
    s.dismiss_proposal(&other).unwrap();
    assert!(s.approve_proposal(&other).is_err());
    assert!(s.approve_proposal("forged").is_err());
    assert!(sent.lock().unwrap().is_empty());
    assert_eq!(s.approve_proposal(&id).unwrap_err(), "offline");
    assert_eq!(
        s.memory().proposals[0].status,
        ProposalStatus::PendingApproval
    );
    assert_eq!(s.approve_proposal(&id).unwrap().delivery_id, "evt");
    assert!(s.approve_proposal(&id).is_err());
    assert_eq!(s.memory().proposals[0].status, ProposalStatus::Dispatched);
    let calls = sent.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].webhook_json["proposal_id"], id);
    assert_eq!(calls[1].webhook_json["source"]["quote"], "请 Muse 起草文案");
    assert_eq!(
        calls[1].webhook_json,
        calls[1].matrix_content["org.hagency.meeting.task"]
    );
    assert_eq!(calls[1].matrix_content["msgtype"], "m.text");
}

struct MockModel;
impl AdvisorModelClient for MockModel {
    async fn post_json(&self, endpoint: &str, body: Value) -> Result<Value, String> {
        assert_eq!(endpoint, "local");
        let evidence: Value =
            serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
        assert!(evidence["screen"].is_null());
        let content =
            json!({"spoken_brief":"字".repeat(300),"detailed_markdown":"**建议**"}).to_string();
        Ok(json!({"choices":[{"message":{"content":content}}]}))
    }
}
#[tokio::test]
async fn model_uses_only_permitted_context_and_limits_unicode_brief() {
    let mut s = MeetingAgentSession::with_backend(
        "room",
        "bot",
        HttpLlmAdvisorBackend {
            client: MockModel,
            endpoint: "local".into(),
            model: "test".into(),
        },
    );
    s.set_screen_context(Some(screen()));
    let reply = s.request(advice(false)).await.unwrap();
    assert_eq!(reply.spoken_brief.chars().count(), 120);
    assert_eq!(reply.detailed_markdown, "**建议**");
    assert!(s.request(recap()).await.unwrap().public_signal().is_none());
}

struct Pending;
impl AdvisorBackend for Pending {
    async fn advise(&self, c: AdviceContext<'_>) -> Result<AdvisorText, String> {
        if c.screen.is_some() {
            return Err("offline".into());
        }
        std::future::pending().await
    }
}
#[tokio::test]
async fn failed_or_cancelled_generation_always_returns_to_shadow() {
    let mut s = MeetingAgentSession::with_backend("room", "bot", Pending);
    s.set_screen_context(Some(screen()));
    assert!(s.request(advice(true)).await.is_err());
    assert_eq!(s.mode(), AgentPresenceMode::ShadowListener);
    let presence = s.presence();
    {
        let mut pending = Box::pin(s.request(advice(false)));
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(std::future::Future::poll(pending.as_mut(), &mut cx).is_pending());
        assert_eq!(presence.mode(), AgentPresenceMode::AwakenedAdvisor);
    }
    assert_eq!(presence.mode(), AgentPresenceMode::ShadowListener);
}

#[tokio::test]
async fn signal_runner_joins_muted_uses_server_identity_and_stops_on_end() {
    let mut s = MeetingAgentSession::new("room", "unknown");
    assert!(matches!(
        MeetingAgentSession::auth("ticket".into()),
        ClientSignalMsg::Auth { .. }
    ));
    let welcome = |id: &str| {
        ServerSignalMsg::Welcome{
        self_peer_id:"assigned".into(),participants:vec![],ice_servers:vec![],
        meeting:serde_json::from_value(json!({"meeting_id":id,"title":"Review","meeting_code":"891142937","formatted_code":"891-142-937","host_display_name":"Alice","status":"live","guest_join_policy":"passcode_direct","locked":false,"guest_screen_share_allowed":false,"has_passcode":true,"join_url":"","deep_link_url":"","participant_count":1})).unwrap()
    }
    };
    assert!(s.observe_signal(&welcome("other"), 0).await.is_err());
    let out = s.observe_signal(&welcome("room"), 0).await.unwrap();
    assert!(matches!(
        out.send,
        Some(ClientSignalMsg::UpdateMediaState {
            audio_muted: true,
            video_muted: true,
            screen_sharing: false
        })
    ));
    assert_eq!(s.memory().current_topic, "Review");
    let broadcast = |peer: &str| ServerSignalMsg::ChatBroadcast {
        sender_peer_id: peer.into(),
        sender_name: "Alice".into(),
        text: "@参谋 如何推进？".into(),
        sent_at_ms: 0,
    };
    assert!(s
        .observe_signal(&broadcast("assigned"), 1)
        .await
        .unwrap()
        .reply
        .is_none());
    assert!(s
        .observe_signal(&broadcast("alice"), 2)
        .await
        .unwrap()
        .reply
        .is_some());
    s.observe_signal(
        &ServerSignalMsg::MeetingEnded {
            reason: "bye".into(),
        },
        3,
    )
    .await
    .unwrap();
    assert!(s
        .observe_signal(&broadcast("alice"), 30)
        .await
        .unwrap()
        .reply
        .is_none());
    assert!(s.request(advice(false)).await.is_err());
}

#[test]
fn public_signal_respects_wire_byte_limit_and_keeps_markdown_local() {
    let reply = AdvisorReply {
        audience: ReplyAudience::Room,
        spoken_brief: "简报".into(),
        detailed_markdown: "议".repeat(1500),
    };
    assert!(
        matches!(reply.public_signal(),Some(ClientSignalMsg::ChatMessage{text}) if text=="简报")
    );
    assert_eq!(reply.detailed_markdown.chars().count(), 1500);
}

#[tokio::test]
async fn pending_tasks_are_bounded_and_reopening_cannot_reuse_approval() {
    let mut s = MeetingAgentSession::new("room", "bot");
    for i in 0..70 {
        s.ingest_chat(chat(&format!("请 Muse 做海报 {i}"), i))
            .await
            .unwrap();
    }
    let tasks = &s.memory().proposals;
    assert_eq!(tasks.len(), 64);
    assert_eq!(tasks[0].elapsed_secs, 0);
    let id = tasks[0].proposal_id.clone();
    s.dismiss_proposal(&id).unwrap();
    s.ingest_chat(chat("请 Muse 做海报 70", 70)).await.unwrap();
    assert_eq!(s.memory().proposals.len(), 64);
    assert_eq!(s.memory().proposals.last().unwrap().elapsed_secs, 70);
    let mut other = MeetingAgentSession::new("room", "bot");
    other
        .ingest_chat(chat("请 Muse 做海报 0", 0))
        .await
        .unwrap();
    assert_ne!(other.memory().proposals[0].proposal_id, id);
    assert!(other.dismiss_proposal(&id).is_err());
}
