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
    assert_eq!(mixed, [1., -1., 0.])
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
