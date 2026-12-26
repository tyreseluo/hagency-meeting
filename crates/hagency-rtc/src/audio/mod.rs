//! Mono, 20 ms audio pipeline. Construct a separate decoder and jitter
//! buffer per SSRC. Reorder compressed packets *before* stateful decoding.
#![forbid(unsafe_code)]

mod voice;
mod whisper;

use crossbeam_queue::ArrayQueue;
pub use nanoaudio_g722::{G722Decoder, G722Encoder};
use std::sync::atomic::{AtomicU32, Ordering};
pub use voice::VoiceConditioner;
pub use whisper::encode_wav_16k_mono;

pub const SAMPLES: usize = 960;
pub const MAX_PACKET: usize = 1275;

/// System Opus on 48 kHz mono PCM. The factory creates independent states for
/// the microphone and each remote stream. Return None on invalid input.
pub trait ExternalOpusCodec: Send {
    fn encode(&mut self, pcm: &[f32; SAMPLES], out: &mut [u8; MAX_PACKET]) -> Option<usize>;
    fn decode(&mut self, data: &[u8], pcm: &mut [f32; SAMPLES]) -> bool;
    /// Decode the missing predecessor without consuming the following frame.
    /// Existing platform codecs without in-band FEC fall through to PLC.
    fn decode_fec(&mut self, _next: &[u8], _pcm: &mut [f32; SAMPLES]) -> bool {
        false
    }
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

/// Streaming linear interpolation. Positive ppm consumes a faster source clock.
/// Keep both endpoints of the last interval for partial upsampling callbacks.
#[derive(Default)]
pub struct Resampler {
    history: Option<[f32; 2]>,
    phase: f64,
}

impl Resampler {
    fn step(input_hz: u32, output_hz: u32, ppm: i32) -> f64 {
        input_hz as f64 / output_hz as f64 * (1. + ppm.clamp(-2000, 2000) as f64 / 1e6)
    }

    // Snap rounding noise at exact integer boundaries consistently on both paths.
    fn index(position: f64) -> isize {
        (position + 1e-9).floor() as isize
    }

    /// Minimum input for the next output block at the current fractional phase.
    /// Use the same rates and correction in the subsequent call to process.
    pub fn needed_input_len(
        &self,
        out_len: usize,
        input_hz: u32,
        output_hz: u32,
        ppm: i32,
    ) -> usize {
        if out_len == 0 || input_hz == 0 || output_hz == 0 {
            return 0;
        }
        let last = self.phase + (out_len - 1) as f64 * Self::step(input_hz, output_hz, ppm);
        Self::index(last).saturating_add(1).max(0) as usize
    }

    pub fn process(
        &mut self,
        src: &[f32],
        dst: &mut [f32],
        input_hz: u32,
        output_hz: u32,
        ppm: i32,
    ) -> usize {
        if input_hz == 0 || output_hz == 0 {
            return 0;
        }
        let step = Self::step(input_hz, output_hz, ppm);
        let [older, prev] = self
            .history
            .unwrap_or_else(|| [src.first().copied().unwrap_or_default(); 2]);
        let mut n = 0;
        for sample in dst {
            let position = self.phase + n as f64 * step;
            let i = Self::index(position);
            if i >= src.len() as isize {
                break;
            }
            let (a, b) = match i {
                -1 => (older, prev),
                0 => (prev, src[0]),
                _ => (src[i as usize - 1], src[i as usize]),
            };
            *sample = a + (b - a) * (position - i as f64).max(0.) as f32;
            n += 1;
        }
        self.phase = self.phase + n as f64 * step - src.len() as f64;
        // A caller providing surplus input with a short output slice discards
        // the surplus. Only the final interpolation interval can be retained.
        if self.phase <= -1. {
            self.phase = 0.;
        }
        if let Some((&last, rest)) = src.split_last() {
            self.history = Some([rest.last().copied().unwrap_or(prev), last]);
        }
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
            slots: std::array::from_fn(|_| None),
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
    last_out_bits: AtomicU32,
    speaker_rms_bits: AtomicU32,
    whisper: whisper::Whisper,
}
impl Default for AudioIo {
    fn default() -> Self {
        Self {
            mic: ArrayQueue::new(6 * SAMPLES),
            speaker: ArrayQueue::new(6 * SAMPLES),
            last_out_bits: AtomicU32::new(0),
            speaker_rms_bits: AtomicU32::new(0),
            whisper: whisper::Whisper::default(),
        }
    }
}
impl AudioIo {
    pub fn push_mic_pcm_f32(&self, data: &[f32]) {
        self.whisper.route(data, |public| {
            for &s in public {
                self.mic.force_push(s);
            }
        });
    }

    /// Call on the control thread. Switching back discards 150 ms of captured
    /// microphone audio before publication can resume.
    pub fn set_whisper_mode(&self, active: bool) {
        self.whisper.set(active, || self.clear_mic());
    }

    pub fn is_whisper_mode(&self) -> bool {
        self.whisper.active()
    }

    pub fn whisper_rms(&self) -> f32 {
        self.whisper.level()
    }

    /// Drain up to 30 seconds of private speech. Starting a new capture clears it.
    pub fn take_whisper_pcm_16k(&self) -> Vec<i16> {
        self.whisper.take()
    }

    pub(crate) fn public_mic_permit(&self) -> Option<impl Drop + '_> {
        self.whisper.public_permit()
    }
    pub fn clear_mic(&self) {
        while self.mic.pop().is_some() {}
    }
    pub fn read_mic(&self, out: &mut [f32; SAMPLES]) -> bool {
        let Some(_permit) = self.public_mic_permit() else {
            return false;
        };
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
    pub(crate) fn speaker_rms(&self) -> f32 {
        f32::from_bits(self.speaker_rms_bits.load(Ordering::Relaxed))
    }

    fn playback(&self, dst: &mut [f32], mix: bool) {
        if dst.is_empty() {
            return;
        }
        let mut last = f32::from_bits(self.last_out_bits.load(Ordering::Relaxed));
        let mut energy = 0.;
        for s in dst.iter_mut() {
            last = match self.speaker.pop() {
                Some(sample) => sample,
                None if last.abs() < 1e-7 => 0.,
                None => last * 0.96,
            };
            energy += last * last;
            let base = if mix { *s } else { 0. };
            *s = (base + last).clamp(-1., 1.);
        }
        self.last_out_bits.store(last.to_bits(), Ordering::Relaxed);
        // Fast attack, ~100 ms release independent of device callback size.
        let level = (energy / dst.len() as f32).sqrt();
        let envelope = level.max(self.speaker_rms() * (-(dst.len() as f32) / 4800.).exp());
        self.speaker_rms_bits
            .store(envelope.to_bits(), Ordering::Relaxed);
    }

    pub fn mix_playback_pcm_f32(&self, dst: &mut [f32]) {
        self.playback(dst, true);
    }

    /// Fill (overwrite) the entire device callback at its native rate. Keep
    /// one resampler per output stream across callbacks. No heap allocation.
    pub fn resample_playback_pcm_f32(
        &self,
        resampler: &mut Resampler,
        sample_rate_hz: u32,
        mut dst: &mut [f32],
    ) {
        if sample_rate_hz == 0 {
            dst.fill(0.);
            return;
        }
        let mut buf = [0.; SAMPLES];
        while !dst.is_empty() {
            let needed = resampler.needed_input_len(dst.len(), 48000, sample_rate_hz, 0);
            let src = &mut buf[..needed.min(SAMPLES)];
            self.playback(src, false);
            let n = resampler.process(src, dst, 48000, sample_rate_hz, 0);
            dst = &mut dst[n..];
        }
    }
}
#[cfg(test)]
mod tests;
