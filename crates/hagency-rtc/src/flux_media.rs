//! Media primitives shared by the Hagency session and scoped FluxRTC drivers.
//! The meeting mic and system audio MIDs are both public. Never send private RTP or
//! assume a RED PT. Scoped drivers supply the authenticated MID pair and clock.
use crate::{
    audio::{decode_g722, encode_g722, G722Decoder, G722Encoder, Resampler, MAX_PACKET, SAMPLES},
    NetworkQualitySnapshot,
};
use fluxrtc_client::{
    jitter::{AudioDecoder, Recovery},
    quality::{Counters, NetworkSample},
    red_uplink::{unpack_blocks, Block, RedError},
    whisper::Binding,
    JitterBuffer, NetworkQuality, WhisperUplinkController, MAX_PAYLOAD,
};
use fluxrtc_proto::{NetworkGrade, PeerNetworkSnapshot, Tick, TransportKind};

const SLOTS: usize = 32;
const MIX_TOLERANCE_US: u64 = 1_000;
const PHASE_RUN: u8 = 3;

// Mirror primary presence for the mixer's early-read decision. For an Opus
// frame larger than FluxRTC's wire MTU, retain just its trailing bytes here.
// The primary prefix in the jitter buffer still participates in timing/FEC.
#[derive(Clone, Copy)]
struct Primary {
    timestamp: Option<u32>,
    extra: [u8; MAX_PACKET - MAX_PAYLOAD],
    extra_len: usize,
}

impl Primary {
    fn store(&mut self, packet: Block<'_>) {
        self.timestamp = Some(packet.timestamp);
        let tail = packet.payload.get(MAX_PAYLOAD..).unwrap_or_default();
        self.extra_len = tail.len();
        self.extra[..tail.len()].copy_from_slice(tail);
    }
}

#[derive(Clone, Copy)]
struct Phase {
    seq: u16,
    ts: u32,
    run: u8,
}

/// One 20 ms compressed audio stream per remote SSRC. PCM is always mixed
/// at 48 kHz even when the negotiated RTP clock is 8 kHz (G.722, G.711).
pub struct FluxPlayout {
    buffer: JitterBuffer,
    primary_pt: u8,
    red_pt: Option<u8>,
    step: u32,
    next: Option<u32>,
    head: usize,
    slots: Box<[Primary; SLOTS]>,
    newest: Option<u16>,
    candidate: Option<Phase>,
    started: bool,
    reset_decoder: bool,
    rejected: u64,
}

impl FluxPlayout {
    pub fn new(clock: u32, primary_pt: u8, red_pt: Option<u8>) -> Self {
        Self {
            buffer: JitterBuffer::new(clock, 48_000),
            primary_pt,
            red_pt,
            step: clock / 50,
            next: None,
            head: 0,
            slots: Box::new(
                [Primary {
                    timestamp: None,
                    extra: [0; MAX_PACKET - MAX_PAYLOAD],
                    extra_len: 0,
                }; SLOTS],
            ),
            newest: None,
            candidate: None,
            started: false,
            reset_decoder: false,
            rejected: 0,
        }
    }

    /// Consume once before decoding after a discontinuity. The platform
    /// decoder's predictor belongs to the old RTP timeline.
    pub fn take_decoder_reset(&mut self) -> bool {
        std::mem::take(&mut self.reset_decoder)
    }

    pub fn rejected_packets(&self) -> u64 {
        self.rejected
    }

    pub fn push(&mut self, seq: u16, arrival: Tick, packet: Block<'_>) -> Result<bool, RedError> {
        let result = self.insert(seq, arrival, packet);
        if result != Ok(true) {
            self.rejected = self.rejected.saturating_add(1);
        }
        result
    }

    fn insert(&mut self, seq: u16, arrival: Tick, packet: Block<'_>) -> Result<bool, RedError> {
        let red = packet.pt != self.primary_pt;
        if packet.pt >= 128 || (red && self.red_pt != Some(packet.pt)) {
            return Err(RedError::InvalidBlock);
        }
        if packet.payload.len() > MAX_PACKET {
            return Err(RedError::TooLarge);
        }
        if packet.payload.is_empty() {
            return Err(RedError::InvalidBlock);
        }
        let ts = packet.timestamp;
        let delta = ts.wrapping_sub(self.next.unwrap_or(ts)) as i32;
        let step = self.step as i32;
        let advances = self
            .newest
            .is_none_or(|last| (seq.wrapping_sub(last) as i16) > 0);
        let off_grid = delta % step != 0;
        if off_grid {
            if !advances {
                return Ok(false);
            }
            // Count only well-formed receipts on a consistent new phase.
            if red {
                let blocks = unpack_blocks(ts, packet.payload)?;
                if blocks
                    .as_slice()
                    .last()
                    .is_none_or(|b| b.pt != self.primary_pt)
                {
                    return Err(RedError::InvalidBlock);
                }
            }
            let run = self
                .candidate
                .filter(|p| {
                    (seq.wrapping_sub(p.seq) as i16) > 0 && ts.wrapping_sub(p.ts) == self.step
                })
                .map_or(1, |p| p.run + 1);
            self.candidate = Some(Phase { seq, ts, run });
            if run < PHASE_RUN {
                return Ok(false);
            }
            // The pinned buffer has no public reset. Rebuild only on a
            // confirmed phase change, never for ordinary loss or reordering.
            self.buffer = JitterBuffer::new(self.step * 50, 48_000);
            self.started = false;
        }
        let accepted = if red {
            self.buffer.push_red(seq, ts, arrival, packet.payload)?
        } else {
            self.buffer.push(
                seq,
                arrival,
                Block {
                    payload: &packet.payload[..packet.payload.len().min(MAX_PAYLOAD)],
                    ..packet
                },
            )
        };
        if !accepted {
            return Ok(false);
        }
        self.candidate = None;
        let mut offset = delta / step;
        // Follow FluxRTC's own reanchors on large jumps and sustained late
        // arrivals too. Before the first render it can instead prepend data.
        if off_grid || offset >= SLOTS as i32 || (offset < 0 && self.started) {
            for slot in self.slots.iter_mut() {
                slot.timestamp = None;
            }
            self.next = Some(ts);
            self.reset_decoder = true;
            self.newest = None;
            offset = 0;
        } else if offset < 0 {
            self.head = self.head.wrapping_add_signed(offset as isize) % SLOTS;
            self.next = Some(ts);
            offset = 0;
        }
        if advances || self.newest.is_none() {
            self.newest = Some(seq);
        }
        self.next.get_or_insert(ts);
        // Apply the signed timestamp difference before division, including
        // across u32 wrap. An absolute timestamp / step index aliases there.
        self.slots[(self.head + offset as usize) % SLOTS].store(packet);
        Ok(true)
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
        let ts = self.next?;
        let mut checked = CheckedDecoder {
            pt: self.primary_pt,
            decoder,
            primary: &self.slots[self.head],
            following: &self.slots[(self.head + 1) % SLOTS],
        };
        let mode = self.buffer.render(now, &mut checked, pcm)?;
        self.started = true;
        self.slots[self.head].timestamp = None;
        self.head = (self.head + 1) % SLOTS;
        self.next = Some(ts.wrapping_add(self.step));
        Some(mode)
    }

    fn mix_time(&self, now: Tick) -> Tick {
        // Never synthesize PLC early for a missing packet.
        if self.next.is_some() && self.slots[self.head].timestamp == self.next {
            now.saturating_add_us(MIX_TOLERANCE_US)
        } else {
            now
        }
    }

    /// Advance at most two frames through one decoder, returning exactly
    /// one device contribution. The strict render API never borrows time.
    pub fn render_for_mix(
        &mut self,
        now: Tick,
        decoder: &mut impl AudioDecoder,
        pcm: &mut [f32; SAMPLES],
    ) -> Option<Recovery> {
        let first = self.render(self.mix_time(now), decoder, pcm)?;
        let at = self.mix_time(now);
        if self.deadline().is_none_or(|due| due > at) {
            return Some(first);
        }
        let mut later = [0.; SAMPLES];
        let second = self.render(at, decoder, &mut later)?;
        // Overlap-add preserves both boundary samples and avoids a gain jump.
        for (i, (a, b)) in pcm.iter_mut().zip(later).enumerate() {
            *a += (b - *a) * (i as f32 / (SAMPLES - 1) as f32);
        }
        Some(if second == Recovery::Plc {
            first
        } else {
            second
        })
    }
}

struct CheckedDecoder<'a, D> {
    pt: u8,
    decoder: &'a mut D,
    primary: &'a Primary,
    following: &'a Primary,
}
impl<D: AudioDecoder> AudioDecoder for CheckedDecoder<'_, D> {
    fn decode(&mut self, block: Block<'_>, fec: bool, out: &mut [f32]) -> bool {
        if block.pt != self.pt {
            return false;
        }
        let slot = if fec { self.following } else { self.primary };
        // RFC 2198 redundant blocks are at most 1023 bytes and cannot
        // accidentally pick up the extension after a failed primary decode.
        if block.payload.len() == MAX_PAYLOAD
            && slot.timestamp == Some(block.timestamp)
            && slot.extra_len != 0
        {
            let mut data = [0; MAX_PACKET];
            let n = MAX_PAYLOAD + slot.extra_len;
            data[..MAX_PAYLOAD].copy_from_slice(block.payload);
            data[MAX_PAYLOAD..n].copy_from_slice(&slot.extra[..slot.extra_len]);
            return self.decoder.decode(
                Block {
                    payload: &data[..n],
                    ..block
                },
                fec,
                out,
            );
        }
        self.decoder.decode(block, fec, out)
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
        if self.downlink.take_decoder_reset() {
            self.decoder = G722Pcm::default();
        }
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
