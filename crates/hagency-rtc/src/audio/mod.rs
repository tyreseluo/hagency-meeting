//! Mono, 20 ms audio pipeline. Construct a separate decoder and jitter
//! buffer per SSRC. Reorder compressed packets *before* stateful decoding.
#![forbid(unsafe_code)]

use crossbeam_queue::ArrayQueue;
pub use nanoaudio_g722::{G722Decoder, G722Encoder};

pub const SAMPLES: usize = 960;
pub const MAX_PACKET: usize = 1275;

/// System Opus on 48 kHz mono PCM. The factory creates independent states for
/// the microphone and each remote stream. Return None on invalid input.
pub trait ExternalOpusCodec: Send {
    fn encode(&mut self, pcm: &[f32; SAMPLES], out: &mut [u8; MAX_PACKET]) -> Option<usize>;
    fn decode(&mut self, data: &[u8], pcm: &mut [f32; SAMPLES]) -> bool;
}
pub type OpusFactory = fn() -> Box<dyn ExternalOpusCodec>;

/// G.722 mode 1. 320 16 kHz samples encode to 160 octets / 160 RTP ticks.
pub fn encode_g722(state: &mut G722Encoder, pcm: &[i16; 320], out: &mut [u8; 160]) {
    for (pair, byte) in pcm.as_chunks::<2>().0.iter().zip(out) {
        *byte = state.encode_pair(pair[0], pair[1]);
    }
}
pub fn decode_g722(state: &mut G722Decoder, data: &[u8; 160], pcm: &mut [i16; 320]) {
    for (&byte, pair) in data.iter().zip(pcm.as_chunks_mut::<2>().0) {
        pair.copy_from_slice(&state.decode_byte(byte));
    }
}

pub fn encode_pcmu(sample: i16) -> u8 {
    let mag = (sample as i32).abs().min(32635) + 132;
    let exp = 24 - mag.leading_zeros();
    let mantissa = (mag >> (exp + 3)) & 15;
    !((if sample < 0 { 128 } else { 0 }) | (exp as u8) << 4 | mantissa as u8)
}
pub fn decode_pcmu(byte: u8) -> i16 {
    let b = !byte;
    let value = (((i32::from(b & 15) * 8 + 132) << ((b >> 4) & 7)) - 132) as i16;
    if b & 128 != 0 {
        -value
    } else {
        value
    }
}
pub fn encode_pcma(sample: i16) -> u8 {
    let (mask, mag) = if sample < 0 {
        (0x55, !sample as u16)
    } else {
        (0xd5, sample as u16)
    };
    let exp = 8u32.saturating_sub(mag.leading_zeros());
    mask ^ (((exp as u8) << 4) | ((mag >> (exp + 3).max(4)) as u8 & 15))
}
pub fn decode_pcma(byte: u8) -> i16 {
    let b = byte ^ 0x55;
    let exp = (b >> 4) & 7;
    let mut value = i16::from(b & 15) * 16 + 8;
    if exp > 0 {
        value = (value + 256) << (exp - 1);
    }
    if b & 128 != 0 {
        value
    } else {
        -value
    }
}

pub fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

/// Streaming interpolation with one sample of history. Positive correction
/// consumes a faster source clock. Supply ceil(input_len * ratio) + 2 slots.
#[derive(Default)]
pub struct Resampler {
    last: Option<f32>,
    phase: f64,
}
impl Resampler {
    pub fn process(
        &mut self,
        src: &[f32],
        dst: &mut [f32],
        input_hz: u32,
        output_hz: u32,
        ppm: i32,
    ) -> usize {
        if src.is_empty() || input_hz == 0 || output_hz == 0 {
            return 0;
        }
        let step = input_hz as f64 / output_hz as f64 * (1. + ppm.clamp(-2000, 2000) as f64 / 1e6);
        let mut n = 0;
        let prev = self.last.unwrap_or(src[0]);
        while self.phase + 1e-9 < src.len() as f64 && n < dst.len() {
            let i = self.phase as usize;
            let a = if i == 0 { prev } else { src[i - 1] };
            dst[n] = a + (src[i] - a) * (self.phase - i as f64) as f32;
            self.phase += step;
            n += 1;
        }
        self.phase = (self.phase - src.len() as f64).max(0.);
        self.last = src.last().copied();
        n
    }
}

const DEPTH: usize = 16;
struct Packet {
    seq: u16,
    len: usize,
    bytes: [u8; MAX_PACKET],
}
#[derive(Debug, PartialEq, Eq)]
pub enum Playout {
    Priming,
    Decoded,
    Concealed,
}

/// Fixed storage. One owner on the media task. Only PCM rings cross the
/// callback boundary. Wait 2–6 ticks, grow after loss and shrink after 5s.
pub struct JitterBuffer {
    slots: [Option<Packet>; DEPTH],
    head: Option<u16>,
    target: usize,
    delay: usize,
    clean: usize,
    losses: usize,
    last: [f32; SAMPLES],
    started: bool,
}
impl Default for JitterBuffer {
    fn default() -> Self {
        Self {
            slots: [const { None }; DEPTH],
            head: None,
            target: 2,
            delay: 2,
            clean: 0,
            losses: 0,
            last: [0.; SAMPLES],
            started: false,
        }
    }
}
impl JitterBuffer {
    pub fn target_packets(&self) -> usize {
        self.target
    }
    pub fn push(&mut self, seq: u16, bytes: &[u8]) -> bool {
        if bytes.is_empty() || bytes.len() > MAX_PACKET {
            return false;
        }
        let head = *self.head.get_or_insert(seq);
        let delta = seq.wrapping_sub(head) as i16;
        if delta < 0 {
            if self.started
                || delta <= -(DEPTH as i16)
                || self
                    .slots
                    .iter()
                    .flatten()
                    .any(|p| p.seq.wrapping_sub(seq) as usize >= DEPTH)
            {
                return false;
            }
            self.head = Some(seq);
        } else if delta as usize >= DEPTH {
            *self = Self::default();
            self.head = Some(seq);
        }
        let slot = &mut self.slots[seq as usize % DEPTH];
        if slot.is_some() {
            return false;
        }
        let mut packet = Packet {
            seq,
            len: bytes.len(),
            bytes: [0; MAX_PACKET],
        };
        packet.bytes[..bytes.len()].copy_from_slice(bytes);
        *slot = Some(packet);
        true
    }

    pub fn render(
        &mut self,
        out: &mut [f32; SAMPLES],
        decode: impl FnOnce(&[u8], &mut [f32; SAMPLES]) -> bool,
    ) -> Playout {
        out.fill(0.);
        let Some(seq) = self.head else {
            return Playout::Priming;
        };
        if self.delay > 0 {
            self.delay -= 1;
            return Playout::Priming;
        }
        self.started = true;
        self.head = Some(seq.wrapping_add(1));
        let packet = self.slots[seq as usize % DEPTH].take();
        if packet.is_some_and(|p| decode(&p.bytes[..p.len], out)) {
            self.clean += 1;
            self.losses = 0;
            self.last = *out;
            if self.clean >= 250
                && self.target > 2
                && self.slots.iter().flatten().count() >= self.target
            {
                self.slots[seq.wrapping_add(1) as usize % DEPTH] = None;
                self.head = Some(seq.wrapping_add(2));
                self.target -= 1;
                self.clean = 0;
            }
            return Playout::Decoded;
        }
        self.clean = 0;
        self.losses += 1;
        for (s, prev) in out.iter_mut().zip(&mut self.last) {
            *prev *= 0.7;
            *s = *prev;
        }
        if self.losses == 1 && self.target < 6 {
            self.target += 1;
            self.delay = 1;
        }
        if self.losses >= 6 && self.slots.iter().all(Option::is_none) {
            self.head = None;
            self.delay = self.target;
            self.started = false;
            self.last.fill(0.);
        }
        Playout::Concealed
    }
}

/// Bounded lock-free 48 kHz mono queues. Overflow drops the oldest samples.
pub struct AudioIo {
    mic: ArrayQueue<f32>,
    speaker: ArrayQueue<f32>,
}
impl Default for AudioIo {
    fn default() -> Self {
        Self {
            mic: ArrayQueue::new(6 * SAMPLES),
            speaker: ArrayQueue::new(6 * SAMPLES),
        }
    }
}
impl AudioIo {
    pub fn push_mic_pcm_f32(&self, data: &[f32]) {
        for &s in data {
            self.mic.force_push(s);
        }
    }
    pub fn clear_mic(&self) {
        while self.mic.pop().is_some() {}
    }
    pub fn read_mic(&self, out: &mut [f32; SAMPLES]) -> bool {
        if self.mic.len() < SAMPLES {
            return false;
        }
        for s in out {
            *s = self.mic.pop().unwrap_or(0.);
        }
        true
    }
    pub fn playback_depth(&self) -> usize {
        self.speaker.len()
    }
    pub fn push_playback(&self, data: &[f32]) {
        for &s in data {
            self.speaker.force_push(s);
        }
    }
    pub fn mix_playback_pcm_f32(&self, dst: &mut [f32]) {
        for s in dst {
            *s = (*s + self.speaker.pop().unwrap_or(0.)).clamp(-1., 1.)
        }
    }
}
#[cfg(test)]
mod tests;
