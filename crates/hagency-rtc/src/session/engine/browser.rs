//! Exercise browser-sized RTP and paced native screen frames over SRTP.
use super::*;
use tokio::time::{sleep_until, timeout};

// Parameter set 0, picture set 0 referencing it, and slices using picture set 0.
const SETS: &[u8] = &[
    0x78, 0, 6, 0x67, 0x42, 0xe0, 0x33, 0xda, 0x79, 0, 4, 0x68, 0xce, 0x3c, 0x80,
];
const ANNEX_SETS: &[u8] = &[
    0, 0, 0, 1, 0x67, 0x42, 0xe0, 0x33, 0xda, 0x79, 0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80,
];
const IDR: &[u8] = &[0x65, 0x88, 0x84, 0x21];

struct Opus;
impl ExternalOpusCodec for Opus {
    fn encode(&mut self, _: &[f32; SAMPLES], _: &mut [u8; MAX_PACKET]) -> Option<usize> {
        None
    }
    fn decode(&mut self, _: &[u8], _: &mut [f32; SAMPLES]) -> bool {
        false
    }
}

fn send_idr(sender: &mut Engine, track: usize, frame: u8) {
    let pt = 108;
    let mid = sender.local[track].unwrap();
    assert!(sender
        .rtc
        .media(mid)
        .unwrap()
        .remote_pts()
        .contains(&pt.into()));
    let ts = 90_000 + u32::from(frame) * 1500;
    if frame == 0 {
        sender.write(track, mid, pt.into(), ts, false, SETS);
    }
    let value = pt + frame + track as u8;
    for header in [0x85, 0x45] {
        let mut fu = [value; 1200];
        fu[..2].copy_from_slice(&[0x7c, header]);
        if header == 0x85 {
            fu[2..5].copy_from_slice(&IDR[1..]);
        }
        sender.write(track, mid, pt.into(), ts, header == 0x45, &fu[..]);
    }
}

#[tokio::test]
async fn encrypted_browser_profiles_and_bare_idrs() {
    let mut received = [0u8; 2];
    let encrypted = browser_loopback(
        &[109; 64],
        |sender| {
            for track in 1..=2 {
                send_idr(sender, track, 0);
                send_idr(sender, track, 1);
            }
        },
        |unit| {
            let i = unit.is_screen_share as usize;
            let frame = received[i];
            // An ordinary bare IDR should not be prefixed from the recovery cache.
            let mut expected = if frame == 0 {
                ANNEX_SETS.to_vec()
            } else {
                Vec::new()
            };
            expected.extend([0, 0, 0, 1]);
            expected.extend_from_slice(IDR);
            expected.extend([109 + i as u8 + frame; 2393]);
            assert_eq!(unit.annex_b, expected);
            received[i] += 1;
            received == [2, 2]
        },
    )
    .await;
    assert_eq!(received, [2, 2]);
    assert_eq!(encrypted, 10);
}

#[tokio::test]
async fn encrypted_2560x1440_screen_idr_survives_multi_fu_a() {
    let au = crate::synthetic::screen_2k_idr(1440);
    let units = crate::rtp_h264::split_annex_b(&au);
    assert_eq!(&units[0][..4], &[0x67, 0x42, 0xe0, 0x33]);
    assert!(units[2].len() > 65536 && is_refresh(&au));
    let packets = crate::rtp_h264::packetize(&au).unwrap();
    assert!(packets[1..].iter().all(|p| p[0] & 31 == 28));
    let mut received = false;
    let encrypted = browser_loopback(
        &packets[1][..64],
        |sender| {
            sender.set_enabled([false, false, true]);
            sender.media.take_keyframe_request(true);
            sender.media.push_encoded(VideoAccessUnit {
                peer_id: "alice".into(),
                is_screen_share: true,
                pts_us: 1_000_000,
                annex_b: au.clone(),
            });
            sender.drain_video();
        },
        |unit| {
            assert!(!received && unit.is_screen_share);
            assert_eq!(unit.pts_us, 1_000_000);
            assert_eq!(unit.annex_b.len(), au.len());
            assert!(unit.annex_b == au);
            received = true;
            true
        },
    )
    .await;
    assert!(received);
    assert_eq!(encrypted, packets.len());
}

async fn browser_loopback(
    plaintext: &[u8],
    publish: impl FnOnce(&mut Engine),
    verify: impl FnMut(VideoAccessUnit) -> bool,
) -> usize {
    timeout(Duration::from_secs(5), exchange(plaintext, publish, verify))
        .await
        .unwrap()
}

async fn exchange(
    plaintext: &[u8],
    publish: impl FnOnce(&mut Engine),
    mut verify: impl FnMut(VideoAccessUnit) -> bool,
) -> usize {
    let ip = "127.0.0.1".parse().unwrap();
    let mut ta = Transport::bind(ip).await.unwrap();
    let mut tb = Transport::bind(ip).await.unwrap();
    let ma = Arc::new(MediaBridge::default());
    let mb = Arc::new(MediaBridge::default());
    let mut a = Engine::new(ta.addr, ma.clone(), Some(|| Box::new(Opus))).unwrap();
    let mut b = Engine::new(tb.addr, mb.clone(), Some(|| Box::new(Opus))).unwrap();
    let offer = a.offer("alice").unwrap();
    for field in [
        "111 opus/48000",
        "108 H264/90000",
        "109 rtx/90000",
        "a=fmtp:109 apt=108",
        "profile-level-id=42e033",
        "level-asymmetry-allowed=1",
        "transport-cc",
    ] {
        assert!(offer.contains(field), "missing {field} in {offer}");
    }
    assert!(!offer.contains("111 rtx/"));
    assert!(!offer.contains("profile-level-id=42001f"));
    let answer = b.answer(&offer).unwrap();
    a.accept(&answer).unwrap();
    let mut ba = Box::new([0; 65536]);
    let mut bb = Box::new([0; 65536]);
    let mut publish = Some(publish);
    let mut encrypted = 0;
    let mut finish = Instant::now() + Duration::from_secs(6);
    loop {
        let at = a.poll(&mut ta).await.unwrap();
        let bt = b.poll(&mut tb).await.unwrap();
        if a.rtc.is_connected() && b.rtc.is_connected() {
            if let Some(send) = publish.take() {
                ma.take_keyframe_request(false);
                ma.take_keyframe_request(true);
                send(&mut a);
                continue;
            }
        }
        while let Some(unit) = mb.pop_encoded() {
            assert_eq!(unit.peer_id, "alice");
            if verify(unit) {
                finish = Instant::now() + Duration::from_millis(100);
            }
        }
        if publish.is_none() {
            assert!(!ma.take_keyframe_request(false));
            assert!(!ma.take_keyframe_request(true));
        }
        tokio::select! {
            data=ta.recv(&mut ba)=>{
                let (proto,src,dst,n)=data.unwrap();
                a.input(proto,src,dst,&ba[..n]).unwrap();
            }
            data=tb.recv(&mut bb)=>{
                let (proto,src,dst,n)=data.unwrap();
                if n>12 && bb[0]>>6 == 2 && bb[1]&127 == 108 {
                    assert!(!bb[..n].windows(plaintext.len()).any(|w| w == plaintext));
                    encrypted+=1;
                }
                b.input(proto,src,dst,&bb[..n]).unwrap();
            }
            _=sleep_until(at.into())=>a.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
            _=sleep_until(bt.into())=>b.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
            _=sleep_until(finish.into())=>break,
        }
    }
    assert!(b.video.values().all(|v| v.dep.deadline().is_none()));
    encrypted
}

#[test]
fn bare_fragmented_idr_ends_recovery_without_a_second_pli() {
    let mut dep = Depacketizer::default();
    let now = Instant::now();
    dep.push_at(now, 1, 0, false, SETS);
    dep.push_at(now, 2, 0, true, IDR);
    let (_, initial) = dep.pop_ready().unwrap();
    assert!(is_refresh(&initial));
    dep.request_recovery();
    assert!(dep.take_pli_at(now));
    let mut payload = [9; 1200];
    payload[..2].copy_from_slice(&[0x7c, 0x85]);
    payload[2..5].copy_from_slice(&IDR[1..]);
    dep.push_at(now, 3, 1500, false, &payload);
    payload[1] = 0x45;
    payload[2..5].fill(9);
    dep.push_at(now, 4, 1500, true, &payload);
    let (ts, recovered) = dep.pop_ready().unwrap();
    assert_eq!(ts, 1500);
    assert_eq!(&recovered[..initial.len()], initial);
    assert_eq!(&recovered[initial.len()..], &[9; 2393]);
    assert!(dep.deadline().is_none());
    assert!(!dep.take_pli_at(now + Duration::from_secs(1)));
}

#[test]
fn mixed_browser_offer_negotiates_only_constrained_baseline() {
    check_browser_offer(0x42e01f, true);
    check_browser_offer(0x42e02a, false);
}

fn check_browser_offer(profile: u32, include_baseline: bool) {
    let mut config = Rtc::builder()
        .set_crypto_provider(crypto_provider())
        .clear_codecs()
        .enable_vp8(true);
    if include_baseline {
        config
            .codec_config()
            .add_h264(100.into(), Some(101.into()), true, 0x42001f);
    }
    config
        .codec_config()
        .add_h264(102.into(), Some(103.into()), true, profile);
    let mut browser = config.build(Instant::now());
    let mut change = browser.sdp_api();
    let mid = change.add_media(
        MediaKind::Video,
        Direction::SendRecv,
        Some("cam".into()),
        None,
        None,
    );
    let (offer, pending) = change.apply().unwrap();
    let sdp = offer.to_sdp_string();
    let video = sdp.lines().find(|l| l.starts_with("m=video ")).unwrap();
    let pts = if include_baseline {
        "96 97 100 101 102 103"
    } else {
        "96 97 102 103"
    };
    assert!(video.ends_with(pts), "{video}");
    assert_eq!(sdp.contains("profile-level-id=42001f"), include_baseline);
    assert!(sdp.contains(&format!("profile-level-id={profile:06x}")));
    let mut engine = Engine::new(
        "127.0.0.1:4000".parse().unwrap(),
        Arc::new(MediaBridge::default()),
        None,
    )
    .unwrap();
    let answer = engine.answer(&sdp).unwrap();
    assert!(answer.contains("a=rtpmap:102 H264/90000"), "{answer}");
    assert!(answer.contains("a=fmtp:103 apt=102"));
    assert!(!answer.contains("a=rtpmap:100 ") && !answer.contains("VP8/90000"));
    browser
        .sdp_api()
        .accept_answer(pending, SdpAnswer::from_sdp_string(&answer).unwrap())
        .unwrap();
    let negotiated = browser.media(mid).unwrap().remote_pts();
    assert!(negotiated.contains(&102.into()));
    assert!(!negotiated.contains(&100.into()) && !negotiated.contains(&96.into()));
}

// Measure the two source tones independently of codec delay or phase.
fn amplitude(pcm: &[f32], frequency: f32) -> f32 {
    let phase = |i: usize| i as f32 * std::f32::consts::TAU * frequency / 48000.;
    let (mut x, mut y) = (0., 0.);
    for (i, &sample) in pcm.iter().enumerate() {
        let (sin, cos) = phase(i).sin_cos();
        x += sample * cos;
        y += sample * sin;
    }
    x.hypot(y) * 2. / pcm.len() as f32
}

#[tokio::test]
async fn encrypted_screen_audio_mixes_without_a_speaker_or_mic_dependency() {
    let ip = "127.0.0.1".parse().unwrap();
    let mut ta = Transport::bind(ip).await.unwrap();
    let mut tb = Transport::bind(ip).await.unwrap();
    let ma = Arc::new(MediaBridge::default());
    let mb = Arc::new(MediaBridge::default());
    let mut a = Engine::new(ta.addr, ma.clone(), None).unwrap();
    let mut b = Engine::new(tb.addr, mb.clone(), None).unwrap();
    let offer = a.offer("alice").unwrap();
    assert_eq!(offer.matches("m=audio ").count(), 2);
    let answer = b.answer(&offer).unwrap();
    a.accept(&answer).unwrap();
    let mut ba = Box::new([0; 65536]);
    let mut bb = Box::new([0; 65536]);
    let mut ticker = tokio::time::interval(Duration::from_millis(20));
    let tone = |hz: f32| {
        std::array::from_fn::<_, SAMPLES, _>(|i| {
            (i as f32 * std::f32::consts::TAU * hz / 48000.).sin() * 0.2
        })
    };
    let mic = tone(500.);
    let system = tone(1500.);
    let mut phase = 0;
    let mut stopped_at = 0;
    let mut alice_peak = 0.0_f32;
    a.set_enabled([false, false, true]);
    ma.set_screen_audio_enabled(true);
    timeout(Duration::from_secs(6), async {
        loop {
            let at = a.poll(&mut ta).await.unwrap();
            let bt = b.poll(&mut tb).await.unwrap();
            tokio::select! {
                data=ta.recv(&mut ba)=>{
                    let (proto,src,dst,n)=data.unwrap();
                    a.input(proto,src,dst,&ba[..n]).unwrap()
                }
                data=tb.recv(&mut bb)=>{
                    let (proto,src,dst,n)=data.unwrap();
                    b.input(proto,src,dst,&bb[..n]).unwrap()
                }
                _=sleep_until(at.into())=>a.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
                _=sleep_until(bt.into())=>b.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
                _=ticker.tick()=>{
                    if !a.rtc.is_connected() || !b.rtc.is_connected() {continue}
                    ma.audio.push_mic_pcm_f32(&mic);
                    ma.push_screen_audio_frame(&system);
                    a.tick();
                    b.tick();
                    let mut mixed=[0.;SAMPLES];
                    mb.audio.mix_playback_pcm_f32(&mut mixed);
                    let voice = amplitude(&mixed,500.);
                    let shared = amplitude(&mixed,1500.);
                    // The meter measures the latest decoded block. Device playback
                    // drains queued blocks, so the audible mix can lag that peak.
                    if phase == 1 {
                        for (id, level) in b.remote_levels() {
                            assert_eq!(id, "alice");
                            alice_peak = alice_peak.max(level);
                        }
                    }
                    match phase {
                        0 if shared > 0.08 => {
                            assert!(voice < 0.02);
                            assert_eq!(a.seq[0],1);
                            assert_eq!(b.remote_levels().count(),0);
                            a.set_enabled([true,false,true]);
                            phase = 1;
                        }
                        1 if voice > 0.08 && shared > 0.08 => {
                            assert_eq!(b.audio.len(),2);
                            assert_eq!(b.remote_levels().count(),1);
                            assert!(alice_peak > 0.1, "mic peak during mixed playback: {alice_peak}");
                            a.set_enabled([true,false,false]);
                            stopped_at = a.seq[3];
                            phase = 2;
                        }
                        2 if voice > 0.08 && shared < 0.02 => {
                            assert_eq!(a.seq[3],stopped_at);
                            assert!(ma.screen_audio.load().is_none());
                            break;
                        }
                        _=>{}
                    }
                }
            }
        }
    }).await.unwrap();
}
