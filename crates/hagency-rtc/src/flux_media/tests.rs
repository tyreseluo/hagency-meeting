use super::*;
use fluxrtc_client::whisper::{Route, State, WhisperRequestId};
use fluxrtc_proto::{RoomEpoch, ScopeEpoch, SignedWhisperGrant};

fn endpoint() -> FluxAudioResilience {
    FluxAudioResilience::new(
        Binding {
            room_id: "meeting".into(),
            room_epoch: RoomEpoch(1),
            owner_peer_id: "alice".into(),
            public_mid: "audio".into(),
            dedicated_mid: "agent".into(),
        },
        true,
        9,
        Some(112),
    )
}

fn tone() -> [f32; SAMPLES] {
    std::array::from_fn(|i| (i as f32 * 0.07).sin() * 0.5)
}

fn encode(f: &mut FluxAudioResilience, i: u16, now: Tick) {
    f.uplink.capture(now, &tone());
    assert!(f
        .encode_g722(now, i, u32::from(i) * 160, 9, 512_000)
        .unwrap());
}

fn observe(f: &mut FluxAudioResilience, lost: u64) -> NetworkQualitySnapshot {
    assert!(f.observe_network(NetworkSample::default()).is_none());
    let sample = NetworkSample {
        up: Counters {
            bytes: 125_000,
            packets: 100,
            lost,
        },
        at: Tick::from_secs(1),
        rtt_ms: Some(32),
        ..Default::default()
    };
    assert!(f
        .observe_network(NetworkSample {
            at: Tick(999_999),
            ..sample
        })
        .is_none());
    f.observe_network(sample).unwrap()
}

#[test]
fn negotiated_red_repairs_thirty_percent_loss_including_two_frame_bursts() {
    let mut f = endpoint();
    f.uplink.set_red_pt("audio", Some(112)).unwrap();
    let sample = observe(&mut f, 30);
    assert_eq!(
        (sample.bars, sample.loss_up_pct, sample.bitrate_up_kbps),
        (1, 30., 1000)
    );
    let mut counts = [0; 2];
    let mut pcm = [0.; SAMPLES];
    for i in 0..102u16 {
        let now = Tick::from_millis(1000 + u64::from(i) * 20);
        encode(&mut f, i, now);
        assert!(f.uplink.dispatch(now, |route, seq, timestamp, p| {
            assert_eq!(route, Route::Public { mid: "audio" });
            assert_eq!(p.redundant_blocks, usize::from(i).min(2));
            if !matches!(i % 10, 1 | 2 | 6) {
                assert!(f
                    .downlink
                    .push(
                        seq,
                        now,
                        Block {
                            pt: p.pt,
                            timestamp,
                            payload: &p.payload
                        }
                    )
                    .unwrap());
            }
        }));
        if i >= 2 {
            match f.render_g722(now, &mut pcm) {
                Some(Recovery::Primary) => counts[0] += 1,
                Some(Recovery::Red) => counts[1] += 1,
                other => panic!("unexpected recovery {other:?} at {i}"),
            }
            assert!(crate::audio::rms(&pcm) > 0.01);
        }
    }
    assert_eq!(counts, [70, 30]);
}

#[test]
fn red_requires_negotiation_and_escalates_at_three_and_eight_percent() {
    for (pt, loss, depth) in [
        (None, 30, 0),
        (Some(112), 2, 0),
        (Some(112), 3, 1),
        (Some(112), 8, 2),
    ] {
        let mut f = endpoint();
        f.uplink.set_red_pt("audio", pt).unwrap();
        observe(&mut f, loss);
        for i in 0..3 {
            let now = Tick::from_millis(1000 + 20 * u64::from(i));
            encode(&mut f, i, now);
            assert!(f.uplink.dispatch(now, |_, _, _, p| {
                assert_eq!(p.redundant_blocks, depth.min(usize::from(i)));
                if i == 2 {
                    assert_eq!(p.pt, if depth == 0 { 9 } else { 112 });
                }
            }));
        }
    }
}

fn block(i: u32) -> Block<'static> {
    Block {
        pt: 9,
        timestamp: i * 160,
        payload: &[42; 160],
    }
}

#[test]
fn sustained_delay_jump_reanchors_g722() {
    let mut f = endpoint();
    let mut pcm = [0.; SAMPLES];
    f.downlink.push(0, Tick::ZERO, block(0)).unwrap();
    let mut delivered = 0;
    for i in 1..=256u16 {
        let now = Tick::from_millis(200 + 20 * u64::from(i));
        while let Some(due) = f.downlink.deadline().filter(|d| *d <= now) {
            if f.render_g722(due, &mut pcm) == Some(Recovery::Primary) {
                delivered += 1;
            }
        }
        f.downlink.push(i, now, block(u32::from(i))).unwrap();
    }
    assert!(delivered > 240);
    assert_eq!(
        f.render_g722(f.downlink.deadline().unwrap(), &mut pcm),
        Some(Recovery::Primary)
    );
}

struct Fec;
impl AudioDecoder for Fec {
    fn decode(&mut self, b: Block<'_>, fec: bool, _: &mut [f32]) -> bool {
        assert_eq!(b.pt, 9);
        !fec || b.timestamp == 320
    }
}

#[test]
fn next_packet_fec_preserves_primary_then_exhausts_to_plc() {
    let mut f = endpoint();
    let b = &mut f.downlink;
    assert_eq!(
        b.push(0, Tick::ZERO, Block { pt: 8, ..block(0) }),
        Err(RedError::InvalidBlock)
    );
    b.push(0, Tick::ZERO, block(0)).unwrap();
    b.push(2, Tick::from_millis(40), block(2)).unwrap();
    for expected in [
        Recovery::Primary,
        Recovery::Fec,
        Recovery::Primary,
        Recovery::Plc,
    ] {
        assert_eq!(
            b.render(b.deadline().unwrap(), &mut Fec, &mut [0.; SAMPLES]),
            Some(expected)
        );
    }
}

fn begin(f: &mut FluxAudioResilience) -> WhisperRequestId {
    let id = f
        .uplink
        .begin_whisper(vec!["helper".into()], Tick(20))
        .unwrap();
    let grant = SignedWhisperGrant {
        payload_b64: "YWJj".into(),
        mac_b64: "ZGVm".into(),
    };
    assert!(f
        .uplink
        .on_whisper_grant_issued(id, "agent", ScopeEpoch(5), 10_000_000, grant, Tick(30))
        .is_some());
    id
}

#[test]
fn private_ack_enables_only_dedicated_mid_and_purges_public_history() {
    let mut f = endpoint();
    f.uplink.set_red_pt("audio", Some(112)).unwrap();
    f.uplink.observe_feedback(0, 30, 100);
    encode(&mut f, 0, Tick(10));
    let id = begin(&mut f);
    f.uplink.capture(Tick(40), &tone());
    assert!(!f.encode_g722(Tick(41), 1, 160, 9, 512_000).unwrap());
    assert!(!f.uplink.dispatch(Tick(42), |_, _, _, _| panic!()));
    assert_eq!(f.uplink.take_local_pcm().len(), 320);
    assert!(!f
        .uplink
        .on_whisper_track_activated(id, ScopeEpoch(4), Tick(50)));
    assert!(f
        .uplink
        .on_whisper_track_activated(id, ScopeEpoch(5), Tick(60)));
    encode(&mut f, 2, Tick(70));
    assert!(f.uplink.dispatch(Tick(80), |route, _, _, p| {
        assert_eq!(
            route,
            Route::Private {
                mid: "agent",
                epoch: ScopeEpoch(5)
            }
        );
        assert_eq!((p.pt, p.redundant_blocks), (9, 0));
    }));
    assert_eq!(f.uplink.end_whisper(), Some(ScopeEpoch(5)));
}

#[test]
fn lost_ack_revokes_once_and_never_enables_public_capture() {
    let mut f = endpoint();
    let id = begin(&mut f);
    assert!(!f
        .uplink
        .on_whisper_track_activated(id, ScopeEpoch(5), Tick(3_000_020)));
    assert_eq!(f.uplink.state(), State::LocalOnly);
    assert_eq!(f.uplink.take_pending_revocation(), Some(ScopeEpoch(5)));
    assert_eq!(f.uplink.end_whisper(), None);
}

#[test]
fn hardware_tail_excludes_exactly_7200_samples() {
    let mut f = endpoint();
    begin(&mut f);
    assert_eq!(f.uplink.end_whisper(), Some(ScopeEpoch(5)));
    f.uplink.capture(Tick(999_999), &[0.5; 7199]);
    assert_eq!(f.uplink.remaining_tail_samples(), 1);
    f.uplink.capture(Tick(1_000_000), &tone());
    assert!(!f.encode_g722(Tick(1_000_001), 1, 160, 9, 512_000).unwrap());
    f.uplink.capture(Tick(1_000_002), &[0.1]);
    assert!(f.encode_g722(Tick(1_000_003), 1, 160, 9, 512_000).unwrap());
}

#[test]
fn host_mute_wins_over_pre_whisper_intent() {
    let mut f = endpoint();
    begin(&mut f);
    f.uplink.set_host_force_muted(true);
    assert_eq!(f.uplink.end_whisper(), Some(ScopeEpoch(5)));
    f.uplink.capture(Tick(100), &[0.5; 8200]);
    f.uplink.set_public_mic(true);
    assert_eq!(f.uplink.state(), State::PublicMuted);
    assert!(!f.encode_g722(Tick(101), 1, 160, 9, 512_000).unwrap());
}

#[test]
fn transport_grade_and_diagnostics_roundtrip() {
    for (transport, bars, grade) in [
        ("UDP", 4, NetworkGrade::Excellent),
        ("TURN/UDP", 3, NetworkGrade::Good),
        ("TCP", 2, NetworkGrade::Fair),
    ] {
        let s = NetworkQualitySnapshot {
            transport: transport.into(),
            bars,
            rtt_ms: Some(130),
            jitter_ms: Some(0),
            loss_up_pct: 0.5,
            loss_down_pct: 1.,
            bitrate_up_kbps: 64,
            bitrate_down_kbps: 1520,
        };
        let peer = PeerNetworkSnapshot::from(&s);
        assert_eq!(peer.grade, grade);
        assert_eq!(NetworkQualitySnapshot::from(peer), s);
    }
}

#[test]
fn unknown_network_and_missing_jitter_stay_unknown() {
    assert_eq!(
        NetworkQualitySnapshot::from(PeerNetworkSnapshot::default()),
        NetworkQualitySnapshot::default()
    );
    assert_eq!(
        PeerNetworkSnapshot::from(NetworkQualitySnapshot::default()),
        PeerNetworkSnapshot::default()
    );
    let mut f = endpoint();
    assert_eq!(observe(&mut f, 0).jitter_ms, None);
    assert_eq!(f.quality().reader().load().grade, NetworkGrade::Excellent);
}

#[derive(Default)]
struct Predictor {
    timestamps: Vec<u32>,
}
impl AudioDecoder for Predictor {
    fn decode(&mut self, packet: Block<'_>, fec: bool, out: &mut [f32]) -> bool {
        if fec {
            return false;
        }
        self.timestamps.push(packet.timestamp);
        out.fill(self.timestamps.len() as f32 / 10.);
        true
    }
}

fn cadence(i: u16) -> Tick {
    Tick::from_millis(20 * u64::from(i))
}

#[test]
fn mixer_tolerates_phase_edges_only_with_a_ready_primary() {
    let mut b = FluxPlayout::new(8000, 9, None);
    let mut decoder = Predictor::default();
    let mut pcm = [0.; SAMPLES];
    for i in 0..3 {
        b.push(i, cadence(i), block(i.into())).unwrap();
    }
    assert_eq!(b.render(Tick(39_950), &mut decoder, &mut pcm), None);
    assert_eq!(b.render_for_mix(Tick(38_999), &mut decoder, &mut pcm), None);
    for now in [39_950, 60_050, 79_950] {
        assert_eq!(
            b.render_for_mix(Tick(now), &mut decoder, &mut pcm),
            Some(Recovery::Primary)
        );
    }
    assert_eq!(decoder.timestamps, [0, 160, 320]);
    assert_eq!(b.render_for_mix(Tick(99_950), &mut decoder, &mut pcm), None);
    assert_eq!(b.deadline(), Some(Tick(100_000)));
    assert_eq!(
        b.render_for_mix(Tick(100_050), &mut decoder, &mut pcm),
        Some(Recovery::Plc)
    );
}

#[test]
fn skipped_ticks_advance_predictor_twice_at_most_and_crossfade_once() {
    let mut b = FluxPlayout::new(8000, 9, None);
    let mut decoder = Predictor::default();
    let mut pcm = [0.; SAMPLES];
    for i in 0..12 {
        b.push(i, cadence(i), block(i.into())).unwrap();
        if matches!(i, 3 | 6 | 7) {
            continue;
        }
        let before = decoder.timestamps.len();
        b.render_for_mix(cadence(i), &mut decoder, &mut pcm);
        assert!(decoder.timestamps.len() - before <= 2);
        if i == 4 {
            assert_eq!(decoder.timestamps, [0, 160, 320]);
            assert_eq!(b.deadline(), Some(cadence(5)));
            assert_eq!(pcm[0], 0.2);
            assert_eq!(pcm[SAMPLES - 1], 0.3);
            assert!(pcm.windows(2).all(|pair| pair[0] < pair[1]));
        }
        if i == 8 {
            assert_eq!(b.deadline(), Some(cadence(8)));
        }
    }
    assert_eq!(
        decoder.timestamps,
        (0..10).map(|i| i * 160).collect::<Vec<_>>()
    );
    assert_eq!(b.deadline(), Some(cadence(12)));
}

#[test]
fn burst_target_decay_repays_debt_without_moving_a_second_peer() {
    let mut burst = FluxPlayout::new(8000, 9, None);
    let mut steady = FluxPlayout::new(8000, 9, None);
    let mut a = Predictor::default();
    let mut b = Predictor::default();
    let mut pcm = [0.; SAMPLES];
    for i in 0..200u16 {
        let now = cadence(i);
        steady.push(i, now, block(i.into())).unwrap();
        // 140 ms of delayed traffic arrives in a single reordered burst.
        if i == 8 {
            for j in [1, 8, 2, 3, 4, 5, 6, 7] {
                burst.push(j, now, block(j.into())).unwrap();
            }
            assert_eq!(burst.buffer.target_ms(), 160);
        } else if i == 0 || i > 8 {
            burst.push(i, now, block(i.into())).unwrap();
        }
        let before = a.timestamps.len();
        burst.render_for_mix(now, &mut a, &mut pcm);
        assert!(a.timestamps.len() - before <= 2);
        if steady.render_for_mix(now, &mut b, &mut pcm).is_some() {
            assert_eq!(steady.deadline(), Some(cadence(i + 1)));
        }
    }
    assert_eq!(burst.buffer.target_ms(), 40);
    assert_eq!(burst.deadline(), Some(cadence(200)));
    assert_eq!(a.timestamps.last(), b.timestamps.last());
    assert_eq!(b.timestamps.len(), 198);
}

#[test]
fn off_grid_phase_recovers_after_three_advancing_frames_on_both_clocks() {
    for (clock, pt) in [(8_000, 9), (48_000, 111)] {
        let step = clock / 50;
        let mut b = FluxPlayout::new(clock, pt, None);
        let mut decoder = Predictor::default();
        let mut resets = 0;
        let mut pcm = [0.; SAMPLES];
        for i in 0..24u16 {
            let timestamp = u32::from(i) * step + if i >= 10 { step / 2 } else { 0 };
            let accepted = b
                .push(
                    i,
                    cadence(i),
                    Block {
                        pt,
                        timestamp,
                        ..block(0)
                    },
                )
                .unwrap();
            assert_eq!(accepted, !matches!(i, 10 | 11));
            if b.take_decoder_reset() {
                assert_eq!(i, 12);
                resets += 1;
                decoder = Predictor::default();
            }
            let mode = b.render_for_mix(cadence(i), &mut decoder, &mut pcm);
            if i >= 14 {
                assert_eq!(mode, Some(Recovery::Primary));
            }
        }
        assert_eq!(resets, 1);
        assert_eq!(decoder.timestamps[0], 12 * step + step / 2);
        assert_eq!(b.rejected_packets(), 2);
    }
}

#[test]
fn reordered_and_duplicate_off_grid_packets_cannot_reset_playout() {
    let mut b = FluxPlayout::new(8000, 9, None);
    assert!(b.push(10, Tick::ZERO, block(10)).unwrap());
    for seq in [7, 8, 9, 11, 11, 11] {
        let off = Block {
            timestamp: u32::from(seq) * 160 + 80,
            ..block(0)
        };
        assert!(!b.push(seq, Tick(1000), off).unwrap());
    }
    assert!(b.push(11, cadence(1), block(11)).unwrap());
    assert!(!b.take_decoder_reset());
    assert_eq!(b.deadline(), Some(cadence(2)));
}

struct ExactPayload<'a>(&'a [u8]);
impl AudioDecoder for ExactPayload<'_> {
    fn decode(&mut self, packet: Block<'_>, _: bool, _: &mut [f32]) -> bool {
        assert_eq!(packet.payload, self.0);
        true
    }
}

#[test]
fn opus_primary_sizes_survive_timestamp_wrap_and_slot_reuse() {
    let mut b = FluxPlayout::new(48_000, 111, None);
    let payload: [u8; MAX_PACKET + 1] = std::array::from_fn(|i| i as u8);
    let stamp = |i: u16| 0xffff_fff0u32.wrapping_add(u32::from(i) * 960);
    let len = |i: u16| [1140, 1141, 1275][usize::from(i) % 3];
    let mut pcm = [0.; SAMPLES];
    for i in 0..100u16 {
        let packet = Block {
            pt: 111,
            timestamp: stamp(i),
            payload: &payload[..len(i)],
        };
        assert!(b.push(i, cadence(i), packet).unwrap());
        if i >= 2 {
            let mut d = ExactPayload(&payload[..len(i - 2)]);
            assert_eq!(
                b.render_for_mix(cadence(i), &mut d, &mut pcm),
                Some(Recovery::Primary)
            );
        }
    }
    assert_eq!(
        b.push(
            100,
            cadence(100),
            Block {
                pt: 111,
                timestamp: stamp(100),
                payload: &payload
            }
        ),
        Err(RedError::TooLarge)
    );
    assert_eq!(b.rejected_packets(), 1);
}

#[test]
fn fec_and_next_primary_both_receive_full_opus_frame() {
    let mut b = FluxPlayout::new(48000, 111, None);
    let data = [7; MAX_PACKET];
    let mut d = ExactPayload(&data);
    let mut pcm = [0.; SAMPLES];
    for i in [0u16, 2] {
        assert!(b
            .push(
                i,
                cadence(i),
                Block {
                    pt: 111,
                    timestamp: u32::from(i) * 960,
                    payload: &data
                }
            )
            .unwrap());
    }
    for expected in [Recovery::Primary, Recovery::Fec, Recovery::Primary] {
        assert_eq!(
            b.render(b.deadline().unwrap(), &mut d, &mut pcm),
            Some(expected)
        );
    }
}
