//! Exercise browser-sized RTP directly, bypassing the native 1140-byte packetizer.
use super::*;
use tokio::time::{sleep_until, timeout};

// Parameter set 0, picture set 0 referencing it, and slices using picture set 0.
const SETS: &[u8] = &[
    0x78, 0, 6, 0x67, 0x42, 0xe0, 0x2a, 0xda, 0x79, 0, 4, 0x68, 0xce, 0x3c, 0x80,
];
const ANNEX_SETS: &[u8] = &[
    0, 0, 0, 1, 0x67, 0x42, 0xe0, 0x2a, 0xda, 0x79, 0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80,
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
    timeout(Duration::from_secs(5), browser_loopback())
        .await
        .unwrap();
}

async fn browser_loopback() {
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
        "profile-level-id=42e02a",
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
    let mut published = false;
    let mut received = [0u8; 2];
    let mut encrypted = 0;
    let mut finish = Instant::now() + Duration::from_secs(6);
    loop {
        let at = a.poll(&mut ta).await.unwrap();
        let bt = b.poll(&mut tb).await.unwrap();
        if !published && a.rtc.is_connected() && b.rtc.is_connected() {
            published = true;
            for track in 1..=2 {
                ma.take_keyframe_request(track == 2);
                send_idr(&mut a, track, 0);
                send_idr(&mut a, track, 1);
            }
            continue;
        }
        while let Some(unit) = mb.pop_encoded() {
            let i = unit.is_screen_share as usize;
            let frame = received[i];
            // Ordinary bare IDRs stay byte-for-byte bare. Only a decoder
            // awaiting recovery may receive cached parameter sets.
            let mut expected = if frame == 0 {
                ANNEX_SETS.to_vec()
            } else {
                Vec::new()
            };
            expected.extend([0, 0, 0, 1]);
            expected.extend_from_slice(IDR);
            expected.extend([109 + i as u8 + frame; 2393]);
            assert_eq!(unit.peer_id, "alice");
            assert_eq!(unit.annex_b, expected);
            received[i] += 1;
            if received == [2, 2] {
                finish = Instant::now() + Duration::from_millis(100);
            }
        }
        if published {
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
                if n>1200 && bb[1]&127 == 108 {
                    assert!(!bb[..n].windows(64).any(|w| (109..=111).contains(&w[0]) && w == [w[0];64]));
                    encrypted+=1;
                }
                b.input(proto,src,dst,&bb[..n]).unwrap();
            }
            _=sleep_until(at.into())=>a.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
            _=sleep_until(bt.into())=>b.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
            _=sleep_until(finish.into())=>break,
        }
    }
    assert_eq!(received, [2, 2]);
    assert_eq!(encrypted, 8);
    assert!(b.video.values().all(|v| v.dep.deadline().is_none()));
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
    let mut config = Rtc::builder()
        .set_crypto_provider(crypto_provider())
        .clear_codecs()
        .enable_vp8(true);
    config
        .codec_config()
        .add_h264(100.into(), Some(101.into()), true, 0x42001f);
    config
        .codec_config()
        .add_h264(102.into(), Some(103.into()), true, 0x42e01f);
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
    assert!(video.ends_with("96 97 100 101 102 103"), "{video}");
    assert!(sdp.contains("profile-level-id=42001f") && sdp.contains("profile-level-id=42e01f"));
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
