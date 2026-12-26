//! Signaling and packet routing. Only the mux task mutates the WebRTC state.
use crate::{invalid, AudioTapEvent, LayerDemand, SfuConfig};
use hagency_meet_proto::{
    ClientSignalMsg as Client, MediaTrackKind as Kind, ServerSignalMsg as Server,
    VideoQualityLayer as Layer,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    sync::Arc,
    time::{Duration, Instant},
};
use str0m::{
    change::{SdpAnswer, SdpOffer, SdpPendingOffer},
    format::PayloadParams,
    media::{Direction, KeyframeRequestKind as Feedback, MediaKind, Mid, Rid, Rids},
    net::{TcpType, Transmit},
    rtp::{RtpPacket, RtpWrite, SeqNo},
    Candidate, Event, Rtc,
};
use tokio::sync::{broadcast, mpsc};

pub(crate) type Id = Arc<str>;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Source {
    publisher: Id,
    mid: Mid,
    kind: Kind,
}

struct Publication {
    source: Source,
    rids: Vec<Rid>,
    demand: Option<Vec<Layer>>,
    needs_g722: bool,
}

impl Publication {
    fn select(&self, layer: Layer) -> Option<Rid> {
        // Browsers use both ascending and descending q/h/f lists. For
        // opaque RID names the publisher signals low-to-high order.
        let conventional = match layer {
            Layer::Low => ["q", "low"],
            Layer::Medium => ["h", "medium"],
            Layer::High => ["f", "high"],
        };
        if let Some(rid) = self
            .rids
            .iter()
            .find(|rid| conventional.contains(&rid.as_ref()))
        {
            return Some(*rid);
        }
        let index = match layer {
            Layer::Low => 0,
            Layer::Medium => 1,
            Layer::High => self.rids.len().saturating_sub(1),
        };
        self.rids
            .get(index)
            .copied()
            .or_else(|| self.rids.last().copied())
    }
}

/// Translate sequence numbers per outgoing SSRC. Preserve holes and reordering
/// within a layer for NACK/RTX, and start a fresh offset at each layer switch.
#[derive(Default)]
struct Sequence {
    base: Option<(u64, u64)>,
    highest: u64,
}
impl Sequence {
    fn translate(&mut self, seq: SeqNo) -> Option<SeqNo> {
        let (input, output) = *self.base.get_or_insert((*seq, self.highest + 1));
        let translated = output.checked_add((*seq).checked_sub(input)?)?;
        self.highest = self.highest.max(translated);
        Some(translated.into())
    }
}

struct Downlink {
    mid: Mid,
    rid: Option<Rid>,
    active: bool,
    sequence: Sequence,
    request: Option<Feedback>,
}

pub(crate) struct Peer {
    pub rtc: Rtc,
    pub room: Id,
    pub ufrag: String,
    pub deadline: Option<Instant>,
    pub transmits: VecDeque<Transmit>,
    pub signals: mpsc::Sender<Server>,
    pending: Option<SdpPendingOffer>,
    inputs: HashMap<Mid, Publication>,
    outputs: HashMap<Source, Downlink>,
    choices: HashMap<(Id, Kind), Option<Layer>>,
    slides: HashSet<Mid>,
}

impl Peer {
    pub fn forget(&mut self, id: &Id) {
        self.choices.retain(|(peer, _), _| peer != id);
    }
    pub fn new(cfg: &SfuConfig, room: Id, signals: mpsc::Sender<Server>) -> io::Result<Self> {
        let mut builder = Rtc::builder()
            .set_crypto_provider(Arc::new(rind_str0m::default_provider()))
            .set_ice_lite(true)
            // Local stats and the on-wire RTCP reports have independent clocks.
            .set_stats_interval(Some(Duration::from_secs(1)))
            .set_rtcp_report_interval_audio(Duration::from_secs(1))
            .set_rtcp_report_interval_video(Duration::from_secs(1))
            .set_rtp_mode(true)
            .clear_codecs()
            .enable_opus(true, false)
            .enable_g722(true, false)
            .enable_pcmu(true, false)
            .enable_pcma(true, false);
        builder
            .codec_config()
            .add_h264(108.into(), Some(109.into()), true, 0x42e01f);
        let mut rtc = builder.enable_vp8(true).build(Instant::now());
        for &ip in &cfg.advertised_ips {
            rtc.add_local_candidate(
                Candidate::host((ip, cfg.udp_mux_port).into(), "udp").map_err(invalid)?,
            );
            let tcp = Candidate::builder()
                .tcp()
                .host((ip, cfg.ice_tcp_port).into())
                .tcptype(TcpType::Passive)
                .build()
                .map_err(invalid)?;
            rtc.add_local_candidate(tcp);
        }
        let ufrag = rtc.direct_api().local_ice_credentials().ufrag;
        Ok(Self {
            rtc,
            room,
            ufrag,
            deadline: None,
            transmits: VecDeque::new(),
            signals,
            pending: None,
            inputs: HashMap::new(),
            outputs: HashMap::new(),
            choices: HashMap::new(),
            slides: HashSet::new(),
        })
    }

    fn emit(&mut self, msg: Server) -> io::Result<()> {
        self.signals.try_send(msg).map_err(|_| {
            self.rtc.disconnect();
            io::Error::new(io::ErrorKind::BrokenPipe, "signaling queue closed or full")
        })
    }

    pub fn signal(&mut self, msg: Client) -> io::Result<()> {
        match msg {
            Client::SdpOffer { sdp } => {
                if self.pending.is_some() {
                    return Err(invalid("answer outstanding SFU offer before renegotiating"));
                }
                let offer = SdpOffer::from_sdp_string(&sdp).map_err(invalid)?;
                let answer = self.rtc.sdp_api().accept_offer(offer).map_err(invalid)?;
                self.slides = sdp
                    .split("\nm=")
                    .skip(1)
                    .filter(|m| m.lines().any(|v| v == "a=content:slides"))
                    .filter_map(|m| {
                        m.lines()
                            .find_map(|l| l.strip_prefix("a=mid:"))
                            .map(Mid::from)
                    })
                    .collect();
                self.emit(Server::SdpAnswer {
                    sdp: answer.to_sdp_string(),
                })
            }
            Client::SdpAnswer { sdp } => {
                let answer = SdpAnswer::from_sdp_string(&sdp).map_err(invalid)?;
                let pending = self
                    .pending
                    .take()
                    .ok_or_else(|| invalid("no outstanding SFU offer"))?;
                self.rtc
                    .sdp_api()
                    .accept_answer(pending, answer)
                    .map_err(invalid)
            }
            Client::IceCandidate { candidate, .. } => {
                let raw = candidate.trim();
                if !raw.is_empty()
                    && !raw
                        .split_whitespace()
                        .nth(4)
                        .is_some_and(|host| host.ends_with(".local"))
                {
                    let ice = Candidate::from_sdp_string(raw.strip_prefix("a=").unwrap_or(raw))
                        .map_err(invalid)?;
                    self.rtc.add_remote_candidate(ice);
                }
                Ok(())
            }
            _ => Err(invalid("not an SFU signaling message")),
        }
    }

    fn publish(&mut self, id: &Id, mid: Mid) {
        if self.outputs.values().any(|out| out.mid == mid) {
            return;
        }
        let Some(media) = self
            .rtc
            .media(mid)
            .filter(|m| m.direction().is_receiving() && !m.disabled())
        else {
            self.inputs.remove(&mid);
            return;
        };
        let kind = if media.kind() == MediaKind::Audio {
            Kind::Audio
        } else if self.slides.contains(&mid)
            || media.track_id().to_ascii_lowercase().contains("screen")
            || media.stream_id().to_ascii_lowercase().contains("screen")
            || self
                .inputs
                .values()
                .any(|p| p.source.kind == Kind::Camera && p.source.mid != mid)
        {
            Kind::ScreenShare
        } else {
            Kind::Camera
        };
        let rids = match media.rids_rx() {
            Rids::Specific(r) => r.clone(),
            _ => vec![],
        };
        self.inputs.insert(
            mid,
            Publication {
                source: Source {
                    publisher: id.clone(),
                    mid,
                    kind,
                },
                rids,
                demand: None,
                needs_g722: kind == Kind::Audio
                    && media.remote_pts().contains(&9.into())
                    && !self.rtc.codec_config().params().iter().any(|p| {
                        p.spec().codec == crate::Codec::Opus && media.remote_pts().contains(&p.pt())
                    }),
            },
        );
    }

    /// Store only overrides. An absent choice already subscribes at high quality.
    pub fn set_subscription(&mut self, publisher: Id, kind: Kind, choice: Option<Layer>) -> bool {
        let key = (publisher, kind);
        if choice == Some(Layer::High) {
            return self.choices.remove(&key).is_some();
        }
        if self.choices.get(&key) == Some(&choice) {
            return false;
        }
        self.choices.insert(key, choice);
        true
    }

    fn choice(&self, source: &Source) -> Option<Layer> {
        self.choices
            .get(&(source.publisher.clone(), source.kind))
            .copied()
            .unwrap_or(Some(Layer::High))
    }

    fn reconcile(&mut self, available: &[&Publication]) {
        if !self.rtc.is_connected() {
            return;
        }
        let mut removed = Vec::new();
        let mut added = Vec::new();
        for track in available {
            let source = &track.source;
            let choice = self.choice(source);
            if let Some(out) = self.outputs.get_mut(source) {
                let rid = choice.and_then(|layer| track.select(layer));
                let active = choice.is_some()
                    && self
                        .rtc
                        .media(out.mid)
                        .is_some_and(|m| m.direction().is_sending() && !m.disabled());
                if out.rid != rid || active != out.active {
                    out.sequence.base = None;
                    out.request = (active && source.kind != Kind::Audio).then_some(Feedback::Pli);
                    out.active = active;
                    out.rid = rid;
                }
            } else if let Some(layer) = choice {
                added.push((source, track.select(layer)));
            }
        }
        let current: HashSet<_> = available.iter().map(|t| &t.source).collect();
        for (source, out) in &mut self.outputs {
            if !current.contains(source) {
                out.active = false;
                removed.push(source.clone());
            }
        }
        if self.pending.is_some() || (added.is_empty() && removed.is_empty()) {
            return;
        }
        let mut changes = self.rtc.sdp_api();
        for source in removed {
            if let Some(out) = self.outputs.remove(&source) {
                changes.stop_media(out.mid);
            }
        }
        for (source, rid) in added {
            let kind = if source.kind == Kind::Audio {
                MediaKind::Audio
            } else {
                MediaKind::Video
            };
            let stream = if source.kind == Kind::ScreenShare {
                format!("{}-screen", source.publisher)
            } else {
                source.publisher.to_string()
            };
            let track = format!("{}-{}", stream, source.mid);
            let mid = changes.add_media(kind, Direction::SendOnly, Some(stream), Some(track), None);
            self.outputs.insert(
                source.clone(),
                Downlink {
                    mid,
                    rid,
                    active: false,
                    sequence: Sequence::default(),
                    request: None,
                },
            );
        }
        if let Some((offer, pending)) = changes.apply() {
            self.pending = Some(pending);
            let mut sdp = offer.to_sdp_string();
            // Desktop/mobile endpoints without an Opus provider publish G.722.
            // Prefer the same wire format in the browser's uplink when those
            // endpoints join. Keep all negotiated PTs for existing streams.
            if available.iter().any(|track| track.needs_g722) {
                sdp = prefer_g722(&sdp);
            }
            let _ = self.emit(Server::SdpOffer { sdp });
        }
    }

    fn send(
        &mut self,
        source: &Source,
        rid: Option<Rid>,
        params: PayloadParams,
        packet: &RtpPacket,
    ) -> bool {
        let Some(out) = self
            .outputs
            .get_mut(source)
            .filter(|v| v.active && v.rid == rid)
        else {
            return false;
        };
        let Some(pt) = self.rtc.codec_config().match_params(params).map(|p| p.pt()) else {
            return false;
        };
        if !self
            .rtc
            .media(out.mid)
            .is_some_and(|m| m.remote_pts().contains(&pt))
        {
            return false;
        }
        let mut direct = self.rtc.direct_api();
        let Some(tx) = direct.stream_tx_by_mid(out.mid, None) else {
            return false;
        };
        let Some(seq) = out.sequence.translate(packet.seq_no) else {
            return false;
        };
        let h = &packet.header;
        let extensions = str0m::media::ExtensionValues {
            audio_level: h.ext_vals.audio_level,
            voice_activity: h.ext_vals.voice_activity,
            video_orientation: h.ext_vals.video_orientation,
            video_content_type: h.ext_vals.video_content_type,
            ..Default::default()
        };
        tx.write_rtp(
            RtpWrite::new(
                pt,
                seq,
                h.timestamp,
                packet.timestamp,
                packet.payload.clone(),
            )
            .marker(h.marker)
            .ext_vals(extensions)
            .nackable(source.kind != Kind::Audio),
        );
        true
    }
}

pub(crate) struct Router {
    // Rebuilt on topology changes, so RTP never scans unrelated meetings.
    subscribers: HashMap<Source, Vec<Id>>,
    pub peers: HashMap<Id, Peer>,
    pub dirty: HashSet<Id>,
    pub audio: broadcast::Sender<AudioTapEvent>,
    pub demand: broadcast::Sender<LayerDemand>,
}

impl Router {
    pub fn new(
        audio: broadcast::Sender<AudioTapEvent>,
        demand: broadcast::Sender<LayerDemand>,
    ) -> Self {
        Self {
            peers: HashMap::new(),
            dirty: HashSet::new(),
            subscribers: HashMap::new(),
            audio,
            demand,
        }
    }
    pub fn reconcile(&mut self, room: &Id) {
        let ids: Vec<_> = self
            .peers
            .iter()
            .filter(|(_, p)| p.room == *room)
            .map(|(id, _)| id.clone())
            .collect();
        self.subscribers.retain(|source, _| {
            self.peers
                .get(&source.publisher)
                .is_some_and(|p| p.room != *room)
        });
        for id in &ids {
            let mut peer = self.peers.remove(id).unwrap();
            let available: Vec<_> = self
                .peers
                .values()
                .filter(|p| p.room == *room)
                .flat_map(|p| p.inputs.values())
                .collect();
            peer.reconcile(&available);
            for (source, out) in &peer.outputs {
                if out.active {
                    self.subscribers
                        .entry(source.clone())
                        .or_default()
                        .push(id.clone());
                }
            }
            self.peers.insert(id.clone(), peer);
            self.dirty.insert(id.clone());
        }
        for id in ids {
            let mut peer = self.peers.remove(&id).unwrap();
            for track in peer.inputs.values_mut() {
                if track.source.kind == Kind::Audio {
                    continue;
                }
                let mut layers = vec![];
                for subscriber in self.peers.values_mut().filter(|p| p.room == *room) {
                    let choice = subscriber.choice(&track.source);
                    if let Some(out) = subscriber
                        .outputs
                        .get_mut(&track.source)
                        .filter(|out| out.active)
                    {
                        if let Some(layer) = choice {
                            if !layers.contains(&layer) {
                                layers.push(layer);
                            }
                        }
                        if let Some(kind) = out.request {
                            if let Some(stream) = peer
                                .rtc
                                .direct_api()
                                .stream_rx_by_mid(track.source.mid, out.rid)
                            {
                                stream.request_keyframe(kind);
                                out.request = None;
                            }
                        }
                    }
                }
                layers.sort_by_key(|layer| *layer as u8);
                if track.demand.as_ref() != Some(&layers) {
                    let _ = self.demand.send(LayerDemand {
                        meeting_code: room.to_string(),
                        peer_id: id.to_string(),
                        track_kind: track.source.kind,
                        layers: layers.clone(),
                    });
                    track.demand = Some(layers);
                }
            }
            self.peers.insert(id, peer);
        }
    }

    pub fn event(&mut self, id: &Id, event: Event) -> bool {
        let peer = self.peers.get_mut(id).unwrap();
        match event {
            Event::Connected => return true,
            Event::MediaAdded(e) => {
                peer.publish(id, e.mid);
                return true;
            }
            Event::MediaChanged(e) => {
                peer.publish(id, e.mid);
                return true;
            }
            Event::KeyframeRequest(req) => {
                if let Some((source, rid)) = peer
                    .outputs
                    .iter()
                    .find(|(_, o)| o.mid == req.mid && o.active)
                    .map(|(s, o)| (s.clone(), o.rid))
                {
                    if let Some(publisher) = self.peers.get_mut(&source.publisher) {
                        if let Some(stream) =
                            publisher.rtc.direct_api().stream_rx_by_mid(source.mid, rid)
                        {
                            stream.request_keyframe(req.kind);
                            self.dirty.insert(source.publisher.clone());
                        }
                    }
                }
            }
            Event::RtpPacket(packet) => self.forward(id, packet),
            _ => {}
        }
        false
    }

    fn forward(&mut self, id: &Id, packet: RtpPacket) {
        let peer = self.peers.get_mut(id).unwrap();
        let mut direct = peer.rtc.direct_api();
        let Some(stream) = direct.stream_rx(&packet.header.ssrc) else {
            return;
        };
        let (mid, rid) = (stream.mid(), stream.rid());
        let Some(track) = peer.inputs.get(&mid) else {
            return;
        };
        let source = track.source.clone();
        let Some(&params) = peer
            .rtc
            .codec_config()
            .find(|p| p.pt() == packet.header.payload_type)
        else {
            return;
        };
        if source.kind == Kind::Audio && self.audio.receiver_count() > 0 {
            let _ = self.audio.send(AudioTapEvent {
                meeting_code: peer.room.to_string(),
                peer_id: id.to_string(),
                rtp_timestamp: packet.header.timestamp,
                codec: params.spec().codec,
                payload_bytes: packet.payload.clone(),
            });
        }
        let Some(destinations) = self.subscribers.get(&source) else {
            return;
        };
        let mut request = None;
        for dest in destinations {
            let Some(subscriber) = self.peers.get_mut(dest) else {
                continue;
            };
            if subscriber.send(&source, rid, params, &packet) {
                self.dirty.insert(dest.clone());
                // Simulcast streams often don't acquire an SSRC until first RTP.
                request = subscriber
                    .outputs
                    .get_mut(&source)
                    .and_then(|o| o.request.take())
                    .or(request);
            }
        }
        if let Some(kind) = request {
            if let Some(stream) = self
                .peers
                .get_mut(id)
                .unwrap()
                .rtc
                .direct_api()
                .stream_rx_by_mid(mid, rid)
            {
                stream.request_keyframe(kind);
            }
        }
    }
}

fn prefer_g722(sdp: &str) -> String {
    let mut result = String::with_capacity(sdp.len());
    for line in sdp.lines() {
        if line.starts_with("m=audio ") {
            let mut fields: Vec<_> = line.split_ascii_whitespace().collect();
            if let Some(i) = fields.iter().skip(3).position(|v| *v == "9") {
                fields[3..=3 + i].rotate_right(1);
            }
            result.push_str(&fields.join(" "));
        } else {
            result.push_str(line);
        }
        result.push_str("\r\n");
    }
    result
}
