use super::rms;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    RwLock,
};

const CAPACITY: usize = 30 * 16_000;
const TAIL: usize = fluxrtc_proto::WHISPER_TAIL_GUARD_SAMPLES_48K;

#[derive(Default)]
struct Capture {
    pcm: Vec<i16>,
    sum: f32,
    count: u8,
}

impl Capture {
    fn push(&mut self, data: &[f32]) {
        for &sample in data {
            if self.pcm.len() == CAPACITY {
                break;
            }
            // Integrate over each group of three, even across callback boundaries.
            self.sum += sample;
            self.count += 1;
            if self.count == 3 {
                self.pcm.push((self.sum * (32768. / 3.)).round() as i16);
                self.sum = 0.;
                self.count = 0;
            }
        }
    }
}

/// Mode changes take the exclusive lock. The capture callback and the RTC
/// sender only try-lock and fail closed while a transition is in progress.
#[derive(Default)]
pub(super) struct Whisper {
    active: AtomicBool,
    tail: AtomicUsize,
    level: AtomicU32,
    capture: RwLock<Capture>,
}

impl Whisper {
    pub fn active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    pub fn set(&self, active: bool, clear_mic: impl FnOnce()) {
        let mut capture = self.capture.write().unwrap();
        if active == self.active() {
            return;
        }
        if active {
            clear_mic();
            capture.pcm.clear();
            capture.pcm.reserve_exact(CAPACITY);
            capture.count = 0;
            capture.sum = 0.;
        }
        self.tail
            .store(if active { 0 } else { TAIL }, Ordering::Release);
        self.level.store(0, Ordering::Relaxed);
        self.active.store(active, Ordering::Release);
    }

    pub fn take(&self) -> Vec<i16> {
        let mut capture = self.capture.write().unwrap();
        let replacement = if self.active() {
            Vec::with_capacity(CAPACITY)
        } else {
            Vec::new()
        };
        std::mem::replace(&mut capture.pcm, replacement)
    }

    pub fn route(&self, data: &[f32], public: impl FnOnce(&[f32])) {
        if self.active() {
            if let Ok(mut capture) = self.capture.try_write() {
                if self.active() {
                    capture.push(data);
                    self.level.store(rms(data).to_bits(), Ordering::Relaxed);
                }
            }
            return;
        }
        let Ok(_permit) = self.capture.try_read() else {
            return;
        };
        if self.active() {
            return;
        }
        let remaining = self.tail.load(Ordering::Acquire);
        let skip = remaining.min(data.len());
        if skip != 0 {
            self.tail.store(remaining - skip, Ordering::Release);
        }
        public(&data[skip..]);
    }

    pub fn public_permit(&self) -> Option<impl Drop + '_> {
        if self.active() {
            return None;
        }
        let guard = self.capture.try_read().ok()?;
        (!self.active() && self.tail.load(Ordering::Acquire) == 0).then_some(guard)
    }
}

/// RIFF/WAVE PCM16 little-endian, mono at 16 kHz.
pub fn encode_wav_16k_mono(samples: &[i16]) -> Vec<u8> {
    let len = u32::try_from(std::mem::size_of_val(samples)).expect("WAV exceeds RIFF limit");
    let mut wav = Vec::with_capacity(44 + len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(
        &len.checked_add(36)
            .expect("WAV exceeds RIFF limit")
            .to_le_bytes(),
    );
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&16_000u32.to_le_bytes());
    wav.extend_from_slice(&32_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&len.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}
