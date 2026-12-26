//! Shard-local Hagency signaling adapter. FluxRTC owns ICE, DTLS, RTP,
//! sequence translation, retransmission history and generational routing.
use crate::{
    invalid,
    sdp::{self, TrackInfo},
    AudioTapEvent, Command, LayerDemand,
};
use fluxrtc_core::{EdgeReader, Router, SubscriptionOptions};
use fluxrtc_proto::{
    CodecKind, DownlinkKey, EgressSink, EntityKind, IngressPacketRef, KeyframeDemand, MediaKind,
    PacketRewrite, PeerKey, RoomEpoch, RoomKey, ScopeEpoch, SendOutcome, TemporalLayer, Tick,
    TrackKey, VoiceScope,
};
use fluxrtc_transport::{
    str0m::{
        format::Codec,
        media::{Direction, KeyframeRequestKind, MediaKind as Media, Mid, Rid},
        Candidate, Event,
    },
    Inbound, PeerEvent, Shard,
};
use hagency_meet_proto::{
    ClientSignalMsg as Client, MediaTrackKind as Kind, ServerSignalMsg as Server,
    VideoQualityLayer as Layer,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    time::{Duration, Instant},
};
use tokio::sync::{broadcast, mpsc};

type Source = (PeerKey, Mid);
struct Publication {
    stream: String,
    info: TrackInfo,
    track: TrackKey,
    reader: EdgeReader,
    codec: CodecKind,
    demand: Option<Vec<Layer>>,
    requests: HashMap<Option<Rid>, KeyframeDemand>,
    waiting: bool,
    early: VecDeque<Inbound>,
}
struct Output {
    mid: Mid,
    link: Option<DownlinkKey>,
    rid: Option<Rid>,
    last_ssrc: Option<u32>,
}
impl Output {
    fn revoke(&mut self, r: &mut Router, s: &mut Shard) {
        if let Some(link) = self.link.take() {
            let _ = s.with_peer(link.peer, |p| {
                p.unbind(link);
                Ok(())
            });
            let _ = r.unsubscribe(link, &mut Vec::new());
        }
    }
}
#[derive(Default)]
struct Choices(HashMap<(PeerKey, Kind), Option<Layer>>);
impl Choices {
    fn get(&self, key: (PeerKey, Kind)) -> Option<Layer> {
        self.0.get(&key).copied().unwrap_or(Some(Layer::High))
    }
    fn set(&mut self, key: (PeerKey, Kind), choice: Option<Layer>) -> bool {
        if self.get(key) == choice {
            return false;
        }
        if choice == Some(Layer::High) {
            self.0.remove(&key);
        } else {
            self.0.insert(key, choice);
        }
        true
    }
}
struct Member {
    id: String,
    signals: mpsc::Sender<Server>,
    choices: Choices,
    connected: bool,
    pending: bool,
    retired: HashSet<Mid>,
    changed: bool,
    outputs: HashMap<Source, Output>,
}

struct Room {
    code: String,
    local: RoomKey,
    members: HashMap<PeerKey, Member>,
    tracks: HashMap<Source, Publication>,
}
pub(super) struct State {
    origin: Instant,
    router: Router,
    rooms: HashMap<RoomKey, Room>,
    audio: broadcast::Sender<AudioTapEvent>,
    demand: broadcast::Sender<LayerDemand>,
}
fn routing(e: fluxrtc_core::RouterError) -> io::Error {
    io::Error::other(format!("{e:?}"))
}
fn media_kind(k: Kind) -> MediaKind {
    match k {
        Kind::Audio => MediaKind::Audio,
        Kind::Camera => MediaKind::Camera,
        Kind::ScreenShare => MediaKind::ScreenShare,
    }
}
fn codec(c: CodecKind) -> Codec {
    match c {
        CodecKind::Opus => Codec::Opus,
        CodecKind::Pcmu => Codec::PCMU,
        CodecKind::Pcma => Codec::PCMA,
        CodecKind::G722 => Codec::G722,
        CodecKind::Vp8 => Codec::Vp8,
        CodecKind::H264 => Codec::H264,
    }
}
impl State {
    pub fn new(
        audio: broadcast::Sender<AudioTapEvent>,
        demand: broadcast::Sender<LayerDemand>,
    ) -> Self {
        Self {
            origin: Instant::now(),
            // Only live edge snapshots are needed for opaque forwarding.
            router: Router::with_cache_limits(fluxrtc_core::CacheLimits {
                packets: 0,
                max_age_us: 0,
            }),
            rooms: HashMap::new(),
            audio,
            demand,
        }
    }
    fn now(&self) -> Tick {
        Tick(self.origin.elapsed().as_micros() as u64)
    }
    pub fn command(
        &mut self,
        s: &mut Shard,
        wire: RoomKey,
        id: String,
        cmd: Command,
    ) -> io::Result<()> {
        let now = self.now();
        let r = &mut self.router;
        if let Command::Join(code, signals) = cmd {
            let room = match self.rooms.entry(wire) {
                std::collections::hash_map::Entry::Vacant(e) => e.insert(Room {
                    local: r.create_room(&code, RoomEpoch(1)).map_err(routing)?,
                    code,
                    members: HashMap::new(),
                    tracks: HashMap::new(),
                }),
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            };
            let key = r
                .add_peer(room.local, &id, None, EntityKind::Human)
                .map_err(routing)?;
            if let Err(e) = s.join(wire, key, true) {
                let _ = r.remove_peer(key, &mut Vec::new());
                if room.members.is_empty() {
                    let _ = r.remove_room(room.local, &mut Vec::new());
                    self.rooms.remove(&wire);
                }
                return Err(e);
            }
            room.members.insert(
                key,
                Member {
                    id,
                    signals,
                    connected: false,
                    pending: false,
                    changed: false,
                    retired: HashSet::new(),
                    choices: Choices::default(),
                    outputs: HashMap::new(),
                },
            );
            return Ok(());
        }
        let room = self.rooms.get_mut(&wire).ok_or(io::ErrorKind::NotFound)?;
        let key = room.key(&id).ok_or(io::ErrorKind::NotFound)?;
        match cmd {
            Command::Leave => {
                s.leave(key)?;
                room.members.remove(&key);
                for m in room.members.values_mut() {
                    m.choices.0.retain(|(k, _), _| *k != key);
                }
                room.retire_if(r, s, key, |_| true);
                r.remove_peer(key, &mut Vec::new()).map_err(routing)?;
                if room.members.is_empty() {
                    r.remove_room(room.local, &mut Vec::new())
                        .map_err(routing)?;
                    self.rooms.remove(&wire);
                    return Ok(());
                }
            }
            Command::Signal(Client::SetSubscription {
                peer_id,
                track_kind,
                layer,
                enabled,
            }) => {
                let publisher = room
                    .key(&peer_id)
                    .filter(|k| *k != key)
                    .ok_or_else(|| invalid("publisher not in room"))?;
                if !room
                    .members
                    .get_mut(&key)
                    .unwrap()
                    .choices
                    .set((publisher, track_kind), enabled.then_some(layer))
                {
                    return Ok(());
                }
            }
            Command::Signal(Client::IceCandidate { candidate, .. }) => {
                let raw = candidate.trim();
                if raw.is_empty()
                    || raw
                        .split_ascii_whitespace()
                        .nth(4)
                        .is_some_and(|h| h.ends_with(".local"))
                {
                    return Ok(());
                }
                let ice = Candidate::from_sdp_string(raw.strip_prefix("a=").unwrap_or(raw))
                    .map_err(invalid)?;
                return s.with_peer(key, |peer| peer.remote_candidate(ice));
            }
            Command::Signal(Client::SdpOffer { sdp }) => {
                if room.members[&key].pending {
                    return Err(invalid("answer outstanding SFU offer before renegotiating"));
                }
                // Reserve before mutating the peer so backpressure never
                // leaves local and remote descriptions out of sync.
                let permit = room.members[&key]
                    .signals
                    .try_reserve()
                    .map_err(|_| io::ErrorKind::BrokenPipe)?;
                let answer = s.with_peer(key, |p| p.answer(&sdp))?;
                let info = sdp::publications(&sdp, &answer);
                permit.send(Server::SdpAnswer { sdp: answer });
                room.renegotiated(r, key);
                room.retire_if(r, s, key, |old| !info.contains(old));
                for info in info {
                    let src = (key, info.mid);
                    if room.tracks.contains_key(&src)
                        || room.members[&key]
                            .outputs
                            .values()
                            .any(|o| o.mid == info.mid)
                        || room.members[&key].retired.contains(&info.mid)
                    {
                        continue;
                    }
                    let codec = info.codecs[0];
                    let track = r
                        .publish_public(key, &info.mid, media_kind(info.kind), codec, info.layers())
                        .map_err(routing)?;
                    room.tracks.insert(
                        src,
                        Publication {
                            stream: if info.kind == Kind::ScreenShare {
                                format!("{id}-screen")
                            } else {
                                id.clone()
                            },
                            info,
                            track,
                            reader: r.reader(track).expect("published track"),
                            codec,
                            demand: None,
                            requests: HashMap::new(),
                            waiting: false,
                            early: VecDeque::new(),
                        },
                    );
                }
            }
            Command::Signal(Client::SdpAnswer { sdp }) => {
                if !room.members[&key].pending {
                    return Err(invalid("no outstanding SFU offer"));
                }
                s.with_peer(key, |p| p.accept(&sdp))?;
                room.renegotiated(r, key);
                // The answer can also disable a previously published MID.
                // Preserve the original send RID order and MSID for survivors.
                let active = sdp::sending_mids(&sdp);
                room.retire_if(r, s, key, |info| !active.contains(&info.mid));
            }
            _ => return Err(invalid("not an SFU signaling message")),
        }
        room.reconcile(r, s, wire, now, &self.demand);
        Ok(())
    }
    pub fn event(&mut self, s: &mut Shard, wire: RoomKey, key: PeerKey, event: PeerEvent) {
        let now = self.now();
        let Some(room) = self.rooms.get_mut(&wire) else {
            return;
        };
        let Some(member) = room.members.get_mut(&key) else {
            return;
        };
        let r = &mut self.router;
        match event {
            PeerEvent::Rtc(event) => match *event {
                Event::Connected => {
                    member.connected = true;
                    room.reconcile(r, s, wire, now, &self.demand);
                }
                Event::KeyframeRequest(req) => {
                    if let Some((&src, out)) = member
                        .outputs
                        .iter()
                        .find(|(_, o)| o.mid == req.mid && o.link.is_some())
                    {
                        let kind = match req.kind {
                            KeyframeRequestKind::Pli => KeyframeDemand::Pli,
                            KeyframeRequestKind::Fir => KeyframeDemand::Fir,
                        };
                        let _ = s.with_peer(src.0, |p| p.request_keyframe(src.1, out.rid, kind));
                    }
                }
                _ => {}
            },
            PeerEvent::Media(input) => {
                let src = (key, input.mid);
                let Some(t) = room.tracks.get_mut(&src) else {
                    return;
                };
                if !t.info.codecs.contains(&input.codec) || t.info.quality(input.rid).is_none() {
                    return;
                }
                if t.info.kind == Kind::Audio && self.audio.receiver_count() > 0 {
                    let _ = self.audio.send(AudioTapEvent {
                        meeting_code: room.code.clone(),
                        peer_id: member.id.clone(),
                        rtp_timestamp: input.header.rtp_timestamp,
                        codec: codec(input.codec),
                        payload_bytes: input.payload.clone(),
                    });
                }
                if t.codec != input.codec {
                    // A negotiated sender can change PT without a new offer.
                    for peer in room.members.values_mut() {
                        if let Some(o) = peer.outputs.get_mut(&src) {
                            o.revoke(r, s);
                        }
                    }
                    let _ = r.unpublish(t.track);
                    let Ok(track) = r.publish_public(
                        key,
                        &input.mid,
                        media_kind(t.info.kind),
                        input.codec,
                        t.info.layers(),
                    ) else {
                        return;
                    };
                    t.track = track;
                    t.reader = r.reader(track).expect("published track");
                    t.codec = input.codec;
                    t.early.clear();
                    room.reconcile(r, s, wire, now, &self.demand);
                }
                room.send(r, s, wire, src, input, now);
            }
        }
    }
}

impl Room {
    fn key(&self, id: &str) -> Option<PeerKey> {
        self.members
            .iter()
            .find_map(|(&key, m)| (m.id == id).then_some(key))
    }
    fn renegotiated(&mut self, r: &mut Router, key: PeerKey) {
        // FluxRTC invalidates all TX bindings after successful negotiation.
        let member = self.members.get_mut(&key).unwrap();
        member.pending = false;
        for o in member.outputs.values_mut() {
            if let Some(link) = o.link.take() {
                let _ = r.unsubscribe(link, &mut Vec::new());
            }
        }
    }
    fn retire_if(
        &mut self,
        r: &mut Router,
        s: &mut Shard,
        key: PeerKey,
        retire: impl Fn(&TrackInfo) -> bool,
    ) {
        self.tracks.retain(|src, t| {
            if src.0 != key || !retire(&t.info) {
                return true;
            }
            for member in self.members.values_mut() {
                if let Some(mut out) = member.outputs.remove(src) {
                    out.revoke(r, s);
                    member.retired.insert(out.mid);
                    member.changed = true;
                }
            }
            let _ = r.unpublish(t.track);
            false
        });
    }

    fn reconcile(
        &mut self,
        r: &mut Router,
        s: &mut Shard,
        wire: RoomKey,
        now: Tick,
        demand: &broadcast::Sender<LayerDemand>,
    ) {
        let mut sources: Vec<_> = self.tracks.keys().copied().collect();
        sources.sort_by_key(|src| (self.tracks[src].info.kind as u8, src.0));
        for t in self.tracks.values_mut() {
            t.waiting = false;
        }
        for (&dst, member) in &mut self.members {
            if !member.connected {
                continue;
            }
            let mut add = None;
            for &src in &sources {
                if src.0 == dst {
                    continue;
                }
                let t = self.tracks.get_mut(&src).unwrap();
                let choice = member.choices.get((src.0, t.info.kind));
                let Some(out) = member.outputs.get_mut(&src) else {
                    if choice.is_some() {
                        add.get_or_insert(src);
                        t.waiting = true;
                    }
                    continue;
                };
                let Some(layer) = choice else {
                    out.revoke(r, s);
                    continue;
                };
                let rid = t.info.rid(layer);
                if out.link.is_some() && out.rid == rid {
                    continue;
                }
                out.revoke(r, s);
                let result = s.with_peer(dst, |peer| {
                    let b = peer.preview_binding_for(out.mid, None, t.codec)?;
                    let opts = SubscriptionOptions {
                        dst_ssrc: b.ssrc,
                        dst_pt: b.pt,
                        layer: t.info.quality(rid).unwrap(),
                        temporal: TemporalLayer::Tl2,
                    };
                    let link = r
                        .subscribe(t.track, dst, opts, now, &mut Vec::new())
                        .map_err(routing)?;
                    if let Err(e) = peer.bind(link, out.mid, None, t.codec, ScopeEpoch(0)) {
                        let _ = r.unsubscribe(link, &mut Vec::new());
                        return Err(e);
                    }
                    Ok(link)
                });
                if let Ok(link) = result {
                    out.rid = rid;
                    out.link = Some(link);
                    if t.info.kind != Kind::Audio {
                        t.requests.insert(rid, KeyframeDemand::Pli);
                    }
                } else if member.pending {
                    t.waiting = true;
                }
            }
            if !member.pending && (member.changed || add.is_some()) {
                let Ok(permit) = member.signals.try_reserve() else {
                    tracing::warn!("SFU signaling queue unavailable");
                    continue;
                };
                let g722 = self
                    .tracks
                    .iter()
                    .any(|(src, t)| src.0 != dst && t.info.needs_g722());
                let (kind, dir, stream) = if let Some(src) = add {
                    let kind = self.tracks[&src].info.kind;
                    let stream = self.tracks[&src].stream.clone();
                    (
                        if kind == Kind::Audio {
                            Media::Audio
                        } else {
                            Media::Video
                        },
                        Direction::SendOnly,
                        stream,
                    )
                } else {
                    (Media::Audio, Direction::Inactive, String::from("inactive"))
                };
                if let Ok((mid, sdp)) = s.with_peer(dst, |p| p.offer(kind, dir, stream)) {
                    if let Some(src) = add {
                        member.outputs.insert(
                            src,
                            Output {
                                mid,
                                link: None,
                                rid: None,
                                last_ssrc: None,
                            },
                        );
                    } else {
                        member.retired.insert(mid);
                    }
                    member.pending = true;
                    member.changed = false;
                    let sdp = sdp::offer(sdp, &member.retired, g722);
                    permit.send(Server::SdpOffer { sdp });
                }
            }
        }
        for src in sources {
            let t = self.tracks.get_mut(&src).unwrap();
            if t.info.kind != Kind::Audio {
                let mut layers = Vec::new();
                for (&key, m) in &self.members {
                    if key == src.0
                        || !m.connected
                        || !m
                            .outputs
                            .get(&src)
                            .is_some_and(|out| out.link.is_some() || m.pending)
                    {
                        continue;
                    }
                    if let Some(q) = m.choices.get((src.0, t.info.kind)) {
                        if !layers.contains(&q) {
                            layers.push(q)
                        }
                    }
                }
                layers.sort_by_key(|q| *q as u8);
                if t.demand.as_ref() != Some(&layers) {
                    let _ = demand.send(LayerDemand {
                        meeting_code: self.code.clone(),
                        peer_id: self.members[&src.0].id.clone(),
                        track_kind: t.info.kind,
                        layers: layers.clone(),
                    });
                    t.demand = Some(layers);
                }
                t.requests.retain(|&rid, &mut kind| {
                    !s.with_peer(src.0, |p| p.request_keyframe(src.1, rid, kind))
                        .unwrap_or(false)
                });
            }
            if t.early.is_empty() {
                continue;
            }
            if !t.reader.load_guard().edges.is_empty() {
                for input in std::mem::take(&mut t.early) {
                    if input.arrival.elapsed() < Duration::from_millis(250) {
                        self.send(r, s, wire, src, input, now);
                    }
                }
            } else if !t.waiting {
                t.early.clear();
            }
        }
    }

    fn send(
        &mut self,
        r: &Router,
        s: &mut Shard,
        wire: RoomKey,
        src: Source,
        input: Inbound,
        now: Tick,
    ) {
        let Some(t) = self.tracks.get_mut(&src) else {
            return;
        };
        let edges = t.reader.load_guard();
        if edges.edges.is_empty() {
            // Peer::offer adds a single track at a time. Keep a short bounded
            // prefix during the initial SDP exchange, never after unsubscribe.
            if t.waiting && input.payload.len() <= 2048 {
                while t
                    .early
                    .front()
                    .is_some_and(|p| p.arrival.elapsed() >= Duration::from_millis(250))
                {
                    t.early.pop_front();
                }
                if t.early.len() < 256 {
                    t.early.push_back(input);
                }
            }
            return;
        }
        if let Some(kind) = t.requests.remove(&input.rid) {
            let _ = s.with_peer(src.0, |p| p.request_keyframe(src.1, input.rid, kind));
        }
        let Some(layer) = t.info.quality(input.rid) else {
            return;
        };
        let packet = IngressPacketRef {
            room: wire,
            publisher: src.0,
            track: t.track,
            kind: media_kind(t.info.kind),
            codec: t.codec,
            layer: (t.info.kind != Kind::Audio).then_some(layer),
            scope: &VoiceScope::Public,
            scope_epoch: edges.epoch,
            header: input.header,
            video_meta: None,
            payload: &input.payload,
            arrival: now,
        };
        // Hagency forwards opaque RTP, including IDRs with out-of-band
        // config. Use Router's live edge snapshot without a GOP replay gate.
        let mut sink = s.fanout(&input.payload);
        for edge in &edges.edges {
            if edge.target_layer != layer || !r.downlink_valid(t.track, edge, now) {
                continue;
            }
            let Some(out) = self
                .members
                .get_mut(&edge.downlink.peer)
                .and_then(|m| m.outputs.get_mut(&src))
                .filter(|o| o.link == Some(edge.downlink) && o.rid == input.rid)
            else {
                continue;
            };
            let rewrite = PacketRewrite {
                dst_pt: edge.dst_pt,
                dst_ssrc: edge.dst_ssrc,
                layer,
                scope_epoch: edge.scope_epoch,
                reset_seq_anchor: out.last_ssrc != Some(input.header.ssrc),
            };
            if sink.try_send(edge, &packet, rewrite) == SendOutcome::Queued {
                out.last_ssrc = Some(input.header.ssrc);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_effective_subscription_changes_dirty_the_room() {
        let mut choices = Choices::default();
        let key = (PeerKey::new(1, 1), Kind::ScreenShare);
        for (layer, enabled, changed) in [
            (Layer::High, true, false),
            (Layer::Low, true, true),
            (Layer::Low, true, false),
            (Layer::Low, false, true),
            (Layer::Medium, false, false),
            (Layer::High, true, true),
            (Layer::High, true, false),
        ] {
            assert_eq!(choices.set(key, enabled.then_some(layer)), changed);
        }
    }
}
