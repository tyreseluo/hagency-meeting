use crate::{
    auth::resolve_ticket,
    hub::{Hub, Room},
    media::Transport,
    now_ms,
    store::Store,
    ApiError, App, Config, Result,
};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Query, State,
    },
    response::Response,
};
use hagency_meet_proto::{
    sanitize_personal_agents, verify_session_ticket, verify_wait_ticket, ClientSignalMsg as Client,
    MeetingStatus, ServerSignalMsg as Event,
};
use serde::Deserialize;
use std::time::Duration;
use tokio::{
    sync::{mpsc, watch},
    time::{interval, timeout},
};

#[derive(Deserialize)]
pub(crate) struct WsQuery {
    ticket: Option<String>,
}

pub(crate) async fn upgrade(
    State(app): State<App>,
    Query(query): Query<WsQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    ws.max_message_size(128 * 1024)
        .max_frame_size(128 * 1024)
        .on_upgrade(move |mut socket| async move {
            if let Err(e) = serve(&app, &mut socket, query.ticket).await {
                let _ = send(&mut socket, error(e)).await;
            }
        })
}

fn error(e: ApiError) -> Event {
    Event::Error {
        code: e.1.into(),
        message: e.1.into(),
    }
}
async fn send(socket: &mut WebSocket, msg: Event) -> Result<()> {
    timeout(
        Duration::from_secs(5),
        socket.send(Message::Text(serde_json::to_string(&msg)?.into())),
    )
    .await
    .map_err(|_| ApiError::INTERNAL)?
    .map_err(|_| ApiError::INTERNAL)
}

enum Socket {
    Waiting(watch::Receiver<Option<Event>>),
    Active {
        peer_id: String,
        events: mpsc::Receiver<Event>,
    },
}

impl Room {
    fn connect(&mut self, ticket: &str, cfg: &Config, db: &Store) -> Result<Socket> {
        if let Some(wait) = self.waiting.get(ticket).filter(|w| w.valid()) {
            return Ok(Socket::Waiting(wait.decision.subscribe()));
        }
        let p = self
            .sessions
            .get(ticket)
            .filter(|p| p.valid() && p.tx.is_none())
            .ok_or(ApiError::TICKET)?;
        let summary = p.summary.clone();
        let moderator = p.moderator();
        let peer_id = summary.peer_id.clone();
        if self
            .record
            .info
            .scheduled_end_ms
            .is_some_and(|end| end <= now_ms())
        {
            return Err(ApiError::conflict("meeting_ended"));
        }
        if self.record.info.status == MeetingStatus::Scheduled
            || self.record.info.live_started_at_ms.is_none()
        {
            self.change(db, |info| {
                info.status = MeetingStatus::Live;
                info.live_started_at_ms = Some(now_ms());
            })?;
        }
        let (tx, events) = mpsc::channel(256);
        self.broadcast(Event::PeerJoined {
            participant: summary,
        });
        self.sessions.get_mut(ticket).expect("checked above").tx = Some(tx.clone());
        self.had_active_participant = true;
        let participants = self
            .sessions
            .values()
            .filter(|p| p.tx.is_some())
            .map(|p| p.summary.clone())
            .chain(self.remote_peers.values().map(|p| p.summary.clone()))
            .collect();
        let _ = tx.try_send(Event::Welcome {
            self_peer_id: peer_id.clone(),
            meeting: self.info(),
            participants,
            ice_servers: self.media.ice(cfg, &peer_id),
        });
        if moderator {
            for (_, arrival) in self.remote_waiting.values() {
                let _ = tx.try_send(arrival.clone());
            }
            for w in self
                .waiting
                .values()
                .filter(|w| w.peer.is_some() && w.valid())
            {
                let _ = tx.try_send(w.arrival.clone());
            }
        }
        self.media.connected(&tx);
        Ok(Socket::Active { peer_id, events })
    }

    fn signal(&mut self, ticket: &str, msg: Client) -> Result<()> {
        let peer = self
            .sessions
            .get_mut(ticket)
            .filter(|p| p.tx.is_some())
            .ok_or(ApiError::TICKET)?;
        let p = &mut peer.summary;
        let event = match msg {
            Client::UpdateMediaState {
                audio_muted,
                video_muted,
                screen_sharing,
            } => {
                return self.update_media(ticket, audio_muted, video_muted, screen_sharing);
            }
            Client::RequestScreenShare => {
                self.request_share(ticket);
                return Ok(());
            }
            Client::RespondScreenShareRequest {
                request_id,
                approved,
            } => {
                return self.respond_share(ticket, request_id, approved);
            }
            Client::SetRecordingState { recording } => {
                let (id, name) = (p.peer_id.clone(), p.display_name.clone());
                self.set_recording(id, name, recording);
                return Ok(());
            }
            Client::UpdatePersonalAgents { agents } => {
                let clean = sanitize_personal_agents(&agents);
                if p.personal_agents == clean {
                    return Ok(());
                }
                p.personal_agent_count = clean.len() as u8;
                p.personal_agents = clean.clone();
                Event::PeerAgentsUpdated {
                    peer_id: p.peer_id.clone(),
                    personal_agent_count: p.personal_agent_count,
                    personal_agents: clean,
                }
            }
            Client::RaiseHand { raised } => {
                p.hand_raised = raised;
                peer.update()
            }
            Client::ChatMessage { text } => {
                if text.trim().is_empty() || text.len() > 4096 {
                    return Err(ApiError::bad("invalid_chat"));
                }
                Event::ChatBroadcast {
                    sender_peer_id: p.peer_id.clone(),
                    sender_name: p.display_name.clone(),
                    text,
                    sent_at_ms: now_ms(),
                }
            }
            Client::Ping { ts_ms } => {
                peer.send(Event::Pong { ts_ms });
                return Ok(());
            }
            #[cfg(not(feature = "sfu"))]
            Client::SdpOffer { .. }
            | Client::SdpAnswer { .. }
            | Client::IceCandidate { .. }
            | Client::SetSubscription { .. } => {
                let id = p.peer_id.clone();
                return self.media.relay(&self.sessions, &id, msg);
            }
            _ => return Err(ApiError::bad("unexpected_signal")),
        };
        self.broadcast(event);
        Ok(())
    }
}

impl Hub {
    fn message(&mut self, cfg: &Config, code: &str, ticket: &str, msg: Client) -> Result<()> {
        match msg {
            Client::HostControl { command } => self.control(cfg, code, ticket, command),
            Client::ClaimHost { host_passcode } => {
                self.claim_host(cfg, code, ticket, &host_passcode)
            }
            msg => self
                .rooms
                .get_mut(code)
                .ok_or(ApiError::MISSING)?
                .signal(ticket, msg),
        }
    }
}
async fn serve(app: &App, socket: &mut WebSocket, ticket: Option<String>) -> Result<()> {
    let ticket = if let Some(t) = ticket {
        t
    } else {
        let Ok(Some(Ok(Message::Text(text)))) =
            timeout(Duration::from_secs(10), socket.recv()).await
        else {
            return Err(ApiError::TICKET);
        };
        let Ok(Client::Auth { session_ticket }) = serde_json::from_str(&text) else {
            return Err(ApiError::TICKET);
        };
        session_ticket
    };
    let ticket = resolve_ticket(app.config.secret(), ticket)?;
    let secret = app.config.secret().as_bytes();
    let now = now_ms();
    let code = verify_session_ticket(secret, &ticket, now)
        .or_else(|_| verify_wait_ticket(secret, &ticket, now))
        .map_err(|_| ApiError::TICKET)?
        .meeting_code;
    let (room, key) = (code.clone(), ticket.clone());
    let conn = app
        .run(move |hub, cfg| {
            hub.rooms
                .get_mut(&room)
                .ok_or(ApiError::TICKET)?
                .connect(&key, cfg, &hub.db)
        })
        .await?;
    match conn {
        Socket::Waiting(rx) => wait(socket, rx).await,
        Socket::Active {
            peer_id,
            mut events,
        } => {
            let result = async {
                let mut media = Transport::open(&app.config, &code, &peer_id).await?;
                let result = active(app, socket, &code, &ticket, &mut events, &mut media).await;
                media.close().await;
                result
            }
            .await;
            app.run(move |hub, _| hub.disconnect(&code, &ticket, "left"))
                .await?;
            result
        }
    }
}

async fn wait(socket: &mut WebSocket, mut rx: watch::Receiver<Option<Event>>) -> Result<()> {
    let mut heartbeat = interval(Duration::from_secs(10));
    heartbeat.tick().await;
    loop {
        let decision = rx.borrow_and_update().clone();
        if let Some(event) = decision {
            return send(socket, event).await;
        }
        tokio::select! {
            result = rx.changed() => if result.is_err() { return Err(ApiError::TICKET) },
            _ = heartbeat.tick() => send(socket, Event::Pong { ts_ms: now_ms() }).await?,
            frame = socket.recv() => match frame {
                Some(Ok(Message::Text(text))) => {
                    if let Ok(Client::Ping { ts_ms }) = serde_json::from_str(&text) {
                        send(socket, Event::Pong { ts_ms }).await?;
                    }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {},
                _ => return Ok(())
            }
        }
    }
}

async fn active(
    app: &App,
    socket: &mut WebSocket,
    code: &str,
    ticket: &str,
    events: &mut mpsc::Receiver<Event>,
    media: &mut Transport,
) -> Result<()> {
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Some(event) => send(socket, event).await?,
                None => break
            },
            event = media.recv() => match event {
                Some(event) => send(socket, event).await?,
                None => break
            },
            frame = socket.recv() => match frame {
                Some(Ok(Message::Text(text))) => {
                    let result = match serde_json::from_str::<Client>(&text) {
                        Err(_) => Err(ApiError::bad("invalid_signal")),
                        #[cfg(feature = "sfu")]
                        Ok(msg @ (Client::SdpOffer { .. } | Client::SdpAnswer { .. }
                            | Client::IceCandidate { .. } | Client::SetSubscription { .. })) => {
                            media.handle(msg).await
                        }
                        Ok(msg) => {
                            let (code, ticket) = (code.to_owned(), ticket.to_owned());
                            app.run(move |hub, cfg| hub.message(cfg, &code, &ticket, msg)).await
                        }
                    };
                    if let Err(e) = result {
                        send(socket, error(e)).await?;
                    }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {},
                _ => break
            }
        }
    }
    Ok(())
}
