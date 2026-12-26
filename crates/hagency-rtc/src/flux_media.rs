//! Media primitives shared by the Hagency session and scoped FluxRTC drivers.
//! The legacy session has one audio MID. It must never send private RTP or
//! assume a RED PT. Scoped drivers supply the authenticated MID pair and clock.
use crate::{
    audio::{decode_g722, encode_g722, G722Decoder, G722Encoder, Resampler, SAMPLES},
    NetworkQualitySnapshot,
};
use fluxrtc_client::{
    jitter::{AudioDecoder, Recovery},
    quality::{Counters, NetworkSample},
    red_uplink::{Block, RedError},
    whisper::Binding,
    JitterBuffer, NetworkQuality, WhisperUplinkController,
};
use fluxrtc_proto::{NetworkGrade, PeerNetworkSnapshot, Tick, TransportKind};

/// One 20 ms compressed audio stream per remote SSRC. PCM is always mixed
/// at 48 kHz even when the negotiated RTP clock is 8 kHz (G.722, G.711).
pub struct FluxPlayout {
    buffer: JitterBuffer,
    primary_pt: u8,
    red_pt: Option<u8>,
}

impl FluxPlayout {
    pub fn new(clock: u32, primary_pt: u8, red_pt: Option<u8>) -> Self {
        Self {
            buffer: JitterBuffer::new(clock, 48_000),
            primary_pt,
            red_pt,
        }
    }

    pub fn push(&mut self, seq: u16, arrival: Tick, packet: Block<'_>) -> Result<bool, RedError> {
        if packet.pt == self.primary_pt {
            Ok(self.buffer.push(seq, arrival, packet))
        } else if self.red_pt == Some(packet.pt) && packet.pt < 128 {
            self.buffer
                .push_red(seq, packet.timestamp, arrival, packet.payload)
        } else {
            Err(RedError::InvalidBlock)
        }
    }

    pub fn deadline(&self) -> Option<Tick> {
        self.buffer.deadline()
    }

    pub fn render(
        &mut self,
        now: Tick,
        decoder: &mut impl AudioDecoder,
        pcm: &mut [f32; SAMPLES],
    ) -> Option<Recovery> {
        let mut checked = CheckedDecoder {
            pt: self.primary_pt,
            decoder,
        };
        self.buffer.render(now, &mut checked, pcm)
    }
}

// Each RED block has its own PT. Never pass a different codec's data to a
// stateful decoder, including when attempting next-packet FEC.
struct CheckedDecoder<'a, D> {
    pt: u8,
    decoder: &'a mut D,
}
impl<D: AudioDecoder> AudioDecoder for CheckedDecoder<'_, D> {
    fn decode(&mut self, block: Block<'_>, fec: bool, out: &mut [f32]) -> bool {
        block.pt == self.pt && self.decoder.decode(block, fec, out)
    }
}

#[derive(Default)]
pub(crate) struct G722Pcm {
    decoder: G722Decoder,
    rate: Resampler,
}

impl AudioDecoder for G722Pcm {
    fn decode(&mut self, block: Block<'_>, fec: bool, out: &mut [f32]) -> bool {
        if fec || out.len() != SAMPLES {
            return false;
        }
        let Ok(data) = block.payload.try_into() else {
            return false;
        };
        let mut samples = [0i16; 320];
        decode_g722(&mut self.decoder, data, &mut samples);
        let input = samples.map(|v| v as f32 / 32768.);
        self.rate.process(&input, out, 16_000, 48_000, 0) == SAMPLES
    }
}

/// Scoped mono G.722 endpoint. One uplink per microphone. Use additional
/// FluxPlayout instances for other SSRCs. The uplink owns the adaptive
/// RedUplinkController so history is purged atomically with the encoder on
/// every scope change. Configure set_red_pt only after negotiation per MID.
///
/// Feed 48 kHz hardware PCM to uplink.capture, including during the tail.
/// Dispatch using the returned Route (never remap private to public), and
/// signal epochs returned by take_pending_revocation and end_whisper.
pub struct FluxAudioResilience {
    pub uplink: WhisperUplinkController<G722Encoder>,
    pub downlink: FluxPlayout,
    decoder: G722Pcm,
    quality: NetworkQuality,
    previous_up: Option<Counters>,
}

impl FluxAudioResilience {
    pub fn new(
        binding: Binding,
        mic_enabled: bool,
        receive_pt: u8,
        receive_red_pt: Option<u8>,
    ) -> Self {
        Self {
            uplink: WhisperUplinkController::with_codec(binding, 48_000, mic_enabled),
            downlink: FluxPlayout::new(8_000, receive_pt, receive_red_pt),
            decoder: G722Pcm::default(),
            quality: NetworkQuality::default(),
            previous_up: None,
        }
    }

    /// Queue one G.722 frame in the current scope. Timestamps advance by
    /// 160 RTP ticks. Average triplets before decimation to 16 kHz.
    pub fn encode_g722(
        &mut self,
        now: Tick,
        seq: u16,
        timestamp: u32,
        pt: u8,
        budget_bps: u32,
    ) -> Result<bool, RedError> {
        self.uplink
            .encode_next_into(now, seq, timestamp, pt, budget_bps, |codec, pcm, out| {
                let input = std::array::from_fn(|i| {
                    let [a, b, c] = pcm.as_chunks::<3>().0[i];
                    ((i32::from(a) + i32::from(b) + i32::from(c)) / 3) as i16
                });
                let mut frame = [0; 160];
                encode_g722(codec, &input, &mut frame);
                out.extend_from_slice(&frame);
            })
    }

    /// Mix a due frame into a 48 kHz block for AudioIo::push_playback.
    pub fn render_g722(&mut self, now: Tick, pcm: &mut [f32; SAMPLES]) -> Option<Recovery> {
        self.downlink.render(now, &mut self.decoder, pcm)
    }

    pub fn quality(&self) -> &NetworkQuality {
        &self.quality
    }

    /// Apply only completed, non-overlapping intervals. Feed raw packet
    /// deltas to the uplink's loss EWMA, never a second smoothed grade.
    pub fn observe_network(&mut self, sample: NetworkSample) -> Option<NetworkQualitySnapshot> {
        let last = *self.previous_up.get_or_insert(sample.up);
        if !self.quality.observe(sample) {
            return None;
        }
        self.previous_up = Some(sample.up);
        let delta = |new: u64, old: u64| new.saturating_sub(old).min(u64::from(u32::MAX)) as u32;
        self.uplink.observe_feedback(
            0,
            delta(sample.up.lost, last.lost),
            delta(sample.up.packets, last.packets),
        );
        let snapshot = self.quality.reader().load_full();
        let mut out = NetworkQualitySnapshot::from(snapshot.as_ref());
        // The live sample retains the distinction between missing and zero.
        out.rtt_ms = sample.rtt_ms;
        out.jitter_ms = sample.jitter_ms;
        Some(out)
    }
}

/// The compact Hagency view has no video layer, RED overhead or degradation
/// fields. Zero-valued measurements on an ungraded link are unavailable.
impl From<&PeerNetworkSnapshot> for NetworkQualitySnapshot {
    fn from(s: &PeerNetworkSnapshot) -> Self {
        if s == &PeerNetworkSnapshot::default() {
            return Self::default();
        }
        Self {
            bars: s.bars.min(4),
            rtt_ms: (s.bars != 0 || s.rtt_ms != 0).then_some(s.rtt_ms),
            jitter_ms: (s.bars != 0 || s.jitter_ms != 0).then_some(s.jitter_ms),
            loss_up_pct: s.loss_up_pct,
            loss_down_pct: s.loss_down_pct,
            bitrate_up_kbps: s.bitrate_up_kbps,
            bitrate_down_kbps: s.bitrate_down_kbps,
            transport: match s.transport {
                TransportKind::UdpDirect => "UDP",
                TransportKind::TurnUdp => "TURN/UDP",
                TransportKind::IceTcp => "TCP",
            }
            .into(),
        }
    }
}

impl From<&NetworkQualitySnapshot> for PeerNetworkSnapshot {
    fn from(s: &NetworkQualitySnapshot) -> Self {
        let bars = s.bars.min(4);
        Self {
            grade: match bars {
                4 => NetworkGrade::Excellent,
                3 => NetworkGrade::Good,
                2 => NetworkGrade::Fair,
                1 => NetworkGrade::Poor,
                _ => NetworkGrade::Unknown,
            },
            bars,
            rtt_ms: s.rtt_ms.unwrap_or_default(),
            jitter_ms: s.jitter_ms.unwrap_or_default(),
            loss_up_pct: s.loss_up_pct,
            loss_down_pct: s.loss_down_pct,
            bitrate_up_kbps: s.bitrate_up_kbps,
            bitrate_down_kbps: s.bitrate_down_kbps,
            transport: match s.transport.as_str() {
                "TCP" => TransportKind::IceTcp,
                "TURN/UDP" => TransportKind::TurnUdp,
                _ => TransportKind::UdpDirect,
            },
            ..Default::default()
        }
    }
}

impl From<PeerNetworkSnapshot> for NetworkQualitySnapshot {
    fn from(s: PeerNetworkSnapshot) -> Self {
        (&s).into()
    }
}
impl From<NetworkQualitySnapshot> for PeerNetworkSnapshot {
    fn from(s: NetworkQualitySnapshot) -> Self {
        (&s).into()
    }
}

#[cfg(test)]
mod tests;
