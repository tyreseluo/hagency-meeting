use super::{rms, SAMPLES};

/// Conditions one 20 ms, 48 kHz mono microphone block at a time.
/// Playback is an envelope reference for ducking, not an echo cancellation filter.
#[derive(Default)]
pub struct VoiceConditioner {
    hp1: f64,
    hp2: f64,
    rumble: f64,
    gain: f32,
}

impl VoiceConditioner {
    pub fn process(&mut self, pcm: &mut [f32; SAMPLES], speaker_rms: f32) {
        for sample in pcm.iter_mut() {
            let x = if sample.is_finite() {
                *sample as f64
            } else {
                0.
            };
            // Bilinear 80 Hz Butterworth high-pass, Q = 1/sqrt(2), transposed
            // direct form II. Use f64 for closely spaced poles near DC.
            let input = 0.9926225427561188 * x;
            let high = input + self.hp1;
            self.hp1 = self.hp2 - 2. * input + 1.985190657896261 * high;
            self.hp2 = input - 0.9852995131282144 * high;
            // The biquad alone gives 8.8 dB at 50 Hz. One more 60 Hz pole
            // adds 3.9 dB there while costing less than 0.02 dB at 1 kHz.
            let input = 0.9960883500887534 * high;
            let filtered = input + self.rumble;
            self.rumble = 0.9921767001775068 * filtered - input;
            *sample = filtered as f32;
        }

        let level = rms(pcm);
        // Soft knee ending at -52 dBFS. Release attenuation for double-talk
        // as the microphone approaches half the playback reference level.
        let gate = (level / 0.002512).min(1.).powi(2);
        let echo = if speaker_rms > 0.015 {
            0.12 + 0.88 * ((level / speaker_rms - 0.15) / 0.35).clamp(0., 1.)
        } else {
            1.
        };
        let target = gate * echo;
        let rate = if target > self.gain { 0.01 } else { 0.001 };
        for sample in pcm {
            self.gain += (target - self.gain) * rate;
            *sample *= self.gain;
        }
    }
}
