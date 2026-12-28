//! Shard-local Hagency signaling adapter. FluxRTC owns ICE, DTLS, RTP,
//! sequence translation, retransmission history and generational routing.
mod bridge;
mod h264;
use h264::Observation;

use crate::{
    cascade::{Operation, Senders},
    invalid,
    sdp::{self, TrackInfo},
    AudioTapEvent, CascadeControlEvent, CascadeRtpPacket, Command, LayerDemand,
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
    Binding, Inbound, PeerEvent, Shard,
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
    publisher: String,
    stream: String,
    info: TrackInfo,
    track: TrackKey,
    reader: EdgeReader,
    codec: CodecKind,
    levels: h264::Levels,
    demand: Option<Vec<Layer>>,
    requests: HashMap<Option<Rid>, KeyframeDemand>,
    waiting: bool,
    early: VecDeque<Inbound>,
}
struct Output {
    mid: Mid,
    link: Option<DownlinkKey>,
    binding: Option<Binding>,
    demand: Option<Layer>,
    rid: Option<Rid>,
    active: bool,
    last_ssrc: Option<u32>,
}
impl Output {
    // A transport rebind alone is not a new logical subscription.
    fn pause(&mut self) {
        self.active = false;
        self.last_ssrc = None;
    }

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
    fn for_track(&self, publisher: PeerKey, info: &TrackInfo) -> Option<Layer> {
        if info.is_screen_audio {
            self.get((publisher, Kind::ScreenShare))?;
        }
        self.get((publisher, info.kind))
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
    video_target_bps: u64,
    pending: bool,
    retired: HashSet<Mid>,
    rejected: HashSet<Source>,
    last_sdp_bytes: usize,
    changed: bool,
    outputs: HashMap<Source, Output>,
}

struct Room {
    code: String,
    local: RoomKey,
    members: HashMap<PeerKey, Member>,
    remote_peers: HashMap<String, PeerKey>,
    cascade_active: bool,
    tx: Senders,
    tracks: HashMap<Source, Publication>,
}
pub(super) struct State {
    origin: Instant,
    tx: Senders,
    router: Router,
    pending_leaves: VecDeque<PeerKey>,
    leave_drain_active: bool,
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
    #[cfg(test)]
    pub fn new(
        audio: broadcast::Sender<AudioTapEvent>,
        demand: broadcast::Sender<LayerDemand>,
    ) -> Self {
        Self::with_cascade(audio, demand, crate::cascade::channels().0)
    }
    pub fn with_cascade(
        audio: broadcast::Sender<AudioTapEvent>,
        demand: broadcast::Sender<LayerDemand>,
        tx: Senders,
    ) -> Self {
        Self {
            tx,
            origin: Instant::now(),
            pending_leaves: VecDeque::new(),
            leave_drain_active: false,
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
    // In 5b65c33e Shard::leave fails only when reserving a route
    // update, and wraps even a full channel as InvalidInput.
    fn retry_leaves(&mut self, s: &mut Shard) {
        for _ in 0..8 {
            let Some(&key) = self.pending_leaves.front() else {
                break;
            };
            if let Err(e) = s.leave(key) {
                if e.kind() != io::ErrorKind::NotFound {
                    break;
                }
            }
            self.pending_leaves.pop_front();
        }
    }
    pub fn has_pending_leaves(&self) -> bool {
        !self.pending_leaves.is_empty()
    }
    // Both the inline retries and their background continuation share one
    // reservation per shard. Claim and release it under the shard lock so a
    // concurrent leave cannot get lost as the previous drain exits.
    pub fn start_leave_drain(&mut self) -> bool {
        if self.leave_drain_active || !self.has_pending_leaves() {
            return false;
        }
        self.leave_drain_active = true;
        true
    }
    pub fn continue_leave_drain(&mut self, s: &mut Shard) -> bool {
        self.retry_leaves(s);
        self.leave_drain_active = self.has_pending_leaves();
        self.leave_drain_active
    }
    pub fn command(
        &mut self,
        s: &mut Shard,
        wire: RoomKey,
        id: String,
        cmd: Command,
    ) -> io::Result<()> {
        self.retry_leaves(s);
        if let Command::Join(code, _)
        | Command::Cascade(code, Operation::Activate(true) | Operation::Upsert(..)) = &cmd
        {
            if let std::collections::hash_map::Entry::Vacant(e) = self.rooms.entry(wire) {
                e.insert(Room {
                    local: self
                        .router
                        .create_room(code, RoomEpoch(1))
                        .map_err(routing)?,
                    code: code.clone(),
                    members: HashMap::new(),
                    remote_peers: HashMap::new(),
                    cascade_active: false,
                    tx: self.tx.clone(),
                    tracks: HashMap::new(),
                });
            }
        }
        let result = self.apply(s, wire, id, cmd);
        if self.rooms.get(&wire).is_some_and(|room| {
            room.members.is_empty() && room.remote_peers.is_empty() && !room.cascade_active
        }) {
            let room = self.rooms.remove(&wire).unwrap();
            self.router
                .remove_room(room.local, &mut Vec::new())
                .map_err(routing)?;
        }
        result
    }

    pub fn has_room(&self, wire: RoomKey) -> bool {
        self.rooms.contains_key(&wire)
    }

    fn apply(&mut self, s: &mut Shard, wire: RoomKey, id: String, cmd: Command) -> io::Result<()> {
        let now = self.now();
        let r = &mut self.router;
        let room = self.rooms.get_mut(&wire).ok_or(io::ErrorKind::NotFound)?;
        if let Command::Cascade(_, op) = cmd {
            // Feedback cannot change the subscription graph.
            let feedback = matches!(op, Operation::Keyframe(..));
            room.cascade(r, s, &id, op)?;
            if !feedback {
                room.reconcile(r, s, wire, now, &self.demand);
            }
            return Ok(());
        }
        if let Command::Join(_, signals) = cmd {
            if room.remote_peers.contains_key(&id) {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            let key = r
                .add_peer(room.local, &id, None, EntityKind::Human)
                .map_err(routing)?;
            if let Err(e) = s.join(wire, key, true) {
                let _ = r.remove_peer(key, &mut Vec::new());
                return Err(e);
            }
            room.members.insert(
                key,
                Member {
                    id,
                    signals,
                    connected: false,
                    video_target_bps: 0,
                    pending: false,
                    changed: false,
                    retired: HashSet::new(),
                    rejected: HashSet::new(),
                    last_sdp_bytes: 0,
                    choices: Choices::default(),
                    outputs: HashMap::new(),
                },
            );
            return Ok(());
        }
        let Some(key) = room.key(&id) else {
            return if matches!(cmd, Command::Leave) {
                Ok(())
            } else {
                Err(io::ErrorKind::NotFound.into())
            };
        };
        match cmd {
            Command::Leave => {
                // Revoke grants (including queued TCP/UDP media) before any
                // fallible route operation. Events from this generation can
                // no longer publish once its membership has been removed.
                room.retire_if(r, s, key, |_| true);
                let mut departed = room.members.remove(&key).unwrap();
                for out in departed.outputs.values_mut() {
                    out.revoke(r, s);
                }
                if s.leave(key)
                    .is_err_and(|e| e.kind() != io::ErrorKind::NotFound)
                {
                    self.pending_leaves.push_back(key);
                }
                for m in room.members.values_mut() {
                    m.choices.0.retain(|(k, _), _| *k != key);
                }
                r.remove_peer(key, &mut Vec::new()).map_err(routing)?;
            }
            Command::Signal(Client::SetSubscription {
                peer_id,
                track_kind,
                layer,
                enabled,
            }) => {
                let publisher = room
                    .key(&peer_id)
                    .or_else(|| room.remote_peers.get(&peer_id).copied())
                    .filter(|k| *k != key)
                    .ok_or_else(|| invalid("publisher not in room"))?;
                let member = room.members.get_mut(&key).unwrap();
                let before = member.rejected.len();
                if enabled {
                    member.rejected.retain(|src| {
                        let info = &room.tracks[src].info;
                        src.0 != publisher
                            || (info.kind != track_kind
                                && !(track_kind == Kind::ScreenShare && info.is_screen_audio))
                    });
                }
                if !member
                    .choices
                    .set((publisher, track_kind), enabled.then_some(layer))
                    && before == member.rejected.len()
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
                let sdp = sdp::prefer_h264(&sdp);
                let answer = s.with_peer(key, |p| p.answer(&sdp))?;
                let member = &room.members[&key];
                let downlinks = member
                    .outputs
                    .values()
                    .map(|o| o.mid)
                    .chain(member.retired.iter().copied())
                    .collect();
                let info = sdp::publications(&sdp, &answer, &downlinks);
                let sending = sdp::sending_mids(&answer);
                let bytes = answer.len();
                permit.send(Server::SdpAnswer { sdp: answer });
                room.members.get_mut(&key).unwrap().last_sdp_bytes = bytes;
                room.renegotiated(r, s, key, &sending);
                room.retire_if(r, s, key, |old| !info.contains(old));
                for info in info {
                    let src = (key, info.mid);
                    if room.tracks.contains_key(&src) {
                        continue;
                    }
                    let codec = if info.codecs.contains(&CodecKind::H264) {
                        CodecKind::H264
                    } else {
                        info.codecs[0]
                    };
                    room.publish(r, key, &id, info, codec)?;
                }
            }
            Command::Signal(Client::SdpAnswer { sdp }) => {
                if !room.members[&key].pending {
                    return Err(invalid("no outstanding SFU offer"));
                }
                s.with_peer(key, |p| p.accept(&sdp))?;
                room.renegotiated(r, s, key, &sdp::receiving_mids(&sdp));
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
        self.retry_leaves(s);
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
                    let now = Tick(self.origin.elapsed().as_micros() as u64);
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
                        let rid = out.rid;
                        room.keyframe(s, src, rid, kind);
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
                if t.info.kind == Kind::Audio
                    && !t.info.is_screen_audio
                    && self.audio.receiver_count() > 0
                {
                    let _ = self.audio.send(AudioTapEvent {
                        meeting_code: room.code.clone(),
                        peer_id: member.id.clone(),
                        rtp_timestamp: input.header.rtp_timestamp,
                        codec: codec(input.codec),
                        payload_bytes: input.payload.clone(),
                    });
                }
                let codec_changed = t.codec != input.codec;
                if codec_changed {
                    // A negotiated sender can change PT without a new offer.
                    for peer in room.members.values_mut() {
                        peer.rejected.remove(&src);
                        if let Some(o) = peer.outputs.get_mut(&src) {
                            o.binding = None;
                            o.pause();
                            o.revoke(r, s);
                        }
                    }
                    room.tx.unpublish(&room.code, t);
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
                    t.levels = Default::default();
                    room.tx.announce(&room.code, t, room.cascade_active);
                }
                self.forward(s, wire, src, input, codec_changed);
            }
        }
    }

    fn forward(
        &mut self,
        s: &mut Shard,
        wire: RoomKey,
        src: Source,
        input: Inbound,
        codec_changed: bool,
    ) {
        let now = self.now();
        let room = self.rooms.get_mut(&wire).unwrap();
        let t = room.tracks.get_mut(&src).unwrap();
        let r = &mut self.router;
        // Revoke incompatible grants before this very SPS reaches fanout.
        // Also remove the old encoding's SDP-wait prefix before reconcile
        // can replay it to a newly compatible receiver.
        let observation = if input.codec == CodecKind::H264 {
            t.levels.observe(
                input.rid,
                input.header.ssrc,
                input.header.seq_no,
                &input.payload,
            )
        } else {
            Observation::Forward
        };
        let changed = matches!(
            observation,
            Observation::Reconcile | Observation::Invalidate
        );
        if observation == Observation::Invalidate {
            t.requests.insert(input.rid, KeyframeDemand::Pli);
        }
        if changed {
            t.early.retain(|packet| packet.rid != input.rid);
        }
        // On a gap, only outputs losing a grant should request a
        // keyframe. Reconcile handles those transitions, leaving
        // asymmetric single-stream grants and their RTX caches intact.
        if changed || codec_changed || observation == Observation::StrictGap {
            room.reconcile(r, s, wire, now, &self.demand);
        }
        if matches!(observation, Observation::Drop | Observation::Invalidate) {
            return;
        }
        // Never export injected RTP, nor re-export a replayed SDP prefix.
        if room.cascade_active && room.members.contains_key(&src.0) {
            room.tap(src, &input);
        }
        room.send(r, s, wire, src, input, now);
    }
}

impl Room {
    fn key(&self, id: &str) -> Option<PeerKey> {
        self.members
            .iter()
            .find_map(|(&key, m)| (m.id == id).then_some(key))
    }
    fn renegotiated(
        &mut self,
        r: &mut Router,
        s: &mut Shard,
        key: PeerKey,
        sending: &HashSet<Mid>,
    ) {
        // FluxRTC invalidates TX bindings in either negotiation direction.
        // Keep the logical subscription only if the SFU can still send.
        let member = self.members.get_mut(&key).unwrap();
        member.pending = false;
        member.outputs.retain(|src, out| {
            if sending.contains(&out.mid) {
                out.binding = None;
                if let Some(link) = out.link.take() {
                    let _ = r.unsubscribe(link, &mut Vec::new());
                }
                return true;
            }
            out.pause();
            out.revoke(r, s);
            member.retired.insert(out.mid);
            member.rejected.insert(*src);
            false
        });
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
            if self.members.contains_key(&key) {
                self.tx.unpublish(&self.code, t);
            }
            for member in self.members.values_mut() {
                member.rejected.remove(src);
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
        // Allow a 12 Mbps 1440p60 presentation alongside a camera. This is
        // a probing target, so TWCC can still back off under congestion.
        let target_bps = if self.tracks.values().any(|t| t.info.kind != Kind::Audio) {
            16_000_000
        } else {
            0
        };
        for (&dst, member) in &mut self.members {
            if !member.connected {
                continue;
            }
            // Changing the target rearms the pacer. Do this only on room
            // transitions, with no minimum padding demand.
            if member.video_target_bps != target_bps {
                match s.with_peer(dst, |peer| peer.bandwidth_target(0, target_bps)) {
                    Ok(()) => member.video_target_bps = target_bps,
                    Err(err) => tracing::warn!(%err, "could not update TWCC target"),
                }
            }
            let mut add = None;
            for &src in &sources {
                if src.0 == dst {
                    continue;
                }
                let t = self.tracks.get_mut(&src).unwrap();
                let choice = member.choices.for_track(src.0, &t.info);
                let Some(out) = member.outputs.get_mut(&src) else {
                    if choice.is_some() && !member.rejected.contains(&src) {
                        add.get_or_insert(src);
                        t.waiting = true;
                    }
                    continue;
                };
                let previous_demand = out.demand.take();
                let Some(layer) = choice else {
                    out.pause();
                    out.revoke(r, s);
                    continue;
                };
                // Reuse the negotiated parameters until the next SDP or codec
                // change, including while an SPS constraint suspends a link.
                let new_binding = out.binding.is_none();
                if new_binding {
                    out.binding = s
                        .with_peer(dst, |peer| peer.preview_binding_for(out.mid, None, t.codec))
                        .ok();
                }
                let Some(b) = out.binding else {
                    if member.pending {
                        t.waiting = true;
                        out.demand = Some(layer);
                    }
                    continue;
                };
                let selected = if t.codec == CodecKind::H264 {
                    t.levels
                        .select(&t.info, layer, b.h264_level_idc, b.h264_level_asymmetry)
                } else {
                    Some(layer)
                };
                let Some(selected) = selected else {
                    // Ask the publisher for an SPS on an unmeasured layer
                    // without minting a grant until it proves compatible.
                    let probe = t.levels.probe(&t.info, layer);
                    out.demand = Some(probe);
                    if new_binding || previous_demand != Some(probe) || out.active {
                        t.requests.insert(t.info.rid(probe), KeyframeDemand::Pli);
                    }
                    out.pause();
                    out.revoke(r, s);
                    continue;
                };
                out.demand = Some(selected);
                let rid = t.info.rid(selected);
                if out.rid != rid {
                    out.pause();
                } else if out.link.is_some() {
                    continue;
                }
                out.revoke(r, s);
                let result = s.with_peer(dst, |peer| {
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
                    if !out.active && t.info.kind != Kind::Audio {
                        t.requests.insert(rid, KeyframeDemand::Pli);
                    }
                    out.active = true;
                } else if member.pending {
                    t.waiting = true;
                }
            }
            // Beyond the churn budget, fold retirements into the next real
            // offer instead of allocating yet another dummy m-line.
            let retire_only =
                member.changed && member.retired.len() < 64 && member.last_sdp_bytes < 64 * 1024;
            if !member.pending && (retire_only || add.is_some()) {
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
                                binding: None,
                                demand: member.choices.for_track(src.0, &self.tracks[&src].info),
                                rid: None,
                                active: false,
                                last_ssrc: None,
                            },
                        );
                    } else {
                        member.retired.insert(mid);
                    }
                    member.pending = true;
                    member.changed = false;
                    // Include the just-offered MID before it has a bound link.
                    let screens = member
                        .outputs
                        .iter()
                        .filter_map(|(src, out)| {
                            (self.tracks[src].info.kind == Kind::ScreenShare
                                && member.choices.get((src.0, Kind::ScreenShare)).is_some())
                            .then_some(out.mid)
                        })
                        .collect();
                    let sdp = sdp::offer(sdp, &member.retired, &screens, g722);
                    member.last_sdp_bytes = sdp.len();
                    permit.send(Server::SdpOffer { sdp });
                }
            }
        }
        for src in sources {
            let t = self.tracks.get_mut(&src).unwrap();
            if t.info.kind != Kind::Audio {
                let local = self.members.contains_key(&src.0);
                let mut layers = Vec::new();
                if local && self.cascade_active {
                    layers.push(Layer::High);
                }
                for (&key, m) in &self.members {
                    if key == src.0 || !m.connected {
                        continue;
                    }
                    let Some(out) = m.outputs.get(&src) else {
                        continue;
                    };
                    if let Some(q) = out.demand {
                        if !layers.contains(&q) {
                            layers.push(q)
                        }
                    }
                }
                layers.sort_by_key(|q| *q as u8);
                if t.demand.as_ref() != Some(&layers) {
                    if local {
                        let _ = demand.send(LayerDemand {
                            meeting_code: self.code.clone(),
                            peer_id: t.publisher.clone(),
                            track_kind: t.info.kind,
                            layers: layers.clone(),
                        });
                    }
                    t.demand = Some(layers);
                }
                t.requests.retain(|&rid, &mut kind| {
                    if !local {
                        self.tx
                            .remote_keyframe(&self.code, &t.publisher, t.info.mid, kind);
                        return false;
                    }
                    // Drop requests for a layer disabled before its first RTP packet.
                    if !t
                        .demand
                        .iter()
                        .flatten()
                        .any(|layer| t.info.rid(*layer) == rid)
                    {
                        return false;
                    }
                    // An SDP-created receiver can exist before its DTLS
                    // transport can actually deliver the feedback.
                    !self.members[&src.0].connected
                        || !s
                            .with_peer(src.0, |p| p.request_keyframe(src.1, rid, kind))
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
        if let Some(kind) = t.requests.remove(&input.rid) {
            if self.members.contains_key(&src.0) {
                let _ = s.with_peer(src.0, |p| p.request_keyframe(src.1, input.rid, kind));
            } else {
                self.tx
                    .remote_keyframe(&self.code, &t.publisher, src.1, kind);
            }
        }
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
        let unproven =
            t.codec == CodecKind::H264 && !t.levels.proven(input.rid, input.header.seq_no);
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
            if unproven
                && (t.info.simulcast() || !out.binding.is_some_and(|b| b.h264_level_asymmetry))
            {
                continue;
            }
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

    #[test]
    fn system_audio_needs_both_voice_and_presentation_subscriptions() {
        let publisher = PeerKey::new(1, 1);
        let mut choices = Choices::default();
        let mut track = TrackInfo {
            mid: Mid::from("system"),
            kind: Kind::Audio,
            is_screen_audio: true,
            codecs: vec![CodecKind::Opus],
            rids: vec![],
        };
        for (audio, screen) in [(true, true), (false, true), (true, false), (false, false)] {
            choices.set((publisher, Kind::Audio), audio.then_some(Layer::High));
            choices.set(
                (publisher, Kind::ScreenShare),
                screen.then_some(Layer::High),
            );
            track.is_screen_audio = true;
            assert_eq!(
                choices.for_track(publisher, &track).is_some(),
                audio && screen
            );
            track.is_screen_audio = false;
            assert_eq!(choices.for_track(publisher, &track).is_some(), audio);
        }
    }

    fn publish(
        state: &mut State,
        shard: &mut Shard,
        room: RoomKey,
        id: &str,
        kind: Media,
    ) -> (
        PeerKey,
        Mid,
        fluxrtc_transport::Peer,
        mpsc::Receiver<Server>,
    ) {
        let (tx, mut rx) = mpsc::channel(4);
        state
            .command(shard, room, id.into(), Command::Join("test".into(), tx))
            .unwrap();
        let key = state.rooms[&room].key(id).unwrap();
        let mut remote = fluxrtc_transport::Peer::new(key, false, false, Instant::now()).unwrap();
        let (mid, sdp) = remote.offer(kind, Direction::SendOnly, id.into()).unwrap();
        state
            .command(
                shard,
                room,
                id.into(),
                Command::Signal(Client::SdpOffer { sdp }),
            )
            .unwrap();
        let Server::SdpAnswer { sdp } = rx.try_recv().unwrap() else {
            panic!()
        };
        remote.accept(&sdp).unwrap();
        (key, mid, remote, rx)
    }

    fn audio_packet(mid: Mid) -> PeerEvent {
        PeerEvent::Media(Inbound {
            mid,
            rid: None,
            codec: CodecKind::Opus,
            header: Default::default(),
            payload: vec![0xf8, 1].into(),
            recovered: false,
            arrival: Instant::now(),
        })
    }

    #[tokio::test(flavor = "current_thread")]
    async fn full_route_channel_revokes_both_directions_before_reconnect() {
        let mux = fluxrtc_transport::Mux::bind("127.0.0.1:0".parse().unwrap(), 1, |_, _, _, _| {})
            .await
            .unwrap();
        let wire = RoomKey::new(0, 1);
        let (mut state, old, mid, mut tap) = mux
            .call(wire, move |s| {
                let (audio, mut tap) = broadcast::channel(8);
                let mut state = State::new(audio, broadcast::channel(8).0);
                let (a, alice_mid, _, _rx) = publish(&mut state, s, wire, "alice", Media::Audio);
                let (b, mid, mut remote, mut rx) =
                    publish(&mut state, s, wire, "bob", Media::Audio);
                state.event(s, wire, b, PeerEvent::Rtc(Box::new(Event::Connected)));
                let Server::SdpOffer { sdp } = rx.try_recv().unwrap() else {
                    panic!()
                };
                let answer = remote.answer(&sdp).unwrap();
                state
                    .command(
                        s,
                        wire,
                        "bob".into(),
                        Command::Signal(Client::SdpAnswer { sdp: answer }),
                    )
                    .unwrap();
                let track = &state.rooms[&wire].tracks[&(a, alice_mid)];
                let reader = track.reader.clone();
                let snapshot = reader.load();
                let edge = &snapshot.edges[0];
                assert_eq!(edge.downlink.peer, b);
                let track = track.track;
                state.event(s, wire, b, audio_packet(mid));
                assert_eq!(tap.try_recv().unwrap().peer_id, "bob");

                // A single synchronous call on this runtime prevents the
                // dispatcher from consuming any route updates while we fill it.
                for _ in 0..4096 {
                    if s.leave(PeerKey::new(999, 1)).is_err() {
                        break;
                    }
                }
                state
                    .command(s, wire, "bob".into(), Command::Leave)
                    .unwrap();
                state
                    .command(s, wire, "bob".into(), Command::Leave)
                    .unwrap();
                assert_eq!(state.pending_leaves, [b]);
                assert!(s.with_peer(b, |_| Ok(())).is_ok());
                assert!(reader.load().edges.is_empty());
                assert!(!state.router.downlink_valid(track, edge, state.now()));
                state.event(s, wire, b, audio_packet(mid));
                assert!(tap.try_recv().is_err());
                (state, b, mid, tap)
            })
            .await
            .unwrap();
        // Barrier through the same FIFO, without a timer or arbitrary sleep.
        mux.arena_stats(wire).await.unwrap();
        mux.call(wire, move |s| {
            let (new, new_mid, _, _rx) = publish(&mut state, s, wire, "bob", Media::Audio);
            assert_ne!(new, old);
            assert!(!state.has_pending_leaves());
            assert!(s.with_peer(old, |_| Ok(())).is_err());
            state.event(s, wire, old, audio_packet(mid));
            assert!(tap.try_recv().is_err());
            state.event(s, wire, new, audio_packet(new_mid));
            assert_eq!(tap.try_recv().unwrap().peer_id, "bob");
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn retirement_only_offer_stops_at_either_churn_limit() {
        let mux = fluxrtc_transport::Mux::bind("127.0.0.1:0".parse().unwrap(), 1, |_, _, _, _| {})
            .await
            .unwrap();
        let wire = RoomKey::new(0, 1);
        mux.call(wire, move |s| {
            let mut state = State::new(broadcast::channel(8).0, broadcast::channel(8).0);
            let (key, _, _, mut rx) = publish(&mut state, s, wire, "alice", Media::Audio);
            for (count, bytes) in [(64, 0), (0, 65536), (63, 65535)] {
                let member = state
                    .rooms
                    .get_mut(&wire)
                    .unwrap()
                    .members
                    .get_mut(&key)
                    .unwrap();
                member.changed = true;
                member.last_sdp_bytes = bytes;
                member.retired = (0..count)
                    .map(|i| Mid::from(i.to_string().as_str()))
                    .collect();
                state.event(s, wire, key, PeerEvent::Rtc(Box::new(Event::Connected)));
                assert_eq!(rx.try_recv().is_ok(), count == 63);
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn pending_video_offer_never_replays_a_previous_level() {
        let mux = fluxrtc_transport::Mux::bind("127.0.0.1:0".parse().unwrap(), 1, |_, _, _, _| {})
            .await
            .unwrap();
        let wire = RoomKey::new(0, 1);
        mux.call(wire, move |s| {
            let mut state = State::new(broadcast::channel(8).0, broadcast::channel(8).0);
            let (alice, mid, _, _alice_rx) = publish(&mut state, s, wire, "alice", Media::Video);
            let (bob, _, _, _bob_rx) = publish(&mut state, s, wire, "bob", Media::Audio);
            state.event(s, wire, bob, PeerEvent::Rtc(Box::new(Event::Connected)));
            assert!(state.rooms[&wire].members[&bob].pending);
            let packet = |seq_no, payload: &[u8]| {
                PeerEvent::Media(Inbound {
                    mid,
                    rid: None,
                    codec: CodecKind::H264,
                    header: fluxrtc_proto::RtpHeaderMeta {
                        ssrc: 1,
                        seq_no,
                        ..Default::default()
                    },
                    payload: payload.to_vec().into(),
                    recovered: false,
                    arrival: Instant::now(),
                })
            };
            state.event(s, wire, alice, packet(1, &[0x67, 0x42, 0xe0, 0x33]));
            state.event(s, wire, alice, packet(2, &[0x65, 1]));
            assert_eq!(state.rooms[&wire].tracks[&(alice, mid)].early.len(), 2);
            state.event(s, wire, alice, packet(3, &[0x67, 0x42, 0xe0, 0x1f]));
            let queued = &state.rooms[&wire].tracks[&(alice, mid)].early;
            assert_eq!(queued.len(), 1);
            assert_eq!(queued[0].header.seq_no, 3);
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn audio_only_subscriber_adds_first_camera_after_receiving_video() {
        let mux = fluxrtc_transport::Mux::bind("127.0.0.1:0".parse().unwrap(), 1, |_, _, _, _| {})
            .await
            .unwrap();
        let wire = RoomKey::new(0, 1);
        mux.call(wire, move |s| {
            let mut state = State::new(broadcast::channel(8).0, broadcast::channel(8).0);
            let (alice, video, _, _rx) = publish(&mut state, s, wire, "alice", Media::Video);
            let (bob, _, mut remote, mut rx) = publish(&mut state, s, wire, "bob", Media::Audio);
            state.event(s, wire, bob, PeerEvent::Rtc(Box::new(Event::Connected)));
            let Server::SdpOffer { sdp } = rx.try_recv().unwrap() else {
                panic!()
            };
            let sdp = remote.answer(&sdp).unwrap();
            state
                .command(
                    s,
                    wire,
                    "bob".into(),
                    Command::Signal(Client::SdpAnswer { sdp }),
                )
                .unwrap();
            let downlink = &state.rooms[&wire].members[&bob].outputs[&(alice, video)];
            assert!(downlink.link.is_some());
            let (camera, sdp) = remote
                .offer(Media::Video, Direction::SendOnly, "bob".into())
                .unwrap();
            assert_eq!(sdp.matches("m=video ").count(), 2);
            state
                .command(
                    s,
                    wire,
                    "bob".into(),
                    Command::Signal(Client::SdpOffer { sdp }),
                )
                .unwrap();
            let Server::SdpAnswer { sdp } = rx.try_recv().unwrap() else {
                panic!()
            };
            remote.accept(&sdp).unwrap();
            assert_eq!(
                state.rooms[&wire].tracks[&(bob, camera)].info.kind,
                Kind::Camera
            );
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn twcc_video_target_follows_room_video_and_late_connections() {
        let mux = fluxrtc_transport::Mux::bind("127.0.0.1:0".parse().unwrap(), 1, |_, _, _, _| {})
            .await
            .unwrap();
        let wire = RoomKey::new(0, 1);
        mux.call(wire, move |s| {
            let mut state = State::new(broadcast::channel(8).0, broadcast::channel(8).0);
            let (a, _, _, _a_rx) = publish(&mut state, s, wire, "alice", Media::Audio);
            state.event(s, wire, a, PeerEvent::Rtc(Box::new(Event::Connected)));
            assert_eq!(state.rooms[&wire].members[&a].video_target_bps, 0);
            let (b, _, _, _b_rx) = publish(&mut state, s, wire, "bob", Media::Video);
            assert_eq!(state.rooms[&wire].members[&a].video_target_bps, 16_000_000);
            assert_eq!(state.rooms[&wire].members[&b].video_target_bps, 0);
            state.event(s, wire, b, PeerEvent::Rtc(Box::new(Event::Connected)));
            assert_eq!(state.rooms[&wire].members[&b].video_target_bps, 16_000_000);
            state
                .command(s, wire, "bob".into(), Command::Leave)
                .unwrap();
            assert_eq!(state.rooms[&wire].members[&a].video_target_bps, 0);
        })
        .await
        .unwrap();
    }
}
