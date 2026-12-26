//! The Wave 0 protocol has no target peer field. The fallback therefore bridges
//! exactly two peers and buffers early offers/ICE. Production builds use the SFU.
use crate::{ApiError, Config, Result};
use hagency_meet_proto::{ClientSignalMsg as Client, IceServerConfig, ServerSignalMsg as Event};
use tokio::sync::mpsc;

#[derive(Default)]
pub(crate) struct Media {
    #[cfg(not(feature = "sfu"))]
    pending: Vec<Event>,
}
impl Media {
    #[cfg(feature = "sfu")]
    pub fn ice(&self, cfg: &Config, peer: &str) -> Vec<IceServerConfig> {
        let sfu = cfg
            .engine
            .as_ref()
            .expect("engine initialized at startup")
            .config();
        vec![hagency_meet_sfu::generate_turn_credentials(sfu, peer, 3600)]
    }
    #[cfg(not(feature = "sfu"))]
    pub fn ice(&self, cfg: &Config, _peer: &str) -> Vec<IceServerConfig> {
        let host = cfg
            .meet_public_base_url
            .host_str()
            .unwrap_or("meet.hagency.org");
        vec![IceServerConfig {
            urls: vec![format!("stun:{host}:{}", cfg.stun_turn_port)],
            username: None,
            credential: None,
        }]
    }
    pub fn leave(&mut self, _peer: &str) {
        #[cfg(not(feature = "sfu"))]
        self.pending.clear();
    }
    pub fn connected(&mut self, _tx: &mpsc::Sender<Event>) {
        #[cfg(not(feature = "sfu"))]
        for event in self.pending.drain(..) {
            let _ = _tx.try_send(event);
        }
    }
    #[cfg(not(feature = "sfu"))]
    pub fn relay(
        &mut self,
        sessions: &std::collections::HashMap<String, crate::hub::Peer>,
        id: &str,
        msg: Client,
    ) -> Result<()> {
        let event = match msg {
            Client::SdpOffer { sdp } => Event::SdpOffer { sdp },
            Client::SdpAnswer { sdp } => Event::SdpAnswer { sdp },
            Client::IceCandidate {
                candidate,
                sdp_mid,
                sdp_mline_index,
            } => Event::IceCandidate {
                candidate,
                sdp_mid,
                sdp_mline_index,
            },
            _ => return Err(ApiError::bad("sfu_required")),
        };
        let mut others = sessions
            .values()
            .filter(|p| p.tx.is_some() && p.summary.peer_id != id);
        if let Some(peer) = others.next() {
            if others.next().is_some() {
                return Err(ApiError::conflict("sfu_required"));
            }
            peer.send(event);
        } else if self.pending.len() < 32 {
            if matches!(event, Event::SdpOffer { .. }) {
                self.pending.clear();
            }
            self.pending.push(event);
        } else {
            return Err(ApiError::conflict("media_queue_full"));
        }
        Ok(())
    }
}

#[cfg(not(feature = "sfu"))]
pub(crate) struct Transport;
#[cfg(not(feature = "sfu"))]
impl Transport {
    pub async fn open(_: &Config, _: &str, _: &str) -> Result<Self> {
        Ok(Self)
    }
    pub async fn recv(&mut self) -> Option<Event> {
        std::future::pending().await
    }
    pub async fn close(self) {}
}

#[cfg(feature = "sfu")]
pub(crate) struct Transport {
    room: hagency_meet_sfu::SfuRoom,
    id: String,
    rx: mpsc::Receiver<Event>,
}
#[cfg(feature = "sfu")]
impl Transport {
    pub async fn open(cfg: &Config, code: &str, id: &str) -> Result<Self> {
        let room = cfg.engine.as_ref().ok_or(ApiError::INTERNAL)?.room(code);
        let rx = room.join(id).await.map_err(|_| ApiError::INTERNAL)?;
        Ok(Self {
            room,
            id: id.to_owned(),
            rx,
        })
    }
    pub async fn recv(&mut self) -> Option<Event> {
        self.rx.recv().await
    }
    pub async fn handle(&self, msg: Client) -> Result<()> {
        self.room
            .handle_signal(&self.id, msg)
            .await
            .map_err(|_| ApiError::bad("invalid_media_signal"))
    }
    pub async fn close(self) {
        let _ = self.room.leave(&self.id).await;
    }
}
