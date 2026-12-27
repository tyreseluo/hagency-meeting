use super::*;
use crate::{
    auth::{matches_digest, random_id, sign},
    config::node_id,
    now_ms, ApiError,
};
use axum::{
    extract::{
        ws::{Message as Ax, WebSocket, WebSocketUpgrade},
        Query, State as AppState,
    },
    response::Response,
};
use futures_util::{SinkExt, StreamExt};
use std::{sync::Weak, time::Instant};
use tokio::{
    net::TcpStream,
    sync::watch,
    time::{interval, sleep, timeout},
};
use tokio_tungstenite::{
    connect_async_tls_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
    Connector, MaybeTlsStream, WebSocketStream,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Lane {
    ControlAudio,
    Video,
}
impl Lane {
    fn name(self) -> &'static str {
        match self {
            Self::ControlAudio => "control_audio",
            Self::Video => "video",
        }
    }
    fn accepts(self, kind: MediaTrackKind) -> bool {
        (self == Self::ControlAudio) == (kind == MediaTrackKind::Audio)
    }
}

struct Session {
    preferred: bool,
    _cancel: watch::Sender<()>,
    generation: String,
}
#[derive(Default)]
pub(super) struct Registry {
    nonces: HashMap<(String, String), i64>,
    active: HashMap<(String, Lane), Session>,
    // RTP does not acquire the SQLite/hub mutex.
    pub(super) peers: HashMap<String, HashMap<String, String>>,
}

#[derive(Deserialize)]
pub(crate) struct Auth {
    node_id: String,
    lane: Lane,
    ts_ms: i64,
    nonce: String,
    sig: String,
}
fn signature(cfg: &Config, node: &str, lane: Lane, ts: i64, nonce: &str) -> String {
    sign(
        cfg.secret(),
        format!("cascade:{node}:{}:{ts}:{nonce}", lane.name()).as_bytes(),
    )
}
fn ack(cfg: &Config, node: &str, lane: Lane, nonce: &str) -> String {
    sign(
        cfg.secret(),
        format!("cascade-ack:{node}:{}:{nonce}", lane.name()).as_bytes(),
    )
}
pub(crate) async fn upgrade(
    AppState(app): AppState<App>,
    Query(q): Query<Auth>,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    let cfg = &app.config;
    let now = now_ms();
    let denied = ApiError::forbidden("invalid_cascade");
    if !node_id(&q.node_id)
        || q.node_id == cfg.meet_node_id
        || !node_id(&q.nonce)
        || q.ts_ms.abs_diff(now) > 60_000
        || !matches_digest(
            &signature(cfg, &q.node_id, q.lane, q.ts_ms, &q.nonce),
            &q.sig,
        )
    {
        return Err(denied);
    }
    {
        let mut registry = app.mesh.links.lock().unwrap();
        registry.nonces.retain(|_, expiry| *expiry >= now);
        let key = (q.node_id.clone(), q.nonce.clone());
        if registry.nonces.len() >= 16384 || registry.nonces.contains_key(&key) {
            return Err(denied);
        }
        registry.nonces.insert(key, q.ts_ms + 60_000);
    }
    let endpoint = Endpoint::new(&app);
    let mut response = ws
        .max_frame_size(MAX_FRAME)
        .max_message_size(MAX_FRAME)
        .on_upgrade(move |socket| async move {
            endpoint
                .session(Socket::In(Box::new(socket)), q.node_id, q.lane, false)
                .await;
        });
    response.headers_mut().insert(
        "x-cascade-node",
        cfg.meet_node_id.parse().map_err(|_| denied)?,
    );
    response.headers_mut().insert(
        "x-cascade-ack",
        ack(cfg, &cfg.meet_node_id, q.lane, &q.nonce)
            .parse()
            .map_err(|_| denied)?,
    );
    Ok(response)
}

type ClientSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;
enum Socket {
    In(Box<WebSocket>),
    Out(Box<ClientSocket>),
}
impl Socket {
    async fn recv(&mut self) -> Option<Message> {
        match self {
            Self::Out(s) => s.next().await?.ok(),
            Self::In(s) => Some(match s.recv().await?.ok()? {
                Ax::Text(t) => Message::text(t.as_str()),
                Ax::Binary(b) => Message::Binary(b),
                Ax::Ping(b) => Message::Ping(b),
                Ax::Pong(b) => Message::Pong(b),
                Ax::Close(_) => return None,
            }),
        }
    }
    async fn send(&mut self, msg: Message) -> Option<()> {
        if msg.len() > MAX_FRAME {
            return None;
        }
        timeout(Duration::from_secs(5), async {
            match self {
                Self::Out(s) => s.send(msg).await.ok(),
                Self::In(s) => s
                    .send(match msg {
                        Message::Text(t) => Ax::text(t.as_str()),
                        Message::Binary(b) => Ax::Binary(b),
                        Message::Ping(b) => Ax::Ping(b),
                        Message::Pong(b) => Ax::Pong(b),
                        _ => return None,
                    })
                    .await
                    .ok(),
            }
        })
        .await
        .ok()?
    }
    async fn wire(&mut self, msg: &Wire) -> Option<()> {
        self.send(Message::text(serde_json::to_string(msg).ok()?))
            .await
    }
}

// Dialers and upgraded connections never keep the router alive.
#[derive(Clone)]
struct Endpoint {
    mesh: Arc<Mesh>,
    cfg: Arc<Config>,
    hub: Weak<Mutex<Hub>>,
    stop: watch::Receiver<()>,
}
impl Endpoint {
    fn new(app: &App) -> Self {
        Self {
            mesh: app.mesh.clone(),
            cfg: app.config.clone(),
            hub: Arc::downgrade(&app.hub),
            stop: app.shutdown.subscribe(),
        }
    }
    async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Hub) -> Result<T> + Send + 'static,
    ) -> Option<T> {
        let hub = self.hub.upgrade()?;
        tokio::task::spawn_blocking(move || {
            let mut h = hub.lock().ok()?;
            f(&mut h).map_err(|e| tracing::warn!("cascade: {e}")).ok()
        })
        .await
        .ok()?
    }
    async fn dial(
        &self,
        mut url: reqwest::Url,
        lane: Lane,
        tls: Connector,
    ) -> Option<(Socket, String)> {
        let cfg = &self.cfg;
        let nonce = random_id();
        let ts = now_ms();
        url.query_pairs_mut()
            .append_pair("node_id", &cfg.meet_node_id)
            .append_pair("lane", lane.name())
            .append_pair("ts_ms", &ts.to_string())
            .append_pair("nonce", &nonce)
            .append_pair("sig", &signature(cfg, &cfg.meet_node_id, lane, ts, &nonce));
        let limits = WebSocketConfig::default()
            .max_message_size(Some(MAX_FRAME))
            .max_frame_size(Some(MAX_FRAME));
        let (socket, response) =
            connect_async_tls_with_config(url.as_str(), Some(limits), true, Some(tls))
                .await
                .ok()?;
        let remote = response.headers().get("x-cascade-node")?.to_str().ok()?;
        let proof = response.headers().get("x-cascade-ack")?.to_str().ok()?;
        if !node_id(remote)
            || remote == cfg.meet_node_id
            || !matches_digest(&ack(cfg, remote, lane, &nonce), proof)
        {
            return None;
        }
        Some((Socket::Out(Box::new(socket)), remote.into()))
    }
    async fn session(&self, mut socket: Socket, remote: String, lane: Lane, outbound: bool) {
        let preferred = (self.cfg.meet_node_id < remote) == outbound;
        let key = (remote.clone(), lane);
        let generation = random_id();
        let (cancel, mut replaced) = watch::channel(());
        {
            let mut links = self.mesh.links.lock().unwrap();
            if links
                .active
                .get(&key)
                .is_some_and(|s| s.preferred || !preferred)
            {
                return;
            }
            links.active.insert(
                key.clone(),
                Session {
                    preferred,
                    _cancel: cancel,
                    generation: generation.clone(),
                },
            );
        }
        let mut stop = self.stop.clone();
        tokio::select! {
            _ = stop.changed() => {},
            _ = replaced.changed() => {},
            _ = self.pump(&mut socket, &remote, lane) => {},
        }
        self.run(move |h| {
            let mut links = h.mesh.links.lock().unwrap();
            if links
                .active
                .get(&key)
                .is_some_and(|s| s.generation == generation)
            {
                links.active.remove(&key);
                drop(links);
                if lane == Lane::ControlAudio {
                    h.clear_origin(&remote);
                }
            }
            Ok(())
        })
        .await;
    }

    async fn receive_frame(
        &self,
        socket: &mut Socket,
        remote: &str,
        lane: Lane,
        msg: Message,
    ) -> Option<()> {
        match msg {
            Message::Ping(b) => socket.send(Message::Pong(b)).await?,
            Message::Pong(_) => {}
            Message::Text(t) if lane == Lane::ControlAudio => {
                let wire: Wire = serde_json::from_str(t.as_str()).ok()?;
                let node = remote.to_string();
                let cfg = self.cfg.clone();
                self.run(move |hub| hub.receive(&cfg, &node, wire)).await?;
            }
            Message::Binary(b) => {
                let packet = CascadeMediaPacket::decode(&b)?;
                if !lane.accepts(packet.kind) {
                    return None;
                }
                let owned = self
                    .mesh
                    .links
                    .lock()
                    .unwrap()
                    .peers
                    .get(&packet.meeting_code)
                    .and_then(|m| m.get(&packet.peer_id))
                    .is_some_and(|n| n == remote);
                if owned {
                    if let Some(bridge) = &self.cfg.cascade_bridge {
                        if let Err(e) = bridge.inject_remote_rtp(packet).await {
                            tracing::debug!("cascade RTP: {e}");
                        }
                    }
                }
            }
            _ => return None,
        }
        Some(())
    }

    fn wants_media(&self, remote: &str, code: &str) -> bool {
        self.mesh
            .links
            .lock()
            .unwrap()
            .peers
            .get(code)
            .is_some_and(|m| m.values().any(|n| n == remote))
    }

    async fn pump(&self, socket: &mut Socket, remote: &str, lane: Lane) -> Option<()> {
        let audio = lane == Lane::ControlAudio;
        let mut media = if audio {
            self.mesh.audio.subscribe()
        } else {
            self.mesh.video.subscribe()
        };
        let (mut events, initial) = if audio {
            let node = remote.to_string();
            self.run(move |h| {
                h.remove_origin(&node);
                Ok((Some(h.mesh.events.subscribe()), h.snapshot()?))
            })
            .await?
        } else {
            (None, vec![])
        };
        let mut initial = initial.into_iter();
        let mut timer = interval(Duration::from_secs(10));
        let mut seen = Instant::now();
        loop {
            tokio::select! {
                _ = timer.tick() => {
                    if seen.elapsed() > Duration::from_secs(30) { return None }
                    socket.send(Message::Ping(Default::default())).await?;
                }
                msg = socket.recv() => {
                    seen = Instant::now();
                    self.receive_frame(socket,remote,lane,msg?).await?;
                }
                // Interleave snapshot writes with reads so large simultaneous
                // snapshots cannot deadlock on the other node's write buffer.
                _ = std::future::ready(()), if initial.len() > 0 => {
                    socket.wire(&initial.next()?).await?;
                }
                event = async { events.as_mut()?.recv().await.ok() }, if audio && initial.len()==0 => {
                    // Lost control updates require a new snapshot. Late RTP can be dropped.
                    let event = event?;
                    if event.to.as_deref().is_none_or(|n| n==remote) {
                        socket.wire(&event.msg).await?;
                    }
                }
                result = media.recv() => {
                    let Ok(packet) = result else { continue };
                    if lane.accepts(packet.kind) && self.wants_media(remote, &packet.meeting_code) {
                        if let Some(b) = packet.encode() {
                            socket.send(Message::Binary(b)).await?;
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn start(app: &App) {
    let urls = app.config.cascade_urls().expect("validated URLs");
    if urls.is_empty() {
        return;
    }
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("rustls versions")
    .with_root_certificates(rustls::RootCertStore::from_iter(
        webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
    ))
    .with_no_client_auth();
    let tls = Connector::Rustls(Arc::new(tls));
    for url in urls {
        for lane in [Lane::ControlAudio, Lane::Video] {
            let url = url.clone();
            let tls = tls.clone();
            let endpoint = Endpoint::new(app);
            let mut stop = endpoint.stop.clone();
            tokio::spawn(async move {
                let mut delay = 500;
                loop {
                    let attempt = timeout(
                        Duration::from_secs(10),
                        endpoint.dial(url.clone(), lane, tls.clone()),
                    );
                    let result = tokio::select! {
                        _ = stop.changed() => break,
                        r = attempt => r
                    };
                    if let Ok(Some((socket, id))) = result {
                        let start = Instant::now();
                        endpoint.session(socket, id, lane, true).await;
                        if start.elapsed() >= Duration::from_secs(5) {
                            delay = 500
                        }
                    }
                    tokio::select! {
                        _ = stop.changed() => break,
                        _ = sleep(Duration::from_millis(delay)) => {}
                    }
                    delay = (delay * 2).min(5000);
                }
            });
        }
    }
}
