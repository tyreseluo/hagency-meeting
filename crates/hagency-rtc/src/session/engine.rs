//! The only owner of str0m and codec state is the RTC thread.
use super::{
    quality::{Quality, QualityReport},
    transport::Transport,
    Result,
};
use crate::{
    audio::*,
    flux_media::{FluxPlayout, G722Pcm},
    media::{MediaBridge, VideoAccessUnit},
    rtp_h264::{is_refresh, packetize_into, Depacketizer},
};
use arc_swap::ArcSwap;
use fluxrtc_client::{
    jitter::{AudioDecoder, Recovery},
    red_uplink::Block,
};
use fluxrtc_proto::Tick;
// Pin str0m's transitive parser to the JIT-compatible source in Cargo.toml.
use combine as _;
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};
use str0m::{
    change::{SdpAnswer, SdpOffer, SdpPendingOffer},
    format::Codec,
    media::{Direction, KeyframeRequestKind, MediaKind, MediaTime, Mid, Pt},
    net::{Protocol, Receive, TcpType},
    rtp::{RtpPacket, RtpWrite, Ssrc},
    Candidate, Event, Input, Output, Rtc,
};

pub(super) fn crypto_provider() -> Arc<str0m::crypto::CryptoProvider> {
    #[cfg(not(target_env = "ohos"))]
    let provider = str0m::crypto::from_feature_flags();
    #[cfg(target_env = "ohos")]
    let provider = rind_str0m::default_provider();
    Arc::new(provider)
}

#[derive(Default)]
struct AudioCodec {
    encoder: G722Encoder,
    decoder: G722Pcm,
    rate: Resampler,
    opus: Option<Box<dyn ExternalOpusCodec>>,
}
impl AudioCodec {
    fn new(opus: Option<OpusFactory>) -> Self {
        Self {
            opus: opus.map(|f| f()),
            ..Self::default()
        }
    }
    fn encode(
        &mut self,
        codec: Codec,
        pcm: &[f32; SAMPLES],
        out: &mut [u8; MAX_PACKET],
    ) -> Option<usize> {
        if codec == Codec::Opus {
            return self
                .opus
                .as_mut()?
                .encode(pcm, out)
                .filter(|&n| n > 0 && n <= MAX_PACKET);
        }
        let mut samples = [0.; 320];
        self.rate.process(
            pcm,
            &mut samples,
            48000,
            if codec == Codec::G722 { 16000 } else { 8000 },
            0,
        );
        let input = samples.map(|v| (v * 32768.) as i16);
        match codec {
            Codec::G722 => encode_g722(
                &mut self.encoder,
                &input,
                (&mut out[..160]).try_into().ok()?,
            ),
            Codec::PCMA | Codec::PCMU => {
                let encode = if codec == Codec::PCMA {
                    encode_pcma
                } else {
                    encode_pcmu
                };
                for (dst, s) in out[..160].iter_mut().zip(input) {
                    *dst = encode(s)
                }
            }
            _ => return None,
        }
        Some(160)
    }
    fn decode(&mut self, codec: Codec, bytes: &[u8], pcm: &mut [f32; SAMPLES]) -> bool {
        if codec == Codec::Opus {
            return self.opus.as_mut().is_some_and(|o| o.decode(bytes, pcm));
        }
        let Ok(data) = <&[u8; 160]>::try_from(bytes) else {
            return false;
        };
        let decode = match codec {
            Codec::PCMA => decode_pcma,
            Codec::PCMU => decode_pcmu,
            _ => return false,
        };
        let input = data.map(|v| decode(v) as f32 / 32768.);
        self.rate.process(&input, pcm, 8000, 48000, 0) == SAMPLES
    }
}

struct Decoder<'a>(&'a mut AudioCodec, Codec);
impl AudioDecoder for Decoder<'_> {
    fn decode(&mut self, block: Block<'_>, fec: bool, out: &mut [f32]) -> bool {
        let Ok(pcm) = <&mut [f32; SAMPLES]>::try_from(out) else {
            return false;
        };
        if self.1 == Codec::G722 {
            return self.0.decoder.decode(block, fec, pcm);
        }
        if fec {
            return self.1 == Codec::Opus
                && self
                    .0
                    .opus
                    .as_mut()
                    .is_some_and(|o| o.decode_fec(block.payload, pcm));
        }
        self.0.decode(self.1, block.payload, pcm)
    }
}

struct VideoReceiver {
    mid: Mid,
    peer_id: String,
    screen: bool,
    dep: Depacketizer,
    last: Instant,
    time: MediaTime,
}
impl VideoReceiver {
    fn deliver(&mut self, now: Instant, ssrc: Ssrc, rtc: &mut Rtc, media: &MediaBridge) {
        while let Some((ts, annex_b)) = self.dep.pop_ready() {
            // A repaired packet can release a later frame. Keep its own RTP
            // timestamp, extended across wrap relative to the incoming packet.
            let delta = ts.wrapping_sub(self.time.numer() as u32) as i32;
            let time = MediaTime::new(
                self.time.numer().saturating_add_signed(i64::from(delta)),
                self.time.frequency(),
            );
            if !media.receive(VideoAccessUnit {
                peer_id: self.peer_id.clone(),
                is_screen_share: self.screen,
                pts_us: time.as_micros(),
                annex_b,
            }) {
                self.dep.request_recovery();
                while self.dep.pop_ready().is_some() {}
                break;
            }
        }
        if self.dep.take_pli_at(now) {
            if let Some(stream) = rtc.direct_api().stream_rx(&ssrc) {
                stream.request_keyframe(KeyframeRequestKind::Pli);
            }
        }
    }
}

struct Listener {
    is_screen: bool,
    mid: Option<Mid>,
    clock: u32,
    peer_id: String,
    level: f32,
    codec: Codec,
    state: AudioCodec,
    pt: Pt,
    buffer: FluxPlayout,
    last: Instant,
}
pub(super) struct Engine {
    pub rtc: Rtc,
    media: Arc<MediaBridge>,
    opus: Option<OpusFactory>,
    pending: Option<SdpPendingOffer>,
    local: [Option<Mid>; 4],
    seq: [u64; 4],
    ticks: u32,
    origin: Instant,
    video_scratch: Vec<u8>,
    talkspurt: bool,
    mic: AudioCodec,
    system: Option<AudioCodec>,
    system_marker: bool,
    conditioner: VoiceConditioner,
    drift: Option<Resampler>,
    audio: HashMap<Ssrc, Listener>,
    video: HashMap<Ssrc, VideoReceiver>,
    video_deadline: Option<Instant>,
    first_track: usize,
    quality: Quality,
    pub snapshot: Arc<ArcSwap<QualityReport>>,
    pub enabled: [bool; 3],
}

impl Engine {
    pub fn new(
        addr: SocketAddr,
        media: Arc<MediaBridge>,
        opus: Option<OpusFactory>,
    ) -> Result<Self> {
        let mut config = Rtc::builder()
            .set_crypto_provider(crypto_provider())
            .set_rtp_mode(true)
            .enable_bwe(Some(str0m::bwe::Bitrate::kbps(8000)))
            .set_stats_interval(Some(Duration::from_secs(1)))
            .clear_codecs()
            .enable_opus(opus.is_some(), false)
            .enable_g722(true, false)
            .enable_pcmu(true, false)
            .enable_pcma(true, false);
        config
            .codec_config()
            .add_h264(108.into(), Some(109.into()), true, 0x42e033);
        let mut rtc = config.build(Instant::now());
        rtc.add_local_candidate(Candidate::host(addr, "udp")?);
        let tcp = Candidate::builder()
            .tcp()
            .host((addr.ip(), 9).into())
            .tcptype(TcpType::Active)
            .build()?;
        rtc.add_local_candidate(tcp);
        Ok(Self {
            rtc,
            media,
            opus,
            pending: None,
            local: [None; 4],
            seq: [1; 4],
            ticks: 0,
            origin: Instant::now(),
            video_scratch: Vec::new(),
            talkspurt: true,
            mic: AudioCodec::new(opus),
            system: None,
            system_marker: true,
            conditioner: VoiceConditioner::default(),
            drift: None,
            audio: HashMap::new(),
            video: HashMap::new(),
            video_deadline: None,
            first_track: 0,
            quality: Quality::default(),
            snapshot: Arc::new(ArcSwap::from_pointee(QualityReport::default())),
            enabled: [false; 3],
        })
    }
    pub fn offer(&mut self, id: &str) -> Result<String> {
        let mut sdp = self.rtc.sdp_api();
        for (i, track) in ["audio", "camera", "screen", "screen-audio"]
            .iter()
            .enumerate()
        {
            let stream = if i >= 2 {
                format!("{id}-screen")
            } else {
                id.to_owned()
            };
            let kind = if matches!(i, 0 | 3) {
                MediaKind::Audio
            } else {
                MediaKind::Video
            };
            self.local[i] = Some(sdp.add_media(
                kind,
                Direction::SendOnly,
                Some(stream),
                Some(track.to_string()),
                None,
            ));
        }
        let (offer, pending) = sdp.apply().ok_or("no media to offer")?;
        self.pending = Some(pending);
        Ok(offer.to_sdp_string())
    }
    pub fn answer(&mut self, sdp: &str) -> Result<String> {
        Ok(self
            .rtc
            .sdp_api()
            .accept_offer(SdpOffer::from_sdp_string(sdp)?)?
            .to_sdp_string())
    }
    pub fn accept(&mut self, sdp: &str) -> Result<()> {
        self.rtc.sdp_api().accept_answer(
            self.pending.take().ok_or("unexpected answer")?,
            SdpAnswer::from_sdp_string(sdp)?,
        )?;
        Ok(())
    }
    fn selected(&self, i: usize) -> Option<(Mid, Pt, Codec)> {
        let mid = self.local[i]?;
        let media = self.rtc.media(mid)?;
        if !media.direction().is_sending() {
            return None;
        }
        self.rtc
            .codec_config()
            .params()
            .iter()
            .find(|p| {
                media.remote_pts().contains(&p.pt())
                    && if matches!(i, 0 | 3) {
                        p.spec().codec.is_audio()
                    } else {
                        p.spec().codec == Codec::H264
                    }
            })
            .map(|p| (mid, p.pt(), p.spec().codec))
    }
    fn write(
        &mut self,
        i: usize,
        mid: Mid,
        pt: Pt,
        ts: u32,
        marker: bool,
        data: impl Into<Arc<[u8]>>,
    ) {
        if let Some(tx) = self.rtc.direct_api().stream_tx_by_mid(mid, None) {
            tx.write_rtp(
                RtpWrite::new(pt, self.seq[i].into(), ts, Instant::now(), data)
                    .marker(marker)
                    .nackable(matches!(i, 1 | 2)),
            );
            self.seq[i] += 1;
        }
    }
    pub fn set_enabled(&mut self, enabled: [bool; 3]) {
        for track in 0..2 {
            if enabled[track + 1] != self.enabled[track + 1] {
                self.media.restart_video(track);
            }
        }
        if self.enabled[2] && !enabled[2] {
            self.media.set_screen_audio_enabled(false);
            self.system = None;
            self.system_marker = true;
        }
        self.enabled = enabled;
    }

    /// Notify permits coalesce. Alternate the first track and yield to the
    /// socket/audio select after at most four AUs per track.
    pub fn drain_video(&mut self) {
        if !self.rtc.is_connected() {
            return;
        }
        let first = self.first_track;
        self.first_track ^= 1;
        for _ in 0..4 {
            for track in [first, first ^ 1] {
                let i = track + 1;
                if !self.enabled[i] {
                    continue;
                }
                let Some((mid, pt, _)) = self.selected(i) else {
                    continue;
                };
                let Some(unit) = self.media.outgoing[track].pop() else {
                    continue;
                };
                if self.media.need_refresh[track].swap(false, Ordering::AcqRel)
                    && !is_refresh(&unit.annex_b)
                {
                    self.media.need_refresh[track].store(true, Ordering::Release);
                    self.media.idr[track].store(true, Ordering::Release);
                    continue;
                }
                let ts = (unit.pts_us as u128 * 90 / 1000) as u32;
                let mut scratch = std::mem::take(&mut self.video_scratch);
                let result = packetize_into(&unit.annex_b, &mut scratch, |packet, marker| {
                    self.write(i, mid, pt, ts, marker, packet);
                });
                self.video_scratch = scratch;
                if result.is_err() {
                    self.media.restart_video(track);
                }
            }
        }
        if (0..2).any(|t| {
            self.enabled[t + 1]
                && !self.media.outgoing[t].is_empty()
                && self.selected(t + 1).is_some()
        }) {
            self.media.video_ready.notify_one();
        }
    }

    pub fn drain_recovery(&mut self) {
        let now = Instant::now();
        for _ in 0..64 {
            let Some((peer, screen)) = self.media.next_recovery() else {
                break;
            };
            for (&ssrc, video) in &mut self.video {
                if video.peer_id == peer && video.screen == screen {
                    video.dep.request_recovery();
                    video.deliver(now, ssrc, &mut self.rtc, &self.media);
                    if let Some(deadline) = video.dep.deadline() {
                        self.video_deadline =
                            Some(self.video_deadline.unwrap_or(deadline).min(deadline));
                    }
                }
            }
        }
    }

    fn expire_gaps(&mut self, now: Instant) {
        if self.video_deadline.is_none_or(|deadline| deadline > now) {
            return;
        }
        self.video_deadline = None;
        for (&ssrc, video) in &mut self.video {
            if video.dep.deadline().is_some_and(|deadline| deadline <= now) {
                video.dep.expire(now);
                video.deliver(now, ssrc, &mut self.rtc, &self.media);
            }
            if let Some(deadline) = video.dep.deadline() {
                self.video_deadline = Some(self.video_deadline.unwrap_or(deadline).min(deadline));
            }
        }
    }

    fn playback_ppm(depth: usize) -> i32 {
        let error = depth as i32 - 2 * SAMPLES as i32;
        let deadband = SAMPLES as i32 / 2;
        ((error - error.clamp(-deadband, deadband)) / 2).clamp(-1000, 1000)
    }

    fn mix_playback(&mut self, now: Tick) {
        let mut mix = [0.; SAMPLES];
        self.audio
            .retain(|_, listener| listener.last.elapsed().as_secs() < 5);
        let mut decoded = false;
        for peer in self.audio.values_mut() {
            let mut pcm = [0.; SAMPLES];
            let mut decoder = Decoder(&mut peer.state, peer.codec);
            let Some(playout) = peer.buffer.render_for_mix(now, &mut decoder, &mut pcm) else {
                peer.level = 0.;
                continue;
            };
            decoded |= playout != Recovery::Plc;
            // Match the browser meter's full-scale reference of 24/128.
            peer.level = (rms(&pcm) * (128. / 24.)).min(1.);
            for (dst, s) in mix.iter_mut().zip(pcm) {
                *dst += s
            }
        }
        if decoded || mix.iter().any(|s| s.abs() > 1e-6) {
            let audio = &self.media.audio;
            let depth = audio.playback_depth();
            // Prime a cold device once to two blocks including this one.
            // Clock drift alone would take tens of seconds to build a cushion.
            let ppm = if self.drift.is_none() && depth == 0 {
                audio.push_playback(&[0.; SAMPLES]);
                0
            } else {
                Self::playback_ppm(depth)
            };
            let mut adjusted = [0.; SAMPLES + 4];
            let n =
                self.drift
                    .get_or_insert_default()
                    .process(&mix, &mut adjusted, 48000, 48000, ppm);
            audio.push_playback(&adjusted[..n]);
        } else {
            self.drift = None;
        }
    }

    // This encoder has its own RTP timeline, predictor and talkspurt marker.
    // System sound bypasses mic conditioning and never updates the voice meter.
    fn send_system_audio(&mut self) {
        let marker = std::mem::replace(&mut self.system_marker, true);
        if !self.enabled[2] {
            return;
        }
        let Some(queue) = self.media.screen_audio.load_full() else {
            self.system = None;
            return;
        };
        if queue.len() < SAMPLES {
            return;
        }
        let Some((mid, pt, codec)) = self.selected(3) else {
            return;
        };
        let pcm = std::array::from_fn(|_| queue.pop().unwrap_or_default());
        let mut payload = [0; MAX_PACKET];
        let encoder = self
            .system
            .get_or_insert_with(|| AudioCodec::new(self.opus));
        let Some(n) = encoder.encode(codec, &pcm, &mut payload) else {
            return;
        };
        // Capture may have stopped while a platform codec was running.
        if self
            .media
            .screen_audio
            .load()
            .as_ref()
            .is_some_and(|q| Arc::ptr_eq(q, &queue))
        {
            let ts = self
                .ticks
                .wrapping_mul(if codec == Codec::Opus { 960 } else { 160 });
            self.write(3, mid, pt, ts, marker, &payload[..n]);
            self.system_marker = false;
        }
    }

    pub fn tick(&mut self) -> Option<f32> {
        if !self.rtc.is_connected() {
            return None;
        }
        self.video
            .retain(|_, video| video.last.elapsed().as_secs() < 10);
        self.mix_playback(Tick(self.origin.elapsed().as_micros() as u64));
        self.ticks = self.ticks.wrapping_add(1);
        self.send_system_audio();
        let mut pcm = [0.; SAMPLES];
        if !self.media.audio.read_mic(&mut pcm) || !self.enabled[0] {
            self.talkspurt = true;
            self.conditioner = VoiceConditioner::default();
            return None;
        }
        let (mid, pt, codec) = self.selected(0)?;
        self.conditioner
            .process(&mut pcm, self.media.audio.speaker_rms());
        let mut payload = [0; MAX_PACKET];
        let n = self.mic.encode(codec, &pcm, &mut payload)?;
        let ts = self
            .ticks
            .wrapping_mul(if codec == Codec::Opus { 960 } else { 160 });
        // A device callback or privacy switch may have run during encoding.
        // Serialize just the RTP enqueue with mode changes, never the codec.
        let media = Arc::clone(&self.media);
        let Some(_permit) = media.audio.public_mic_permit() else {
            self.talkspurt = true;
            self.conditioner = VoiceConditioner::default();
            return None;
        };
        self.write(0, mid, pt, ts, self.talkspurt, &payload[..n]);
        self.talkspurt = false;
        Some(rms(&pcm))
    }

    pub fn remote_levels(&self) -> impl Iterator<Item = (&str, f32)> {
        self.audio
            .values()
            .filter(|a| !a.is_screen)
            .map(|a| (a.peer_id.as_str(), a.level))
    }

    fn receive(&mut self, p: RtpPacket) {
        let h = &p.header;
        let Some(params) = self
            .rtc
            .codec_config()
            .params()
            .iter()
            .find(|c| c.pt() == h.payload_type)
        else {
            return;
        };
        let codec = params.spec().codec;
        if codec.is_audio() {
            if self.audio.len() >= 128 && !self.audio.contains_key(&h.ssrc) {
                return;
            }
            if p.payload.is_empty() || p.payload.len() > MAX_PACKET {
                return;
            }
            let opus = self.opus;
            let rtc = &mut self.rtc;
            let mut new = || {
                let mid = rtc.direct_api().stream_rx(&h.ssrc).map(|rx| rx.mid());
                let stream = mid
                    .and_then(|mid| rtc.media(mid))
                    .map(|m| m.stream_id())
                    .unwrap_or_default();
                Listener {
                    mid,
                    clock: p.time.denom(),
                    is_screen: stream.contains("-screen"),
                    peer_id: stream.trim_end_matches("-screen").to_owned(),
                    level: 0.,
                    codec,
                    state: AudioCodec::new(opus),
                    pt: h.payload_type,
                    buffer: FluxPlayout::new(p.time.denom(), *h.payload_type, None),
                    last: Instant::now(),
                }
            };
            let peer = self.audio.entry(h.ssrc).or_insert_with(&mut new);
            if peer.codec != codec || peer.pt != h.payload_type || peer.clock != p.time.denom() {
                *peer = new()
            }
            let now = Instant::now();
            let arrival = Tick(now.saturating_duration_since(self.origin).as_micros() as u64);
            if peer.buffer.push(
                h.sequence_number,
                arrival,
                Block {
                    pt: *h.payload_type,
                    timestamp: h.timestamp,
                    payload: &p.payload,
                },
            ) == Ok(true)
            {
                peer.last = now;
                if peer.buffer.take_decoder_reset() {
                    peer.state = AudioCodec::new(opus);
                    peer.level = 0.;
                }
            }
        } else if codec == Codec::H264 {
            if self.video.len() >= 64 && !self.video.contains_key(&h.ssrc) {
                return;
            }
            let now = Instant::now();
            let video = match self.video.entry(h.ssrc) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let Some(mid) = self.rtc.direct_api().stream_rx(&h.ssrc).map(|rx| rx.mid())
                    else {
                        return;
                    };
                    let Some(m) = self.rtc.media(mid) else { return };
                    let stream = m.stream_id();
                    e.insert(VideoReceiver {
                        mid,
                        peer_id: stream.trim_end_matches("-screen").to_owned(),
                        screen: stream.ends_with("-screen") || m.track_id().contains("screen"),
                        dep: Depacketizer::default(),
                        last: now,
                        time: p.time,
                    })
                }
            };
            video.last = now;
            video.time = p.time;
            video
                .dep
                .push_at(now, h.sequence_number, h.timestamp, h.marker, &p.payload);
            video.deliver(now, h.ssrc, &mut self.rtc, &self.media);
            if let Some(deadline) = video.dep.deadline() {
                self.video_deadline = Some(self.video_deadline.unwrap_or(deadline).min(deadline));
            }
        }
    }
    pub fn input(
        &mut self,
        proto: Protocol,
        src: SocketAddr,
        dst: SocketAddr,
        bytes: &[u8],
    ) -> Result<()> {
        if let Ok(rx) = Receive::new(proto, src, dst, bytes) {
            let input = Input::Receive(Instant::now(), rx);
            if self.rtc.accepts(&input) {
                self.rtc.handle_input(input)?
            }
        }
        Ok(())
    }
    pub async fn poll(&mut self, transport: &mut Transport) -> Result<Instant> {
        self.expire_gaps(Instant::now());
        let mut immediate = 0;
        loop {
            match self.rtc.poll_output()? {
                Output::Timeout(t) => {
                    if let Some(sample) = self.quality.finish() {
                        self.snapshot.store(Arc::new(if self.rtc.is_connected() {
                            sample
                        } else {
                            QualityReport::default()
                        }));
                    }
                    // Direct RTP writes aren't eligible to transmit until
                    // str0m advances time. Avoid another Tokio timer round.
                    let now = Instant::now();
                    if t <= now && immediate < 8 {
                        immediate += 1;
                        self.rtc.handle_input(Input::Timeout(now))?;
                        continue;
                    }
                    return Ok(self.video_deadline.map_or(t, |deadline| deadline.min(t)));
                }
                Output::Event(Event::Connected) => {
                    for track in 0..2 {
                        self.media.restart_video(track);
                    }
                }
                Output::Event(Event::PeerStats(s)) => self.quality.begin(s),
                Output::Event(Event::MediaIngressStats(s)) => {
                    let clock = self
                        .audio
                        .values()
                        .find(|a| a.mid == Some(s.mid))
                        .map(|a| a.clock)
                        .or_else(|| {
                            self.video
                                .values()
                                .find(|v| v.mid == s.mid)
                                .map(|v| v.time.denom())
                        });
                    self.quality.ingress(s, clock);
                }
                Output::Event(Event::MediaEgressStats(s)) => {
                    let clock = self
                        .local
                        .iter()
                        .position(|&m| m == Some(s.mid))
                        .and_then(|i| self.selected(i))
                        .map(|(_, _, codec)| match codec {
                            Codec::H264 => 90_000,
                            Codec::Opus => 48_000,
                            // G.722 uses an 8 kHz RTP clock, like G.711.
                            _ => 8_000,
                        });
                    self.quality.egress(s, clock);
                }
                Output::Transmit(tx) => transport.send(tx).await,
                Output::Event(Event::RtpPacket(p)) => self.receive(p),
                Output::Event(Event::KeyframeRequest(k)) => {
                    if let Some(i) = self.local[1..=2].iter().position(|&m| m == Some(k.mid)) {
                        self.media.idr[i].store(true, Ordering::Release)
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_deadband_and_correction_direction() {
        for depth in 1440..=2400 {
            assert_eq!(Engine::playback_ppm(depth), 0);
        }
        assert!(Engine::playback_ppm(SAMPLES) < 0);
        assert!(Engine::playback_ppm(3 * SAMPLES) > 0);
        assert_eq!(Engine::playback_ppm(6 * SAMPLES), 1000);
    }

    #[test]
    fn repaired_gap_releases_two_access_units_across_rtp_wrap() {
        let media = Arc::new(MediaBridge::default());
        let mut engine =
            Engine::new("127.0.0.1:4000".parse().unwrap(), media.clone(), None).unwrap();
        let now = Instant::now();
        let before = 0xffff_fff0u32;
        let mut rx = VideoReceiver {
            mid: Mid::new(),
            peer_id: "screen".into(),
            screen: true,
            dep: Depacketizer::default(),
            last: now,
            time: MediaTime::from_90khz(u64::from(before)),
        };
        rx.dep.push_at(now, 1, before, false, &[0x7c, 0x81, 1]);
        rx.dep.push_at(now, 3, 0x20, true, &[0x61, 3]);
        assert!(rx.dep.pop_ready().is_none());
        rx.dep.push_at(now, 2, before, true, &[0x7c, 0x41, 2]);
        rx.deliver(now, 1.into(), &mut engine.rtc, &media);
        let first = media.pop_encoded().unwrap();
        let second = media.pop_encoded().unwrap();
        assert_eq!(first.pts_us, rx.time.as_micros());
        assert_eq!(
            second.pts_us,
            MediaTime::from_90khz(u64::from(before) + 48).as_micros()
        );
        assert_eq!(first.annex_b, [0, 0, 0, 1, 0x61, 1, 2]);
        assert_eq!(second.annex_b, [0, 0, 0, 1, 0x61, 3]);
        assert!(media.pop_encoded().is_none());
    }

    #[test]
    fn only_active_playout_primes_speaker_and_idle_resets_drift() {
        let media = Arc::new(MediaBridge::default());
        let mut engine =
            Engine::new("127.0.0.1:4000".parse().unwrap(), media.clone(), None).unwrap();
        let mut buffer = FluxPlayout::new(8000, 0, None);
        assert!(buffer
            .push(
                1,
                Tick::ZERO,
                Block {
                    pt: 0,
                    timestamp: 0,
                    payload: &[0xff; 160]
                }
            )
            .unwrap());
        engine.audio.insert(
            1.into(),
            Listener {
                is_screen: false,
                mid: None,
                clock: 8000,
                peer_id: "alice".into(),
                level: 1.,
                codec: Codec::PCMU,
                pt: 0.into(),
                state: AudioCodec::default(),
                buffer,
                last: Instant::now(),
            },
        );
        for i in 0..2 {
            engine.mix_playback(Tick::from_millis(i * 20));
            assert_eq!(media.audio.playback_depth(), 0);
            assert_eq!(engine.remote_levels().next().unwrap().1, 0.);
        }
        // Decoded silence is a valid packet. Silent PLC and priming are idle.
        engine.mix_playback(Tick::from_millis(40));
        assert_eq!(media.audio.playback_depth(), 2 * SAMPLES);
        assert!(engine.drift.is_some());
        for i in 3..13 {
            engine.mix_playback(Tick::from_millis(i * 20));
        }
        assert_eq!(media.audio.playback_depth(), 2 * SAMPLES);
        assert!(engine.drift.is_none());
    }
}

#[cfg(test)]
mod browser;
