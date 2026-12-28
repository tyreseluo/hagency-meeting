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
            .unwrap_or("meeting.hagency.org");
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

#[cfg(feature = "sfu")]
pub(crate) struct SfuCascadeBridge(pub hagency_meet_sfu::SfuEngine);

#[cfg(feature = "sfu")]
fn codec_to_wire(c: hagency_meet_sfu::CodecKind) -> u8 {
    use hagency_meet_sfu::CodecKind::*;
    match c {
        Opus => 0,
        G722 => 1,
        Pcmu => 2,
        Pcma => 3,
        H264 => 4,
        Vp8 => 5,
    }
}

#[cfg(feature = "sfu")]
fn wire_to_codec(id: u8) -> std::io::Result<hagency_meet_sfu::CodecKind> {
    use hagency_meet_sfu::CodecKind::*;
    Ok(match id {
        0 => Opus,
        1 => G722,
        2 => Pcmu,
        3 => Pcma,
        4 => H264,
        5 => Vp8,
        _ => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "unknown cascade codec",
            ))
        }
    })
}

#[cfg(feature = "sfu")]
fn pkt_to_wire(p: hagency_meet_sfu::CascadeRtpPacket) -> crate::cascade::CascadeMediaPacket {
    crate::cascade::CascadeMediaPacket {
        meeting_code: p.meeting_code,
        peer_id: p.peer_id,
        track_id: p.track_id,
        kind: p.kind,
        codec: codec_to_wire(p.codec),
        pt: p.header.pt,
        marker: p.header.marker,
        seq_no: p.header.seq_no,
        rtp_timestamp: p.header.rtp_timestamp,
        ssrc: p.header.ssrc,
        audio_level: p.header.audio_level,
        voice_activity: p.header.voice_activity,
        video_orientation: p.header.video_orientation,
        is_presentation: p.header.is_presentation,
        payload: p.payload,
    }
}

#[cfg(feature = "sfu")]
fn wire_to_pkt(
    p: crate::cascade::CascadeMediaPacket,
) -> std::io::Result<hagency_meet_sfu::CascadeRtpPacket> {
    Ok(hagency_meet_sfu::CascadeRtpPacket {
        meeting_code: p.meeting_code,
        peer_id: p.peer_id,
        track_id: p.track_id,
        kind: p.kind,
        codec: wire_to_codec(p.codec)?,
        header: hagency_meet_sfu::RtpHeaderMeta {
            pt: p.pt,
            marker: p.marker,
            seq_no: p.seq_no,
            rtp_timestamp: p.rtp_timestamp,
            ssrc: p.ssrc,
            audio_level: p.audio_level,
            voice_activity: p.voice_activity,
            video_orientation: p.video_orientation,
            is_presentation: p.is_presentation,
        },
        payload: p.payload,
    })
}

#[cfg(feature = "sfu")]
impl crate::cascade::MediaCascadeBridge for SfuCascadeBridge {
    fn take_cascade_receivers(&self) -> Option<crate::cascade::CascadeReceivers> {
        let mut rx = self.0.take_cascade_receivers()?;
        let (ctrl_tx, ctrl_rx) = tokio::sync::mpsc::channel(2048);
        let (aud_tx, aud_rx) = tokio::sync::mpsc::channel(2048);
        let (vid_tx, vid_rx) = tokio::sync::mpsc::channel(4096);
        tokio::spawn(async move {
            use crate::cascade::{
                CascadeControlEvent as Out, CascadeKeyframeKind, CascadeTrackMeta,
            };
            use hagency_meet_sfu::{CascadeControlEvent as In, KeyframeDemand};
            while let Some(ev) = rx.control.recv().await {
                let mapped = match ev {
                    In::LocalTrackPublished {
                        meeting_code,
                        peer_id,
                        track_id,
                        kind,
                        is_screen_audio,
                        codec,
                    } => Out::LocalTrackPublished(CascadeTrackMeta {
                        meeting_code,
                        peer_id,
                        track_id,
                        kind,
                        is_screen_audio,
                        codec: codec_to_wire(codec),
                    }),
                    In::LocalTrackUnpublished {
                        meeting_code,
                        peer_id,
                        track_id,
                    } => Out::LocalTrackUnpublished {
                        meeting_code,
                        peer_id,
                        track_id,
                    },
                    In::RemoteKeyframeNeeded {
                        meeting_code,
                        peer_id,
                        track_id,
                        demand,
                    } => Out::RemoteKeyframeNeeded {
                        meeting_code,
                        peer_id,
                        track_id,
                        demand: match demand {
                            KeyframeDemand::Pli => CascadeKeyframeKind::Pli,
                            KeyframeDemand::Fir => CascadeKeyframeKind::Fir,
                        },
                    },
                };
                if ctrl_tx.send(mapped).await.is_err() {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            while let Some(pkt) = rx.audio.recv().await {
                if aud_tx.send(pkt_to_wire(pkt)).await.is_err() {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            while let Some(pkt) = rx.video.recv().await {
                if vid_tx.send(pkt_to_wire(pkt)).await.is_err() {
                    break;
                }
            }
        });
        Some(crate::cascade::CascadeReceivers {
            control: ctrl_rx,
            audio: aud_rx,
            video: vid_rx,
        })
    }

    fn set_room_cascade_active<'a>(
        &'a self,
        code: &'a str,
        active: bool,
    ) -> crate::cascade::BridgeResult<'a> {
        Box::pin(self.0.set_room_cascade_active(code, active))
    }

    fn upsert_remote_track<'a>(
        &'a self,
        code: &'a str,
        peer: &'a str,
        track: &'a str,
        kind: hagency_meet_proto::MediaTrackKind,
        codec: u8,
        is_screen_audio: bool,
    ) -> crate::cascade::BridgeResult<'a> {
        Box::pin(async move {
            let codec = wire_to_codec(codec)?;
            self.0
                .upsert_remote_track_with_source(code, peer, track, kind, codec, is_screen_audio)
                .await
        })
    }

    fn remove_remote_track<'a>(
        &'a self,
        code: &'a str,
        peer: &'a str,
        track: &'a str,
    ) -> crate::cascade::BridgeResult<'a> {
        Box::pin(self.0.remove_remote_track(code, peer, track))
    }

    fn remove_remote_peer<'a>(
        &'a self,
        code: &'a str,
        peer: &'a str,
    ) -> crate::cascade::BridgeResult<'a> {
        Box::pin(self.0.remove_remote_peer(code, peer))
    }

    fn clear_all_remote_cascades(&self) -> crate::cascade::BridgeResult<'_> {
        Box::pin(self.0.clear_all_remote_cascades())
    }

    fn request_local_keyframe<'a>(
        &'a self,
        code: &'a str,
        peer: &'a str,
        track: &'a str,
        demand: crate::cascade::CascadeKeyframeKind,
    ) -> crate::cascade::BridgeResult<'a> {
        let demand = match demand {
            crate::cascade::CascadeKeyframeKind::Pli => hagency_meet_sfu::KeyframeDemand::Pli,
            crate::cascade::CascadeKeyframeKind::Fir => hagency_meet_sfu::KeyframeDemand::Fir,
        };
        Box::pin(self.0.request_local_keyframe(code, peer, track, demand))
    }

    fn inject_remote_rtp(
        &self,
        pkt: crate::cascade::CascadeMediaPacket,
    ) -> crate::cascade::BridgeResult<'_> {
        Box::pin(async move {
            let pkt = wire_to_pkt(pkt)?;
            self.0.inject_remote_rtp(pkt).await
        })
    }
}
