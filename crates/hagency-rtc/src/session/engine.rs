//! The only owner of str0m and codec state is the RTC thread.
use super::{transport::Transport, Result};
use crate::{
    audio::*,
    media::{MediaBridge, VideoAccessUnit},
    rtp_h264::{packetize, Depacketizer},
};
// Pin str0m's transitive parser to the JIT-compatible source in Cargo.toml.
use combine as _;
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{atomic::Ordering, Arc},
    time::Instant,
};
use str0m::{
    change::{SdpAnswer, SdpOffer, SdpPendingOffer},
    format::Codec,
    media::{Direction, KeyframeRequestKind, MediaKind, Mid, Pt},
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
    decoder: G722Decoder,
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
        let mut samples = [0i16; 320];
        let n = match codec {
            Codec::G722 => {
                decode_g722(&mut self.decoder, data, &mut samples);
                320
            }
            Codec::PCMA | Codec::PCMU => {
                let decode = if codec == Codec::PCMA {
                    decode_pcma
                } else {
                    decode_pcmu
                };
                for (dst, &b) in samples.iter_mut().zip(data) {
                    *dst = decode(b)
                }
                160
            }
            _ => return false,
        };
        let input = samples.map(|v| v as f32 / 32768.);
        self.rate.process(&input[..n], pcm, n as u32 * 50, 48000, 0) == SAMPLES
    }
}

struct Listener {
    peer_id: String,
    level: f32,
    codec: Codec,
    state: AudioCodec,
    buffer: JitterBuffer,
    last: Instant,
}
pub(super) struct Engine {
    pub rtc: Rtc,
    media: Arc<MediaBridge>,
    opus: Option<OpusFactory>,
    pending: Option<SdpPendingOffer>,
    local: [Option<Mid>; 3],
    seq: [u64; 3],
    ticks: u32,
    talkspurt: bool,
    mic: AudioCodec,
    drift: Resampler,
    audio: HashMap<Ssrc, Listener>,
    video: HashMap<Ssrc, (Depacketizer, Instant)>,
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
            .clear_codecs()
            .enable_opus(opus.is_some(), false)
            .enable_g722(true, false)
            .enable_pcmu(true, false)
            .enable_pcma(true, false);
        config
            .codec_config()
            .add_h264(108.into(), Some(109.into()), true, 0x42e01f);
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
            local: [None; 3],
            seq: [1; 3],
            ticks: 0,
            talkspurt: true,
            mic: AudioCodec::new(opus),
            drift: Resampler::default(),
            audio: HashMap::new(),
            video: HashMap::new(),
            enabled: [false; 3],
        })
    }
    pub fn offer(&mut self, id: &str) -> Result<String> {
        let mut sdp = self.rtc.sdp_api();
        for (i, track) in ["audio", "camera", "screen"].iter().enumerate() {
            let stream = if i == 2 {
                format!("{id}-screen")
            } else {
                id.to_owned()
            };
            let kind = if i == 0 {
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
                    && if i == 0 {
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
                    .nackable(i != 0),
            );
            self.seq[i] += 1;
        }
    }
    pub fn tick(&mut self) -> Option<f32> {
        if !self.rtc.is_connected() {
            return None;
        }
        let mut mix = [0.; SAMPLES];
        self.audio
            .retain(|_, listener| listener.last.elapsed().as_secs() < 5);
        self.video
            .retain(|_, (_, last)| last.elapsed().as_secs() < 10);
        for peer in self.audio.values_mut() {
            let mut pcm = [0.; SAMPLES];
            peer.buffer.render(&mut pcm, |bytes, out| {
                peer.state.decode(peer.codec, bytes, out)
            });
            // Match the browser meter's full-scale reference of 24/128.
            peer.level = (rms(&pcm) * (128. / 24.)).min(1.);
            for (dst, s) in mix.iter_mut().zip(pcm) {
                *dst += s
            }
        }
        if !self.audio.is_empty() {
            // Small feedback correction for devices whose nominal 48 kHz
            // clock runs ahead of or behind our 20 ms playout timer.
            let ppm = (self.media.audio.playback_depth() as i32 - SAMPLES as i32) / 2;
            let mut adjusted = [0.; SAMPLES + 4];
            let n = self.drift.process(&mix, &mut adjusted, 48000, 48000, ppm);
            self.media.audio.push_playback(&adjusted[..n])
        }
        for i in 1..=2 {
            if !self.enabled[i] {
                while self.media.outgoing[i - 1].pop().is_some() {}
                continue;
            }
            let Some((mid, pt, _)) = self.selected(i) else {
                continue;
            };
            if let Some(unit) = self.media.outgoing[i - 1].pop() {
                if let Ok(payloads) = packetize(&unit.annex_b) {
                    let ts = (unit.pts_us as u128 * 90 / 1000) as u32;
                    let last = payloads.len() - 1;
                    for (n, p) in payloads.into_iter().enumerate() {
                        self.write(i, mid, pt, ts, n == last, p)
                    }
                }
            }
        }
        self.ticks = self.ticks.wrapping_add(1);
        let mut pcm = [0.; SAMPLES];
        if !self.media.audio.read_mic(&mut pcm) || !self.enabled[0] {
            self.talkspurt = true;
            return None;
        }
        let (mid, pt, codec) = self.selected(0)?;
        let mut payload = [0; MAX_PACKET];
        let n = self.mic.encode(codec, &pcm, &mut payload)?;
        let ts = self
            .ticks
            .wrapping_mul(if codec == Codec::Opus { 960 } else { 160 });
        self.write(0, mid, pt, ts, self.talkspurt, &payload[..n]);
        self.talkspurt = false;
        Some(rms(&pcm))
    }

    pub fn remote_levels(&self) -> impl Iterator<Item = (&str, f32)> {
        self.audio.values().map(|a| (a.peer_id.as_str(), a.level))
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
            let opus = self.opus;
            let rtc = &mut self.rtc;
            let mut new = || Listener {
                peer_id: {
                    let mid = rtc.direct_api().stream_rx(&h.ssrc).map(|rx| rx.mid());
                    mid.and_then(|mid| rtc.media(mid))
                        .map(|m| m.stream_id().to_owned())
                        .unwrap_or_default()
                },
                level: 0.,
                codec,
                state: AudioCodec::new(opus),
                buffer: JitterBuffer::default(),
                last: Instant::now(),
            };
            let peer = self.audio.entry(h.ssrc).or_insert_with(&mut new);
            if peer.codec != codec {
                *peer = new()
            }
            peer.last = Instant::now();
            peer.buffer.push(h.sequence_number, &p.payload);
        } else if codec == Codec::H264 {
            if self.video.len() >= 64 && !self.video.contains_key(&h.ssrc) {
                return;
            }
            let (d, last) = self
                .video
                .entry(h.ssrc)
                .or_insert_with(|| (Depacketizer::default(), Instant::now()));
            *last = Instant::now();
            let frame = d.push(h.sequence_number, h.timestamp, h.marker, &p.payload);
            let mid = {
                let mut direct = self.rtc.direct_api();
                let Some(rx) = direct.stream_rx(&h.ssrc) else {
                    return;
                };
                if d.take_pli() {
                    rx.request_keyframe(KeyframeRequestKind::Pli)
                }
                rx.mid()
            };
            if let (Some(annex_b), Some(m)) = (frame, self.rtc.media(mid)) {
                let stream = m.stream_id();
                let screen = stream.ends_with("-screen") || m.track_id().contains("screen");
                self.media.receive(VideoAccessUnit {
                    peer_id: stream.trim_end_matches("-screen").to_owned(),
                    is_screen_share: screen,
                    pts_us: p.time.as_micros(),
                    annex_b,
                });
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
        loop {
            match self.rtc.poll_output()? {
                Output::Timeout(t) => return Ok(t),
                Output::Transmit(tx) => transport.send(tx).await,
                Output::Event(Event::RtpPacket(p)) => self.receive(p),
                Output::Event(Event::KeyframeRequest(k)) => {
                    if let Some(i) = self.local[1..].iter().position(|&m| m == Some(k.mid)) {
                        self.media.idr[i].store(true, Ordering::Release)
                    }
                }
                _ => {}
            }
        }
    }
}
