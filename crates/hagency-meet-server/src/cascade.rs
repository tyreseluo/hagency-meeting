//! Authenticated point-to-point regional trunks. Each node owns its sockets,
//! admissions and SFU. Only local publications are exported.
mod link;
mod packet;
mod replication;

use crate::{hub::Hub, store::Stored, App, Config, Result};
use futures_util::future::BoxFuture;
use hagency_meet_proto::{MediaTrackKind, ParticipantSummary, ServerSignalMsg as Event};
pub(crate) use link::upgrade;
pub(crate) use replication::RemotePeer;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{broadcast, mpsc};

const MAX_FRAME: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CascadeTrackMeta {
    pub meeting_code: String,
    pub peer_id: String,
    pub track_id: String,
    pub kind: MediaTrackKind,
    #[serde(default)]
    pub is_screen_audio: bool,
    /// Opus, G722, PCMU, PCMA, H264, VP8 in that order.
    pub codec: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CascadeKeyframeKind {
    Pli,
    Fir,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CascadeControlEvent {
    LocalTrackPublished(CascadeTrackMeta),
    LocalTrackUnpublished {
        meeting_code: String,
        peer_id: String,
        track_id: String,
    },
    RemoteKeyframeNeeded {
        meeting_code: String,
        peer_id: String,
        track_id: String,
        demand: CascadeKeyframeKind,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CascadeMediaPacket {
    pub meeting_code: String,
    pub peer_id: String,
    pub track_id: String,
    pub kind: MediaTrackKind,
    pub codec: u8,
    pub pt: u8,
    pub marker: bool,
    pub seq_no: u64,
    pub rtp_timestamp: u32,
    pub ssrc: u32,
    pub audio_level: Option<i8>,
    pub voice_activity: Option<bool>,
    pub video_orientation: Option<u8>,
    pub is_presentation: bool,
    pub payload: Arc<[u8]>,
}

pub struct CascadeReceivers {
    pub control: mpsc::Receiver<CascadeControlEvent>,
    pub audio: mpsc::Receiver<CascadeMediaPacket>,
    pub video: mpsc::Receiver<CascadeMediaPacket>,
}

pub type BridgeResult<'a> = BoxFuture<'a, io::Result<()>>;
/// Adapter for SfuEngine. Control calls are ordered outside the hub lock.
/// RTP is independently driven by each lane. Never re-export injected media.
pub trait MediaCascadeBridge: Send + Sync + 'static {
    fn take_cascade_receivers(&self) -> Option<CascadeReceivers>;
    fn set_room_cascade_active<'a>(&'a self, code: &'a str, active: bool) -> BridgeResult<'a>;
    fn upsert_remote_track<'a>(
        &'a self,
        code: &'a str,
        peer: &'a str,
        track: &'a str,
        kind: MediaTrackKind,
        codec: u8,
        is_screen_audio: bool,
    ) -> BridgeResult<'a>;
    fn remove_remote_track<'a>(
        &'a self,
        code: &'a str,
        peer: &'a str,
        track: &'a str,
    ) -> BridgeResult<'a>;
    fn remove_remote_peer<'a>(&'a self, code: &'a str, peer: &'a str) -> BridgeResult<'a>;
    fn clear_all_remote_cascades(&self) -> BridgeResult<'_>;
    fn request_local_keyframe<'a>(
        &'a self,
        code: &'a str,
        peer: &'a str,
        track: &'a str,
        demand: CascadeKeyframeKind,
    ) -> BridgeResult<'a>;
    fn inject_remote_rtp(&self, pkt: CascadeMediaPacket) -> BridgeResult<'_>;
}

#[derive(Serialize, Deserialize)]
struct State {
    record: Stored,
    bans: Vec<String>,
}
#[derive(Serialize, Deserialize)]
enum Wire {
    Snapshot(State),
    RoomUpsert(State),
    Ended {
        code: String,
        id: String,
        reason: String,
    },
    FetchRoomRequest {
        req_id: String,
        code: String,
    },
    FetchRoomResponse {
        req_id: String,
        state: State,
    },
    Signal {
        code: String,
        id: String,
        event: Box<Event>,
        identity: Option<String>,
        recorders: Vec<String>,
    },
    Ban {
        code: String,
        id: String,
        identity: String,
    },
    Control {
        code: String,
        id: String,
        host: bool,
        command: hagency_meet_proto::HostControlCommand,
        by_peer_id: String,
    },
    Share {
        code: String,
        id: String,
        target: String,
        event: Box<Event>,
    },
    Media(CascadeControlEvent),
}

enum Op {
    Active(String, bool),
    Remove(String, String),
    Clear,
    Control(CascadeControlEvent),
}

struct Envelope {
    to: Option<String>,
    msg: Wire,
}

pub(crate) struct Mesh {
    node: String,
    links: Mutex<link::Registry>,
    events: broadcast::Sender<Arc<Envelope>>,
    audio: broadcast::Sender<Arc<CascadeMediaPacket>>,
    video: broadcast::Sender<Arc<CascadeMediaPacket>>,
    ops: Option<mpsc::Sender<Op>>,
    pending: Mutex<HashMap<String, (String, tokio::sync::oneshot::Sender<()>)>>,
}
impl Mesh {
    pub fn new(cfg: &Config) -> Arc<Self> {
        let (tx, mut rx) = mpsc::channel(4096);
        let ops = cfg.cascade_bridge.clone().map(|bridge| {
            tokio::spawn(async move {
                while let Some(op) = rx.recv().await {
                    use CascadeControlEvent::*;
                    let res = match op {
                        Op::Active(c, v) => bridge.set_room_cascade_active(&c, v).await,
                        Op::Remove(c, p) => bridge.remove_remote_peer(&c, &p).await,
                        Op::Clear => bridge.clear_all_remote_cascades().await,
                        Op::Control(LocalTrackPublished(m)) => {
                            bridge
                                .upsert_remote_track(
                                    &m.meeting_code,
                                    &m.peer_id,
                                    &m.track_id,
                                    m.kind,
                                    m.codec,
                                    m.is_screen_audio,
                                )
                                .await
                        }
                        Op::Control(LocalTrackUnpublished {
                            meeting_code,
                            peer_id,
                            track_id,
                        }) => {
                            bridge
                                .remove_remote_track(&meeting_code, &peer_id, &track_id)
                                .await
                        }
                        Op::Control(RemoteKeyframeNeeded {
                            meeting_code,
                            peer_id,
                            track_id,
                            demand,
                        }) => {
                            bridge
                                .request_local_keyframe(&meeting_code, &peer_id, &track_id, demand)
                                .await
                        }
                    };
                    if let Err(e) = res {
                        tracing::warn!("cascade bridge: {e}");
                    }
                }
            });
            tx
        });
        Arc::new(Self {
            node: cfg.meet_node_id.clone(),
            links: Mutex::default(),
            events: broadcast::channel(2048).0,
            audio: broadcast::channel(1024).0,
            video: broadcast::channel(2048).0,
            ops,
            pending: Mutex::default(),
        })
    }
    fn emit(&self, to: Option<String>, msg: Wire) {
        let _ = self.events.send(Arc::new(Envelope { to, msg }));
    }
    fn op(&self, op: Op) {
        if let Some(tx) = &self.ops {
            if tx.try_send(op).is_err() {
                tracing::error!("cascade bridge queue full");
            }
        }
    }
}

impl App {
    pub(crate) async fn fetch_room(&self, code: &str) -> Result<()> {
        if self.mesh.events.receiver_count() == 0 {
            return Ok(());
        }
        let code = code.to_string();
        let mesh = self.mesh.clone();
        let id = crate::auth::random_id();
        let req_id = id.clone();
        let rx = self
            .run(move |hub, _| {
                if hub.rooms.contains_key(&code) {
                    return Ok(None);
                }
                let (tx, rx) = tokio::sync::oneshot::channel();
                let mut pending = mesh.pending.lock().unwrap();
                pending.retain(|_, (_, tx)| !tx.is_closed());
                if pending.len() >= 1024 {
                    return Ok(None);
                }
                pending.insert(req_id.clone(), (code.clone(), tx));
                mesh.emit(None, Wire::FetchRoomRequest { req_id, code });
                Ok(Some(rx))
            })
            .await?;
        if let Some(rx) = rx {
            let _ = tokio::time::timeout(Duration::from_millis(1500), rx).await;
            self.mesh.pending.lock().unwrap().remove(&id);
        }
        Ok(())
    }
}
pub(crate) fn start(app: &App) {
    if let Some(mut rx) = app
        .config
        .cascade_bridge
        .as_ref()
        .and_then(|b| b.take_cascade_receivers())
    {
        let mesh = app.mesh.clone();
        let mut stop = app.shutdown.subscribe();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stop.changed() => break,
                    Some(event) = rx.control.recv() => mesh.emit(None, Wire::Media(event)),
                    Some(pkt) = rx.audio.recv() => { let _ = mesh.audio.send(Arc::new(pkt)); },
                    Some(pkt) = rx.video.recv() => { let _ = mesh.video.send(Arc::new(pkt)); },
                }
            }
        });
    }
    link::start(app);
}
