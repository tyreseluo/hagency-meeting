mod engine;
mod quality;
mod transport;

use crate::NetworkQualitySnapshot;
use arc_swap::ArcSwap;
use engine::Engine;
use quality::QualityReport;
use transport::Transport;

use crate::{audio::OpusFactory, media::MediaBridge, DecodedVideoFrame, RtcClientEvent as Event};
use crossbeam_queue::ArrayQueue;
use futures_util::{SinkExt, StreamExt};
use hagency_meet_proto::{
    ClientSignalMsg as Client, JoinMeetingOutcome, ParticipantSummary, ServerSignalMsg as Server,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use str0m::{Candidate, Input};
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot},
    time::{interval, sleep_until, timeout, MissedTickBehavior},
};
use tokio_tungstenite::{
    connect_async_tls_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
    Connector, MaybeTlsStream, WebSocketStream,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Ui {
    events: ArrayQueue<Event>,
    signals: ArrayQueue<Server>,
    media: Arc<MediaBridge>,
    quality: Arc<ArcSwap<QualityReport>>,
}
impl Ui {
    fn emit(&self, event: Event) {
        self.events.force_push(event);
    }
}

pub struct RtcSessionController {
    ui: Arc<Ui>,
    commands: mpsc::Sender<Client>,
    shutdown: Option<oneshot::Sender<()>>,
}
impl RtcSessionController {
    /// Runs on a dedicated current-thread runtime. Dropping this handle
    /// interrupts even an outstanding WebSocket handshake.
    pub fn start(
        join: JoinMeetingOutcome,
        media: Arc<MediaBridge>,
        opus: Option<OpusFactory>,
    ) -> std::io::Result<Self> {
        let (commands, mut rx) = mpsc::channel(64);
        let (shutdown, stop) = oneshot::channel();
        let ui = Arc::new(Ui {
            events: ArrayQueue::new(128),
            signals: ArrayQueue::new(128),
            media,
            quality: Arc::new(ArcSwap::from_pointee(QualityReport::default())),
        });
        let worker = ui.clone();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        std::thread::Builder::new()
            .name("hagency-rtc".into())
            .spawn(move || {
                let reason = runtime.block_on(async {
                    tokio::select! {
                        _ = stop => "left meeting".to_string(),
                        result = run(join, &worker, &mut rx, opus) => {
                            result.err().map(|e| e.to_string()).unwrap_or_else(|| "closed".into())
                        }
                    }
                });
                worker.media.set_screen_audio_enabled(false);
                worker.quality.store(Arc::new(QualityReport::default()));
                worker.emit(Event::Disconnected { reason });
            })?;
        Ok(Self {
            ui,
            commands,
            shutdown: Some(shutdown),
        })
    }
    /// Opt in to sharing system sound. Stopping a share clears this opt-in.
    pub fn set_screen_audio_enabled(&self, enabled: bool) {
        self.ui.media.set_screen_audio_enabled(enabled);
    }
    /// Supply mono 48 kHz PCM from the platform's system audio capture.
    pub fn push_screen_audio_frame(&self, pcm: &[f32]) {
        self.ui.media.push_screen_audio_frame(pcm);
    }
    pub fn send(&self, msg: Client) -> std::result::Result<(), String> {
        self.commands.try_send(msg).map_err(|e| e.to_string())
    }
    /// Submit the separate host passcode. Read the private HostClaimResult with
    /// `pop_signal`; role changes arrive independently as PeerRoleUpdated.
    pub fn claim_host(&self, host_passcode: impl Into<String>) -> Result<()> {
        self.send(Client::ClaimHost {
            host_passcode: host_passcode.into(),
        })?;
        Ok(())
    }
    /// Request the active presenter's permission. Read the result with `pop_signal`.
    pub fn request_screen_share(&self) -> std::result::Result<(), String> {
        self.send(Client::RequestScreenShare)
    }
    pub fn respond_screen_share_request(
        &self,
        request_id: String,
        approved: bool,
    ) -> std::result::Result<(), String> {
        self.send(Client::RespondScreenShareRequest {
            request_id,
            approved,
        })
    }
    /// Announce a change in recording state. Capture is managed by the host app.
    pub fn set_recording_state(&self, recording: bool) -> std::result::Result<(), String> {
        self.send(Client::SetRecordingState { recording })
    }
    /// Read the last complete stats cycle without draining either UI queue.
    pub fn network_quality(&self) -> NetworkQualitySnapshot {
        self.ui.quality.load().network.clone()
    }
    /// Latest str0m bandwidth estimate in bits/s for all outgoing media combined.
    /// Screen encoders should reserve room for audio and camera traffic. Returns
    /// None when no estimate is available or the session has disconnected.
    pub fn estimated_uplink_bps(&self) -> Option<u64> {
        self.ui.quality.load().estimated_uplink_bps
    }
    /// Project the same complete stats cycle into the FluxRTC schema.
    pub fn flux_network_quality(&self) -> fluxrtc_proto::PeerNetworkSnapshot {
        (&self.ui.quality.load().network).into()
    }
    pub fn pop_event(&self) -> Option<Event> {
        self.ui.events.pop()
    }
    /// Screen share requests and results, recording changes, host notifications
    /// and other signals without a dedicated session event.
    /// PeerMediaUpdated is forwarded only for the local participant so capture
    /// can stop promptly when the server revokes sharing.
    pub fn pop_signal(&self) -> Option<Server> {
        self.ui.signals.pop()
    }
    pub fn pop_frame(&self) -> Option<DecodedVideoFrame> {
        self.ui.media.pop_frame()
    }
    /// Wait until the worker has dropped its media transport and WebSocket.
    pub async fn closed(&self) {
        self.commands.closed().await;
    }
    pub fn stop(&mut self) {
        if let Some(stop) = self.shutdown.take() {
            let _ = stop.send(());
        }
    }
}
impl Drop for RtcSessionController {
    fn drop(&mut self) {
        self.stop()
    }
}

async fn write(
    ws: &mut (impl futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin),
    msg: Client,
) -> Result<()> {
    timeout(
        Duration::from_secs(5),
        ws.send(Message::Text(serde_json::to_string(&msg)?.into())),
    )
    .await??;
    Ok(())
}
async fn read(
    ws: &mut (impl futures_util::Stream<
        Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>,
    > + Unpin),
) -> Result<Server> {
    loop {
        match ws.next().await.ok_or("signaling closed")?? {
            Message::Text(t) => return Ok(serde_json::from_str(&t)?),
            // Tungstenite queues the automatic pong and flushes on the next read.
            Message::Ping(_) => continue,
            Message::Close(_) => return Err("signaling closed".into()),
            _ => {}
        }
    }
}
async fn connect(url: &str, ticket: String) -> Result<Socket> {
    let config = WebSocketConfig::default()
        .max_message_size(Some(512 * 1024))
        .max_frame_size(Some(512 * 1024));
    let tls = Connector::Rustls(Arc::new(crate::api::tls()?));
    let (mut ws, _) = timeout(
        Duration::from_secs(15),
        connect_async_tls_with_config(url, Some(config), true, Some(tls)),
    )
    .await??;
    write(
        &mut ws,
        Client::Auth {
            session_ticket: ticket,
        },
    )
    .await?;
    Ok(ws)
}

async fn run(
    join: JoinMeetingOutcome,
    ui: &Ui,
    rx: &mut mpsc::Receiver<Client>,
    opus: Option<OpusFactory>,
) -> Result<()> {
    let ws = match join {
        JoinMeetingOutcome::Joined {
            ws_url,
            session_ticket,
            ..
        } => connect(&ws_url, session_ticket).await?,
        JoinMeetingOutcome::Waiting {
            ws_url,
            wait_ticket,
            meeting_title,
            ..
        } => {
            ui.emit(Event::WaitingForHost { meeting_title });
            let mut wait = connect(&ws_url, wait_ticket).await?;
            loop {
                match read(&mut wait).await? {
                    Server::Pong { .. } => continue,
                    Server::WaitingRoomDecision {
                        admitted: true,
                        session_ticket: Some(ticket),
                    } => break connect(&ws_url, ticket).await?,
                    Server::Error { message, .. } => return Err(message.into()),
                    _ => return Err("admission declined".into()),
                }
            }
        }
    };
    let ip = ws.get_ref().get_ref().local_addr()?.ip();
    let mut transport = Transport::bind(ip).await?;
    let mut engine = Engine::new(transport.addr, ui.media.clone(), opus)?;
    engine.snapshot = ui.quality.clone();
    let (mut sink, mut reader) = ws.split();
    let (writer, mut messages) = mpsc::channel(64);
    let mut writing = tokio::spawn(async move {
        while let Some(msg) = messages.recv().await {
            write(&mut sink, msg).await?;
        }
        Result::Ok(())
    });
    let mut roster = Roster::default();
    let mut buf: Box<[u8; 65536]> = vec![0; 65536].into_boxed_slice().try_into().unwrap();
    let mut tick = interval(Duration::from_millis(20));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut last_level = Instant::now();
    let mut heartbeat = interval(Duration::from_secs(15));
    heartbeat.tick().await;
    loop {
        let deadline = engine.poll(&mut transport).await?;
        if !engine.rtc.is_alive() {
            return Err("media session closed".into());
        }
        tokio::select! {
            _ = sleep_until(deadline.into()) => engine.rtc.handle_input(Input::Timeout(Instant::now()))?,
            packet = transport.recv(&mut buf) => {
                let (protocol, src, dst, n) = packet?;
                engine.input(protocol, src, dst, &buf[..n])?;
            }
            result = &mut writing => {
                result??;
                return Err("signaling writer closed".into());
            }
            _ = ui.media.video_ready.notified() => engine.drain_video(),
            _ = ui.media.recovery_ready.notified() => engine.drain_recovery(),
            _ = heartbeat.tick() => {
                let elapsed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
                if writer.capacity() > 2 {
                    writer.try_send(Client::Ping { ts_ms: elapsed.as_millis() as i64 })?;
                }
            }
            _ = tick.tick() => {
                let level = engine.tick();
                if last_level.elapsed() >= Duration::from_millis(100) {
                    if let Some(level) = level {
                        ui.emit(Event::LocalAudioLevel(level));
                    }
                    roster.update_levels(&engine, ui);
                    last_level = Instant::now();
                }
            }
            // Preserve space for SDP while propagating backpressure to send().
            Some(cmd) = rx.recv(), if !roster.own.is_empty() && writer.capacity() > 2 => {
                // Stop immediately. Start only after the server confirms permission.
                if let Client::UpdateMediaState { audio_muted, video_muted, screen_sharing } = &cmd {
                    let [audio, camera, screen] = engine.enabled;
                    engine.set_enabled([audio && !audio_muted, camera && !video_muted, screen && *screen_sharing]);
                }
                writer.try_send(cmd)?;
            }
            msg = read(&mut reader) => {
                roster.apply(msg?, &mut engine, ui, &writer)?;
            }
        }
    }
}

#[derive(Default)]
struct Roster {
    own: String,
    peers: Vec<ParticipantSummary>,
}
impl Roster {
    // The SFU forwards audio without decoding it. Use the individual
    // pre-mix levels even when our mic is muted.
    fn update_levels(&mut self, engine: &Engine, ui: &Ui) {
        let mut changed = false;
        for (id, level) in engine.remote_levels() {
            let Some(p) = self
                .peers
                .iter_mut()
                .find(|p| p.peer_id == id && !p.audio_muted)
            else {
                continue;
            };
            if (p.speaking_level - level).abs() >= 0.01 || (level == 0. && p.speaking_level != 0.) {
                p.speaking_level = level;
                changed = true;
            }
        }
        if changed {
            ui.emit(Event::ParticipantsChanged(self.peers.clone()));
        }
    }

    fn apply(
        &mut self,
        msg: Server,
        engine: &mut Engine,
        ui: &Ui,
        writer: &mpsc::Sender<Client>,
    ) -> Result<()> {
        let Self { own, peers } = self;
        match msg {
            Server::Welcome {
                self_peer_id,
                meeting,
                participants,
                ..
            } => {
                *own = self_peer_id;
                *peers = participants;
                let me = peers
                    .iter()
                    .find(|p| p.peer_id == *own)
                    .ok_or("missing participant")?
                    .clone();
                engine.set_enabled([!me.audio_muted, !me.video_muted, me.screen_sharing]);
                ui.emit(Event::Connected {
                    meeting,
                    self_participant: me,
                });
                ui.emit(Event::ParticipantsChanged(peers.clone()));
                writer.try_send(Client::SdpOffer {
                    sdp: engine.offer(own)?,
                })?;
            }
            Server::SdpOffer { sdp } => {
                writer.try_send(Client::SdpAnswer {
                    sdp: engine.answer(&sdp)?,
                })?;
                ui.media.video_ready.notify_one();
            }
            Server::SdpAnswer { sdp } => {
                engine.accept(&sdp)?;
                ui.media.video_ready.notify_one();
            }
            Server::IceCandidate { candidate, .. } => {
                let raw = candidate.trim();
                if let Ok(c) = Candidate::from_sdp_string(raw.strip_prefix("a=").unwrap_or(raw)) {
                    engine.rtc.add_remote_candidate(c)
                }
            }
            Server::ChatBroadcast {
                sender_name,
                text,
                sent_at_ms,
                ..
            } => ui.emit(Event::ChatReceived {
                sender_name,
                text,
                sent_at_ms,
            }),
            Server::PeerJoined { participant } => {
                peers.retain(|p| p.peer_id != participant.peer_id);
                peers.push(participant);
                ui.emit(Event::ParticipantsChanged(peers.clone()));
            }
            Server::PeerLeft { peer_id, reason } => {
                if peer_id == *own {
                    return Err(reason.into());
                }
                peers.retain(|p| p.peer_id != peer_id);
                ui.emit(Event::ParticipantsChanged(peers.clone()));
            }
            Server::PeerRoleUpdated { ref peer_id, role } => {
                if let Some(p) = peers.iter_mut().find(|p| &p.peer_id == peer_id) {
                    p.role = role;
                    ui.emit(Event::ParticipantsChanged(peers.clone()));
                }
                ui.signals.force_push(msg);
            }
            Server::PeerAgentsUpdated {
                ref peer_id,
                personal_agent_count,
                ref personal_agents,
            } => {
                if let Some(p) = peers.iter_mut().find(|p| &p.peer_id == peer_id) {
                    p.personal_agent_count = personal_agent_count;
                    p.personal_agents = personal_agents.clone();
                    ui.emit(Event::ParticipantsChanged(peers.clone()));
                }
                ui.signals.force_push(msg);
            }
            Server::PeerMediaUpdated {
                ref peer_id,
                audio_muted,
                unmute_blocked,
                video_muted,
                screen_sharing,
                hand_raised,
                speaking_level,
            } => {
                let local = peer_id == own;
                if local {
                    engine.set_enabled([!audio_muted, !video_muted, screen_sharing]);
                }
                if let Some(p) = peers.iter_mut().find(|p| &p.peer_id == peer_id) {
                    p.audio_muted = audio_muted;
                    p.unmute_blocked = unmute_blocked;
                    p.video_muted = video_muted;
                    p.screen_sharing = screen_sharing;
                    p.hand_raised = hand_raised;
                    p.speaking_level = speaking_level;
                    ui.emit(Event::ParticipantsChanged(peers.clone()));
                }
                if local {
                    ui.signals.force_push(msg);
                }
            }
            Server::MeetingEnded { reason } => {
                ui.signals.force_push(Server::MeetingEnded {
                    reason: reason.clone(),
                });
                return Err(reason.into());
            }
            Server::Error { message, .. } if own.is_empty() => return Err(message.into()),
            _ => {
                ui.signals.force_push(msg);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
