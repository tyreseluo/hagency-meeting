use super::*;

#[test]
fn pcmu_vectors() {
    assert_eq!([i16::MIN, 0, i16::MAX].map(encode_pcmu), [0, 255, 128]);
    assert_eq!([0, 255, 128].map(decode_pcmu), [-32124, 0, 32124]);
}
#[test]
fn pcma_vectors() {
    assert_eq!([i16::MIN, 0, i16::MAX].map(encode_pcma), [42, 213, 170]);
    assert_eq!([42, 213, 170].map(decode_pcma), [-32256, 8, 32256]);
}
#[test]
fn g711_roundtrip() {
    for i in i16::MIN..=i16::MAX {
        assert!(i.abs_diff(decode_pcma(encode_pcma(i))) <= 512);
        assert!(i.abs_diff(decode_pcmu(encode_pcmu(i))) <= 644);
    }
}
#[test]
fn g722_wideband_sine_snr() {
    let mut enc = G722Encoder::new();
    let mut dec = G722Decoder::default();
    let mut samples = Vec::new();
    let mut decoded = Vec::new();
    for frame in 0..50 {
        let input = std::array::from_fn(|i| {
            (12000. * ((frame * 320 + i) as f64 * std::f64::consts::TAU * 440. / 16000.).sin())
                as i16
        });
        let mut bytes = [0; 160];
        let mut out = [0; 320];
        encode_g722(&mut enc, &input, &mut bytes);
        decode_g722(&mut dec, &bytes, &mut out);
        samples.extend(input);
        decoded.extend(out);
    }
    // Account for the analysis/synthesis QMF delay.
    let snr = (18..=26)
        .map(|delay| {
            let mut power = 0.;
            let mut error = 0.;
            for (&x, &y) in samples[320..].iter().zip(&decoded[320 + delay..]) {
                power += (x as f64).powi(2);
                error += (x as f64 - y as f64).powi(2);
            }
            10. * (power / error).log10()
        })
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(snr > 22., "snr {snr}");
}
#[test]
fn rms_silence() {
    assert_eq!(rms(&[]), 0.);
    assert_eq!(rms(&[-0.5, 0.5]), 0.5)
}
#[test]
fn resample_rates() {
    for rate in [8000, 16000] {
        let mut small = [0.; 320];
        let mut large = [0.; SAMPLES];
        let n = Resampler::default().process(&[1.; 960], &mut small, 48000, rate, 0);
        assert_eq!(n, rate as usize / 50);
        assert_eq!(
            Resampler::default().process(&small[..n], &mut large, rate, 48000, 0),
            960
        );
        assert_eq!(large, [1.; 960]);
    }
}
#[test]
fn drift_accumulates() {
    let mut r = Resampler::default();
    let n: usize = (0..100)
        .map(|_| r.process(&[1.; 960], &mut [0.; 965], 48000, 48000, 1000))
        .sum();
    assert_eq!(n, 95905)
}
fn decode(p: &[u8], out: &mut [f32; SAMPLES]) -> bool {
    out.fill(p[0] as f32);
    true
}
fn primed() -> JitterBuffer {
    let mut b = JitterBuffer::default();
    assert!(b.push(0, &[2]));
    for _ in 0..2 {
        assert_eq!(b.render(&mut [0.; 960], decode), Playout::Priming)
    }
    b
}
#[test]
fn reorder_wrap() {
    let mut b = primed();
    assert!(b.push(65535, &[1]));
    let mut out = [0.; 960];
    for sample in [1., 2.] {
        assert_eq!(b.render(&mut out, decode), Playout::Decoded);
        assert_eq!(out[0], sample);
    }
}
#[test]
fn duplicate_late_drop() {
    let mut b = primed();
    assert!(!b.push(0, &[1]));
    b.render(&mut [0.; 960], decode);
    assert!(!b.push(0, &[1]));
}
#[test]
fn plc_and_adaptation() {
    let mut b = primed();
    let mut out = [0.; 960];
    b.render(&mut out, decode);
    assert_eq!(b.render(&mut out, decode), Playout::Concealed);
    assert_eq!(out[0], 1.4);
    assert_eq!(b.target_packets(), 3);
    for _ in 0..10 {
        b.render(&mut out, decode);
    }
    assert_eq!(out, [0.; 960]);
    assert!(b.push(1, &[1]));
}
#[test]
fn pcm_ring_is_bounded_and_clips() {
    let io = AudioIo::default();
    io.push_mic_pcm_f32(&[1.; 8 * SAMPLES]);
    let mut p = [0.; 960];
    for _ in 0..6 {
        assert!(io.read_mic(&mut p))
    }
    assert!(!io.read_mic(&mut p));
    io.push_playback(&[0.5, -0.5]);
    let mut mixed = [0.8, -0.8, 0.];
    io.mix_playback_pcm_f32(&mut mixed);
    assert_eq!(mixed, [1., -1., -0.48])
}

#[test]
fn playout_recovers_latency_after_clean_run() {
    let mut b = primed();
    let mut out = [0.; SAMPLES];
    b.render(&mut out, decode);
    b.render(&mut out, decode);
    assert_eq!(b.target_packets(), 3);
    for seq in 2..5 {
        assert!(b.push(seq, &[1]));
    }
    assert_eq!(b.render(&mut out, decode), Playout::Priming);
    for seq in 5..255 {
        assert!(b.push(seq, &[1]));
        assert_eq!(b.render(&mut out, decode), Playout::Decoded);
    }
    assert_eq!(b.target_packets(), 2);
}

#[test]
fn continuous_playback_fills_a_thousand_device_callbacks() {
    for rate in [44100, 48000, 96000] {
        let io = AudioIo::default();
        let mut resampler = Resampler::default();
        let mut consumed = 0;
        let wave = |i: f64| (0.5 + 0.25 * (i * 0.04).sin()) as f32;
        for callback in 0..1000 {
            let needed = resampler.needed_input_len(512, 48000, rate, 0);
            let mut src = [0.; 560];
            for (i, sample) in src[..needed].iter_mut().enumerate() {
                *sample = wave((consumed + i) as f64);
            }
            io.push_playback(&src[..needed]);
            let mut out = [f32::NAN; 512];
            io.resample_playback_pcm_f32(&mut resampler, rate, &mut out);
            assert_eq!(io.playback_depth(), 0);
            consumed += needed;
            for (i, sample) in out.iter().enumerate() {
                // One source sample of interpolation history, including at seams.
                let t = (callback * 512 + i) as f64 * 48000. / rate as f64;
                let expected = wave((t - 1.).max(0.));
                assert!(
                    (sample - expected).abs() < 0.0001,
                    "{rate} Hz, callback {callback}, index {i}: {sample} vs {expected}"
                );
            }
        }
    }
}

#[test]
fn minimum_input_preserves_phase_for_short_and_fractional_blocks() {
    for (rate, ppm) in [(44100, -1000), (48000, 1000), (96000, 0), (8000, 0)] {
        let mut r = Resampler::default();
        let mut consumed = 0;
        let mut produced = 0;
        let step = Resampler::step(48000, rate, ppm);
        for len in [1, 1, 1, 3, 511, 512, 17, 1, 900] {
            let n = r.needed_input_len(len, 48000, rate, ppm);
            let src: Vec<_> = (consumed..consumed + n).map(|i| i as f32).collect();
            let mut dst = vec![f32::NAN; len];
            assert_eq!(r.process(&src, &mut dst, 48000, rate, ppm), len);
            for x in dst {
                assert!((x as f64 - (produced as f64 * step - 1.).max(0.)).abs() < 0.001);
                produced += 1;
            }
            consumed += n;
            assert_eq!(
                consumed,
                ((produced - 1) as f64 * step).floor() as usize + 1
            );
        }
    }
}

#[test]
fn playback_underrun_decays_across_callbacks_and_meter_releases() {
    let io = AudioIo::default();
    io.push_playback(&[0.5; 32]);
    let mut first = [0.; 33];
    io.mix_playback_pcm_f32(&mut first);
    assert_eq!(first[32], 0.48);
    assert!(io.speaker_rms() > 0.45);
    let mut second = [0.; 512];
    io.mix_playback_pcm_f32(&mut second);
    assert_eq!(second[0], 0.48 * 0.96);
    assert!(second.windows(2).all(|p| p[0] >= p[1]));
    assert_eq!(second[511], 0.);
    for _ in 0..40 {
        io.mix_playback_pcm_f32(&mut second);
    }
    assert!(io.speaker_rms() < 0.015);
}

fn conditioned_gain(hz: f32, amplitude: f32, reference: f32) -> f32 {
    let mut filter = VoiceConditioner::default();
    let signal =
        std::array::from_fn(|i| amplitude * (std::f32::consts::TAU * hz * i as f32 / 48000.).sin());
    let mut block = signal;
    for _ in 0..30 {
        block = signal;
        filter.process(&mut block, reference);
    }
    rms(&block) / rms(&signal)
}

#[test]
fn voice_rejects_mains_hum_and_preserves_speech_band() {
    let hum_db = 20. * conditioned_gain(50., 0.25, 0.).log10();
    let speech_db = 20. * conditioned_gain(1000., 0.25, 0.).log10();
    assert!(hum_db < -12., "{hum_db} dB");
    assert!(speech_db.abs() < 0.1, "{speech_db} dB");
}

#[test]
fn gate_and_speaker_ducking_open_for_double_talk() {
    assert!(conditioned_gain(1000., 0.001, 0.) < 0.1);
    assert!(conditioned_gain(1000., 0.02, 0.2) < 0.15);
    assert!(conditioned_gain(1000., 0.2, 0.2) > 0.98);
}

#[test]
fn whisper_is_exclusive_and_tail_is_sample_exact() {
    let io = AudioIo::default();
    let mut block = [0.; SAMPLES];
    io.push_mic_pcm_f32(&[0.9; SAMPLES]);
    io.set_whisper_mode(true);
    assert!(io.is_whisper_mode());
    assert!(io.mic.is_empty());
    for _ in 0..15 {
        io.push_mic_pcm_f32(&[-0.5; 512]);
        assert!(!io.read_mic(&mut block));
        assert!(io.mic.is_empty());
    }
    assert_eq!(io.whisper_rms(), 0.5);
    io.set_whisper_mode(false);
    assert!(!io.is_whisper_mode());
    assert_eq!(io.whisper_rms(), 0.);
    for _ in 0..14 {
        io.push_mic_pcm_f32(&[0.9; 512]);
        assert!(!io.read_mic(&mut block));
        assert!(io.mic.is_empty());
    }
    let mut straddle = [0.25; 512];
    straddle[..32].fill(0.9);
    io.push_mic_pcm_f32(&straddle);
    assert_eq!(io.mic.len(), 480);
    io.push_mic_pcm_f32(&[0.25; 480]);
    assert!(io.read_mic(&mut block));
    assert_eq!(block, [0.25; SAMPLES]);

    let private = io.take_whisper_pcm_16k();
    assert_eq!(private, vec![-16384; 2560]);
    assert!(io.take_whisper_pcm_16k().is_empty());
    let wav = encode_wav_16k_mono(&private);
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[4..8], &5156u32.to_le_bytes());
    assert_eq!(&wav[8..16], b"WAVEfmt ");
    assert_eq!(&wav[16..24], &[16, 0, 0, 0, 1, 0, 1, 0]);
    assert_eq!(&wav[24..28], &16000u32.to_le_bytes());
    assert_eq!(&wav[28..32], &32000u32.to_le_bytes());
    assert_eq!(&wav[32..40], b"\x02\x00\x10\x00data");
    assert_eq!(&wav[40..44], &5120u32.to_le_bytes());
    assert_eq!(wav.len(), 44 + 5120);
    assert!(wav[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .all(|&s| i16::from_le_bytes(s) == -16384));
}

#[test]
fn whisper_capture_is_bounded_and_new_session_starts_empty() {
    let io = AudioIo::default();
    io.set_whisper_mode(true);
    for _ in 0..1501 {
        io.push_mic_pcm_f32(&[0.5; SAMPLES]);
    }
    assert_eq!(io.take_whisper_pcm_16k().len(), 480_000);
    io.push_mic_pcm_f32(&[0.25; 5]);
    io.set_whisper_mode(false);
    io.set_whisper_mode(true);
    io.push_mic_pcm_f32(&[-1.; 3]);
    assert_eq!(io.take_whisper_pcm_16k(), [i16::MIN]);
    assert!(io.mic.is_empty());
}
