# Hagency meeting advisor

One `MeetingAgentSession` owns one meeting. The default backend works locally. It consumes finalized text turns and optional shared-screen summaries. It never opens audio devices, uploads frames, or contacts a model on its own.

## Joining and observing

1. Create `MeetingAgentSession::new(meeting_id, agent_peer_id)`. Use the meeting ID from the server. On a dedicated observer socket send `MeetingAgentSession::auth(session_ticket)`, then pass each event to `observe_signal(&event, elapsed_secs).await`. Forward `SignalOutcome.send` on that socket. Welcome checks the meeting ID, binds the assigned peer ID and requests muted audio, muted video and no sharing. Do not forward this media update on a human's socket.
2. For an embedded assistant feed `ingest_chat(ChatTurn)` directly instead of observing the same chat twice. Feed ASR through `ingest_transcript(TranscriptTurn)`. Use the same meeting-relative clock in seconds for both. Exclude synthesized audio from ASR. Set or clear the current shared-screen title/OCR via `set_screen_context(Some(hint))` or `None`.
3. A reply is optional. Send only `reply.public_signal()` to the room, if present. For room speech use `spoken_brief` (at most 120 Unicode characters). Render `detailed_markdown` locally. The room message falls back to the brief above 4096 bytes. Private replies go exclusively to the authenticated requester, never to room audio, room chat or the public timeline.
4. Use `set_listening(false)` to pause ingestion and clear the screen hint. Explicit requests can still use existing memory. Drop the session when leaving. Discard late callbacks for that session.

The default wake aliases require direct address and question or advice intent. Use `set_wake_detector(WakeDetector::new(["Claude","参谋"], 12))` to replace them and set cooldown seconds. `request(AdvisorRequest::GiveOpinion { requester_name, custom_prompt, include_screen_context })` bypasses passive wake detection. `request(AdvisorRequest::CatchMeUp { requester_peer_id, requester_name })` always generates a local private recap. Clone `presence()` before awaiting requests to observe `mode()` during generation. Errors and cancellation restore shadow mode.

## Context and model

`memory()` retains 200 turns, up to 32 entries per summary category, and up to 64 proposals. Split turns over 4096 characters before ingestion. Pending tasks take precedence at capacity. With 64 pending tasks new tasks are skipped until a slot opens. Detection uses conservative keyword rules, so participants should check the original quotation, target, and scope of every suggestion.

For an opt-in OpenAI-compatible model, pass `HttpLlmAdvisorBackend { client, endpoint, model }` to `MeetingAgentSession::with_backend`. Implement `AdvisorModelClient::post_json` using the host's approved authenticated transport. Feature `http` also implements it for `reqwest::Client` with no default TLS provider. The host supplies TLS and credentials for HTTPS. Model requests contain the topic, recent points, decisions, questions, prompt and only explicitly requested screen context. Automatic mentions omit screen context. Model output cannot create or approve tasks.

## Task delivery

Install `set_dispatch_sink(MatrixAndWebhookDispatcher::new(deliver))` or a custom `TaskDispatchSink`. The synchronous callback receives a `DispatchPayload` containing Matrix `m.text` content with structured `org.hagency.meeting.task` and the equivalent `webhook_json`. Resolve the target through the host's authorized agent registry. The callback owns transport, authorization and deduplication by `proposal_id`. Run delivery off the UI thread and return `DispatchReceipt { delivery_id }` only after acknowledgement.

Call `approve_proposal(&id)` only for a human approval from the current room. A failed delivery stays pending for explicit retry. Completed or dismissed IDs cannot dispatch again. Use `dismiss_proposal(&id)` to ignore a suggestion. There is no automatic dispatch on ingestion or model output.

## Native FluxRTC voice

The crate re-exports `fluxrtc_agent` and `fluxrtc_proto`. Use one `FluxVoiceCompanion::new(meeting, key, pacer)` per authorized source and scope. Install the Hagency task sink on the meeting before transferring ownership. The host verifies the grant and maps the authenticated publisher to the generational peer key. Create a fresh session, encoder and pacer on a scope change. A public stream uses public output. A whisper requires an ear piece bound to the owner, agent and matching scope epoch.

1. Move `companion.audio` and `companion.advisor` to separate workers. On the control path, call `audio.bind_input(64)`. Send that producer to the microphone thread. Feed `try_push_frame` with 160 mono i16 samples per 10 ms block, including a distinct capture timestamp for each half of a 20 ms packet. Monitor `gap_frames()` for overflow.
2. Call `audio.process_next(partial, now, emit)` on the audio worker. Hosts with an existing capture queue can use `audio.push_frame` directly. Reserve ASR space for the 30 preceding blocks plus onset. Use monotonic microsecond ticks for processing and playback. After a barge-in, retain the emitted onset under the new turn and rebind the input producer.
3. Associate ASR work with `audio.turn()` for the emitted generation. In a time-enabled Tokio runtime, call `advisor.ingest_transcript(&turn, transcript, deadline).await`. It checks stream identity and generation and cancels pending advice on interruption. Private replies stay local. Only send `reply.public_signal()` if present.
4. Call `audio.start_tts(&turn)` for the reply. Use the returned producer for 20 ms encoded chunks tagged with that turn ID. Poll `audio.poll_audio(now)` at `audio.injector().next_deadline()`. At the final mixer call `packet.playback()`, discard invalid packets and apply the current duck gain. After final playback call `audio.finish_turn(&turn)` and rebind capture. On grant expiry or meeting end call `audio.revoke(now)`.
5. For a pending task in `advisor.memory().proposals`, present the snapshot from `advisor.propose_task(id, expires_at, now)` to the owner. Pass the authenticated connection identity, human decision and server time to `advisor.decide_task`. The gate checks room, identity, version, payload digest and expiration before the existing task router delivers the approved snapshot. Replays share the original result, including ambiguous delivery errors. The host owns durable delivery deduplication across restarts.
