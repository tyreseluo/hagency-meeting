//! Exercise browser-sized RTP directly, bypassing the native 1140-byte packetizer.
use super::*;
use tokio::time::{sleep_until, timeout};

struct Opus;
impl ExternalOpusCodec for Opus {
    fn encode(&mut self, _: &[f32; SAMPLES], _: &mut [u8; MAX_PACKET]) -> Option<usize> {
        None
    }
    fn decode(&mut self, _: &[u8], _: &mut [f32; SAMPLES]) -> bool {
        false
    }
}

fn send_idr(sender: &mut Engine, track: usize, pt: u8, frame: u8) {
    let mid = sender.local[track].unwrap();
    assert!(sender
        .rtc
        .media(mid)
        .unwrap()
        .remote_pts()
        .contains(&pt.into()));
    let ts = 90_000 + u32::from(frame) * 1500;
    if frame == 0 {
        let profile = if pt == 108 { 0xe0 } else { 0 };
        let sets = [0x78, 0, 4, 0x67, 0x42, profile, 0x1f, 0, 2, 0x68, pt];
        sender.write(track, mid, pt.into(), ts, false, &sets[..]);
    }
    for (header, value) in [(0x85, pt + frame), (0x45, pt + frame + 2)] {
        let mut fu = [value; 1200];
        fu[..2].copy_from_slice(&[0x7c, header]);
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
        "112 opus/48000",
        "108 H264/90000",
        "109 rtx/90000",
        "110 H264/90000",
        "111 rtx/90000",
        "profile-level-id=42e01f",
        "profile-level-id=42001f",
        "transport-cc",
    ] {
        assert!(offer.contains(field), "missing {field} in {offer}");
    }
    let answer = b.answer(&offer).unwrap();
    a.accept(&answer).unwrap();
    let mut ba = Box::new([0; 65536]);
    let mut bb = Box::new([0; 65536]);
    let mut published = false;
    let mut received = [0u8; 2];
    let mut encrypted = [0u8; 2];
    let mut finish = Instant::now() + Duration::from_secs(6);
    loop {
        let at = a.poll(&mut ta).await.unwrap();
        let bt = b.poll(&mut tb).await.unwrap();
        if !published && a.rtc.is_connected() && b.rtc.is_connected() {
            published = true;
            for (track, pt) in [(1, 108), (2, 110)] {
                ma.take_keyframe_request(track == 2);
                send_idr(&mut a, track, pt, 0);
                send_idr(&mut a, track, pt, 1);
            }
            continue;
        }
        while let Some(unit) = mb.pop_encoded() {
            let i = unit.is_screen_share as usize;
            let frame = received[i];
            let (pt, profile) = if i == 0 { (108, 0xe0) } else { (110, 0) };
            let mut expected = vec![
                0, 0, 0, 1, 0x67, 0x42, profile, 0x1f, 0, 0, 0, 1, 0x68, pt, 0, 0, 0, 1, 0x65,
            ];
            expected.extend([pt + frame; 1198]);
            expected.extend([pt + frame + 2; 1198]);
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
                if n>1200 && matches!(bb[1]&127,108|110) {
                    let pt=bb[1]&127;
                    assert!(!bb[..n].windows(64).any(|w|w==[pt;64]));
                    encrypted[((pt-108)/2) as usize]+=1;
                }
                b.input(proto,src,dst,&bb[..n]).unwrap();
            }
            _=sleep_until(at.into())=>a.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
            _=sleep_until(bt.into())=>b.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
            _=sleep_until(finish.into())=>break,
        }
    }
    assert_eq!(received, [2, 2]);
    assert_eq!(encrypted, [4, 4]);
    assert!(b.video.values().all(|v| v.dep.deadline().is_none()));
}

#[test]
fn bare_fragmented_idr_ends_recovery_without_a_second_pli() {
    let mut dep = Depacketizer::default();
    let now = Instant::now();
    dep.push_at(
        now,
        1,
        0,
        false,
        &[0x78, 0, 4, 0x67, 0x42, 0, 0x1f, 0, 2, 0x68, 5],
    );
    dep.push_at(now, 2, 0, true, &[0x65, 1]);
    let (_, initial) = dep.pop_ready().unwrap();
    dep.request_recovery();
    assert!(dep.take_pli_at(now));
    let mut payload = [9; 1200];
    payload[..2].copy_from_slice(&[0x7c, 0x85]);
    dep.push_at(now, 3, 1500, false, &payload);
    payload[1] = 0x45;
    dep.push_at(now, 4, 1500, true, &payload);
    let (ts, recovered) = dep.pop_ready().unwrap();
    assert_eq!(ts, 1500);
    assert_eq!(
        &recovered[..initial.len() - 1],
        &initial[..initial.len() - 1]
    );
    assert_eq!(&recovered[initial.len() - 1..], &[9; 2396]);
    assert!(dep.deadline().is_none());
    assert!(!dep.take_pli_at(now + Duration::from_secs(1)));
}
