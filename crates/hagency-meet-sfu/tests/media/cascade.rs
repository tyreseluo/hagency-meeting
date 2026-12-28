use super::*;
use hagency_meet_sfu::{
    CascadeControlEvent as Control, CascadeReceivers, CascadeRtpPacket, CodecKind, KeyframeDemand,
    RtpHeaderMeta,
};

async fn link(from: &SfuEngine, tx: &mut CascadeReceivers, to: &SfuEngine, ep: &Endpoint) {
    let mut published = Vec::new();
    while let Ok(event) = tx.control.try_recv() {
        let Control::LocalTrackPublished {
            ref meeting_code,
            ref peer_id,
            ref track_id,
            kind,
            is_screen_audio,
            codec,
        } = event
        else {
            panic!("{event:?}")
        };
        assert_eq!(peer_id, ep.id);
        assert_eq!(meeting_code, "meeting");
        to.upsert_remote_track_with_source(
            meeting_code,
            peer_id,
            track_id,
            kind,
            codec,
            is_screen_audio,
        )
        .await
        .unwrap();
        published.push(event);
    }
    assert_eq!(published.len(), 3);
    for _ in 0..2 {
        from.set_room_cascade_active("meeting", true).await.unwrap();
        for _ in 0..3 {
            assert!(published.contains(&tx.control.try_recv().unwrap()));
        }
        assert!(tx.control.is_empty());
    }
}

fn send_media(ep: &mut Endpoint, tag: u8) {
    ep.send(ep.audio, Codec::Opus, 1, 960, &[0xf8, 0xff, tag]);
    for (mid, stream) in [(ep.video, 1), (ep.screen.unwrap(), 2)] {
        ep.send_packet(mid, Codec::H264, 1, 3000, &[0x67, 0x42, 0xe0, 0x1f], false);
        ep.send_packet(mid, Codec::H264, 2, 3000, &[0x68, 0xce, 0x06, 0xe2], false);
        ep.send(mid, Codec::H264, 3, 3000, &[0x65, tag, stream]);
    }
}

async fn relay(tx: &mut CascadeReceivers, to: &SfuEngine, ep: &Endpoint) -> CascadeRtpPacket {
    let voice = tx.audio.try_recv().unwrap();
    assert_eq!(voice.kind, Kind::Audio);
    assert_eq!(voice.codec, CodecKind::Opus);
    assert_eq!(voice.peer_id, ep.id);
    assert_eq!(voice.track_id, ep.audio.to_string());
    to.inject_remote_rtp(voice.clone()).await.unwrap();
    for _ in 0..6 {
        let packet = tx.video.try_recv().unwrap();
        assert_eq!(packet.peer_id, ep.id);
        assert_eq!(packet.codec, CodecKind::H264);
        assert_eq!(packet.header.marker, packet.header.seq_no == 3);
        let mid = match packet.kind {
            Kind::Camera => ep.video,
            Kind::ScreenShare => ep.screen.unwrap(),
            Kind::Audio => panic!(),
        };
        assert_eq!(packet.track_id, mid.to_string());
        to.inject_remote_rtp(packet).await.unwrap();
    }
    voice
}

fn verify(ep: &Endpoint, peer: &str, tag: u8) -> Mid {
    assert_eq!(ep.received.len(), 7);
    assert!(ep
        .received
        .contains(&(Codec::Opus, 960, vec![0xf8, 0xff, tag])));
    let section = |stream: &str| {
        video_sections(&ep.last_offer)
            .into_iter()
            .find(|s| s.contains(&format!("a=msid:{stream} ")))
            .unwrap()
    };
    let camera = section(peer);
    let screen = section(&format!("{peer}-screen"));
    assert!(screen.contains("a=content:slides"));
    assert!(!camera.contains("a=content:slides"));
    for (mid, stream) in [(last_mid(camera), 1), (last_mid(screen), 2)] {
        let bytes: Vec<_> = ep
            .received
            .iter()
            .zip(&ep.received_headers)
            .filter(|(_, h)| h.0 == mid)
            .map(|(p, _)| p.2.clone())
            .collect();
        assert_eq!(
            bytes,
            [
                vec![0x67, 0x42, 0xe0, 0x1f],
                vec![0x68, 0xce, 0x06, 0xe2],
                vec![0x65, tag, stream]
            ]
        );
    }
    last_mid(camera)
}

#[tokio::test]
async fn regional_sfus_exchange_encrypted_audio_camera_slides_and_feedback_once() {
    let east = bind().await;
    let west = bind().await;
    let mut er = east.take_cascade_receivers().unwrap();
    let mut wr = west.take_cascade_receivers().unwrap();
    assert!(east.clone().take_cascade_receivers().is_none());
    assert_eq!(
        (
            er.control.max_capacity(),
            er.audio.max_capacity(),
            er.video.max_capacity()
        ),
        (2048, 2048, 4096)
    );
    let mut alice = Endpoint::with_rtc(&east, "alice", true, client(), true).await;
    let mut bob = Endpoint::with_rtc(&west, "bob", true, client(), true).await;
    link(&east, &mut er, &west, &alice).await;
    link(&west, &mut wr, &east, &bob).await;
    drive(&mut alice, &mut bob, |a, b| a.offers == 3 && b.offers == 3).await;
    for rx in [&mut er, &mut wr] {
        for _ in 0..2 {
            assert!(matches!(
                rx.control.try_recv().unwrap(),
                Control::RemoteKeyframeNeeded {
                    demand: KeyframeDemand::Pli,
                    ..
                }
            ));
        }
        assert!(rx.control.is_empty());
    }
    send_media(&mut alice, 41);
    send_media(&mut bob, 42);
    drive(&mut alice, &mut bob, |a, b| {
        a.plis > 0
            && b.plis > 0
            && er.audio.len() == 1
            && wr.audio.len() == 1
            && er.video.len() == 6
            && wr.video.len() == 6
    })
    .await;
    let a_voice = relay(&mut er, &west, &alice).await;
    let b_voice = relay(&mut wr, &east, &bob).await;
    drive(&mut alice, &mut bob, |a, b| {
        a.received.len() >= 7 && b.received.len() >= 7
    })
    .await;
    verify(&alice, "bob", 42);
    let camera = verify(&bob, "alice", 41);
    for rx in [&er, &wr] {
        assert!(rx.audio.is_empty() && rx.video.is_empty() && rx.control.is_empty());
    }

    for (kind, expected) in [
        (KeyframeRequestKind::Pli, KeyframeDemand::Pli),
        (KeyframeRequestKind::Fir, KeyframeDemand::Fir),
    ] {
        bob.rtc
            .direct_api()
            .stream_rx_by_mid(camera, None)
            .unwrap()
            .request_keyframe(kind);
        drive(&mut alice, &mut bob, |_, _| !wr.control.is_empty()).await;
        let Control::RemoteKeyframeNeeded {
            meeting_code,
            peer_id,
            track_id,
            demand,
        } = wr.control.try_recv().unwrap()
        else {
            panic!()
        };
        assert_eq!(peer_id, "alice");
        assert_eq!(track_id, alice.video.to_string());
        assert_eq!(demand, expected);
        let before = (alice.plis, alice.firs);
        east.request_local_keyframe(&meeting_code, &peer_id, &track_id, demand)
            .await
            .unwrap();
        drive(&mut alice, &mut bob, |a, _| {
            if demand == KeyframeDemand::Pli {
                a.plis > before.0
            } else {
                a.firs > before.1
            }
        })
        .await;
    }

    west.remove_remote_peer("meeting", "alice").await.unwrap();
    east.clear_all_remote_cascades().await.unwrap();
    drive(&mut alice, &mut bob, |a, b| a.offers == 4 && b.offers == 4).await;
    for ep in [&alice, &bob] {
        assert!(ep.last_offer.matches("a=inactive").count() >= 3);
    }
    assert!(west.inject_remote_rtp(a_voice).await.is_err());
    assert!(east.inject_remote_rtp(b_voice).await.is_err());
    assert!(er.control.is_empty() && wr.control.is_empty());
    let mut tap = east.subscribe_audio();
    alice.send(alice.audio, Codec::Opus, 2, 1920, &[0xf8, 0xff, 43]);
    drive(&mut alice, &mut bob, |_, _| !tap.is_empty()).await;
    assert_eq!(tap.try_recv().unwrap().peer_id, "alice");
    assert!(er.audio.is_empty());
    east.leave("alice").await.unwrap();
    for _ in 0..3 {
        assert!(
            matches!(er.control.try_recv().unwrap(),Control::LocalTrackUnpublished { peer_id,.. } if peer_id=="alice")
        );
    }
}

fn remote(code: &str) -> CascadeRtpPacket {
    CascadeRtpPacket {
        meeting_code: code.into(),
        peer_id: "remote".into(),
        track_id: "cam".into(),
        kind: Kind::Camera,
        codec: CodecKind::H264,
        header: RtpHeaderMeta {
            ssrc: 12,
            seq_no: 1,
            ..Default::default()
        },
        payload: Arc::from([0x67, 0x42, 0xe0, 0x1f]),
    }
}

#[tokio::test]
async fn remote_only_rooms_validate_track_identity_and_clear_across_shards() {
    let engine = bind().await;
    let mut rx = engine.take_cascade_receivers().unwrap();
    for code in ["alpha", "beta", "gamma"] {
        if code == "alpha" {
            engine.set_room_cascade_active(code, true).await.unwrap();
        }
        for _ in 0..2 {
            engine
                .upsert_remote_track(code, "remote", "cam", Kind::Camera, CodecKind::H264)
                .await
                .unwrap();
        }
        let _local = engine.join(code, "local").await.unwrap();
        assert!(engine.join(code, "remote").await.is_err());
        assert!(engine
            .upsert_remote_track(code, "local", "cam", Kind::Camera, CodecKind::H264)
            .await
            .is_err());
        engine.leave("local").await.unwrap();
        engine.inject_remote_rtp(remote(code)).await.unwrap();
    }
    assert!(rx.control.is_empty() && rx.video.is_empty());
    assert!(engine.inject_remote_rtp(remote("other")).await.is_err());
    assert!(engine
        .request_local_keyframe("alpha", "remote", "cam", KeyframeDemand::Pli)
        .await
        .is_err());
    assert!(engine
        .upsert_remote_track(
            "alpha",
            "remote",
            "12345678901234567",
            Kind::Camera,
            CodecKind::H264
        )
        .await
        .is_err());
    assert!(engine
        .upsert_remote_track("alpha", "remote", "cam", Kind::Audio, CodecKind::H264)
        .await
        .is_err());
    let mut bad = remote("alpha");
    bad.header.seq_no = 2;
    bad.payload = Arc::from([0x67]);
    engine.inject_remote_rtp(bad).await.unwrap();
    assert!(
        matches!(rx.control.try_recv().unwrap(),Control::RemoteKeyframeNeeded {peer_id,demand:KeyframeDemand::Pli,..} if peer_id=="remote")
    );
    engine
        .upsert_remote_track("alpha", "remote", "cam", Kind::Camera, CodecKind::Vp8)
        .await
        .unwrap();
    assert!(engine.inject_remote_rtp(remote("alpha")).await.is_err());
    engine
        .remove_remote_track("beta", "remote", "cam")
        .await
        .unwrap();
    assert!(engine.inject_remote_rtp(remote("beta")).await.is_err());
    engine.clear_all_remote_cascades().await.unwrap();
    for code in ["alpha", "beta", "gamma"] {
        assert!(engine.inject_remote_rtp(remote(code)).await.is_err());
        let _local = engine.join(code, "remote").await.unwrap();
        engine.leave("remote").await.unwrap();
    }
    assert!(rx.control.is_empty());
}

#[tokio::test]
async fn remote_sps_policy_and_subscription_apply_before_local_fanout() {
    let engine = bind().await;
    let mut rx = engine.take_cascade_receivers().unwrap();
    engine
        .upsert_remote_track("meeting", "remote", "cam", Kind::Camera, CodecKind::H264)
        .await
        .unwrap();
    let mut viewer =
        Endpoint::with_rtc(&engine, "viewer", false, symmetric_receiver(None), false).await;
    let mut browser = Endpoint::new(&engine, "browser", false).await;
    drive(&mut viewer, &mut browser, |v, b| {
        v.offers == 1 && b.offers == 1
    })
    .await;
    let mut packet = remote("meeting");
    for (seq, level) in [(1, 0x33), (2, 0x1f)] {
        packet.header.seq_no = seq;
        packet.header.rtp_timestamp = seq as u32 * 3000;
        packet.header.marker = true;
        packet.payload = Arc::from([0x67, 0x42, 0xe0, level]);
        engine.inject_remote_rtp(packet.clone()).await.unwrap();
    }
    drive(&mut viewer, &mut browser, |v, b| {
        !v.received.is_empty() && b.received.len() >= 2
    })
    .await;
    assert_eq!(
        viewer.received,
        [(Codec::H264, 6000, packet.payload.to_vec())]
    );
    assert_eq!(browser.received[0].2, [0x67, 0x42, 0xe0, 0x33]);
    engine
        .set_subscription("viewer", "remote", Kind::Camera, Layer::High, false)
        .await
        .unwrap();
    packet.header.seq_no = 3;
    packet.payload = Arc::from([0x65, 3]);
    engine.inject_remote_rtp(packet.clone()).await.unwrap();
    drive(&mut viewer, &mut browser, |_, b| b.received.len() >= 3).await;
    engine
        .set_subscription("viewer", "remote", Kind::Camera, Layer::High, true)
        .await
        .unwrap();
    packet.header.seq_no = 4;
    packet.payload = Arc::from([0x65, 4]);
    engine.inject_remote_rtp(packet).await.unwrap();
    drive(&mut viewer, &mut browser, |v, b| {
        v.received.len() >= 2 && b.received.len() >= 4
    })
    .await;
    assert_eq!(viewer.received[1].2, [0x65, 4]);
    engine
        .remove_remote_track("meeting", "remote", "cam")
        .await
        .unwrap();
    drive(&mut viewer, &mut browser, |v, b| {
        v.offers == 2 && b.offers == 2
    })
    .await;
    assert!(viewer.last_offer.contains("a=inactive"));
    while let Ok(msg) = rx.control.try_recv() {
        assert!(matches!(msg, Control::RemoteKeyframeNeeded { .. }));
    }
}

#[tokio::test]
async fn cascade_exports_highest_rid_and_announces_codec_switches() {
    let engine = bind().await;
    let mut rx = engine.take_cascade_receivers().unwrap();
    engine
        .set_room_cascade_active("meeting", true)
        .await
        .unwrap();
    let mut a = Endpoint::new(&engine, "alice", true).await;
    let mut b = Endpoint::new(&engine, "bob", false).await;
    drive(&mut a, &mut b, |_, b| b.offers == 2).await;
    let (screen, pt) = add_simulcast_screen(&mut a, &mut b).await;
    for _ in 0..3 {
        assert!(matches!(
            rx.control.try_recv().unwrap(),
            Control::LocalTrackPublished { .. }
        ));
    }
    engine
        .set_subscription("bob", "alice", Kind::ScreenShare, Layer::Low, true)
        .await
        .unwrap();
    for rid in ["q", "h", "f"] {
        a.rtc
            .direct_api()
            .stream_tx_by_mid(screen, Some(rid.into()))
            .unwrap()
            .write_rtp(
                RtpWrite::new(
                    pt,
                    1.into(),
                    3000,
                    Instant::now(),
                    vec![0x67, 0x42, 0xe0, 0x1f, rid.as_bytes()[0]],
                )
                .marker(true),
            );
    }
    drive(&mut a, &mut b, |_, b| {
        !b.received.is_empty() && !rx.video.is_empty()
    })
    .await;
    let tapped = rx.video.try_recv().unwrap();
    assert_eq!(tapped.kind, Kind::ScreenShare);
    assert_eq!(tapped.payload[4], b'f');
    assert_eq!(b.received[0].2[4], b'q');
    a.send(a.audio, Codec::G722, 1, 160, &[42; 160]);
    drive(&mut a, &mut b, |_, b| {
        b.received.iter().any(|p| p.0 == Codec::G722)
    })
    .await;
    assert!(
        matches!(rx.control.try_recv().unwrap(),Control::LocalTrackUnpublished{track_id,..} if track_id==a.audio.to_string())
    );
    assert!(
        matches!(rx.control.try_recv().unwrap(),Control::LocalTrackPublished{track_id,codec:CodecKind::G722,..} if track_id==a.audio.to_string())
    );
    assert_eq!(rx.audio.try_recv().unwrap().codec, CodecKind::G722);
    assert!(rx.video.is_empty());
}

async fn change_share(ep: &mut Endpoint, stop: Option<Mid>) -> Mid {
    let mut change = ep.rtc.sdp_api();
    let audio = if let Some(system) = stop {
        change.stop_media(ep.screen.unwrap());
        // Leave the audio transceiver sending to simulate a delayed capture stop.
        system
    } else {
        change.add_media(
            MediaKind::Audio,
            Direction::SendOnly,
            Some(format!("{}-screen", ep.id)),
            Some("system".into()),
            None,
        )
    };
    let (offer, pending) = change.apply().unwrap();
    ep.room
        .handle_signal(
            ep.id,
            Client::SdpOffer {
                sdp: offer.to_sdp_string(),
            },
        )
        .await
        .unwrap();
    let Server::SdpAnswer { sdp } = ep.signals.recv().await.unwrap() else {
        panic!()
    };
    ep.rtc
        .sdp_api()
        .accept_answer(pending, SdpAnswer::from_sdp_string(&sdp).unwrap())
        .unwrap();
    audio
}

fn verify_share_audio(ep: &Endpoint) -> Mid {
    let find = |kind: &str, stream: &str| {
        last_mid(
            ep.last_offer
                .split("\nm=")
                .find(|s| s.starts_with(kind) && s.contains(&format!("a=msid:{stream} ")))
                .unwrap(),
        )
    };
    let mic = find("audio ", "alice");
    let system = find("audio ", "alice-screen");
    let slides = find("video ", "alice-screen");
    assert_ne!(mic, system);
    for (mid, codec, bytes) in [
        (mic, Codec::Opus, &[0xf8, 0xff, 1][..]),
        (system, Codec::Opus, &[0xf8, 0xff, 2]),
        (slides, Codec::H264, &[0x65, 3]),
    ] {
        assert!(ep
            .received_headers
            .iter()
            .zip(&ep.received)
            .any(|(h, p)| h.0 == mid && p.0 == codec && p.2 == bytes));
    }
    mic
}

#[tokio::test]
async fn encrypted_screen_audio_local_and_cascaded_stops_without_interrupting_mic() {
    let east = bind().await;
    let west = bind().await;
    let mut tx = east.take_cascade_receivers().unwrap();
    let mut tap = east.subscribe_audio();
    east.set_room_cascade_active("meeting", true).await.unwrap();
    let mut alice = Endpoint::with_rtc(&east, "alice", true, client(), true).await;
    let system = change_share(&mut alice, None).await;
    let mut local = Endpoint::new(&east, "local", false).await;
    drive(&mut alice, &mut local, |a, b| {
        a.rtc.is_connected() && b.offers == 4
    })
    .await;
    let mut published = 0;
    while let Ok(Control::LocalTrackPublished {
        meeting_code,
        peer_id,
        track_id,
        kind,
        codec,
        is_screen_audio,
    }) = tx.control.try_recv()
    {
        assert_eq!(is_screen_audio, track_id == system.to_string());
        west.upsert_remote_track_with_source(
            &meeting_code,
            &peer_id,
            &track_id,
            kind,
            codec,
            is_screen_audio,
        )
        .await
        .unwrap();
        published += 1;
    }
    assert_eq!(published, 4);
    let mut remote = Endpoint::new(&west, "remote", false).await;
    drive(&mut alice, &mut remote, |_, b| b.offers == 4).await;
    alice.send(alice.audio, Codec::Opus, 1, 960, &[0xf8, 0xff, 1]);
    alice.send(system, Codec::Opus, 1, 960, &[0xf8, 0xff, 2]);
    alice.send(alice.screen.unwrap(), Codec::H264, 1, 3000, &[0x65, 3]);
    drive(&mut alice, &mut local, |_, b| b.received.len() == 3).await;
    assert_eq!(&*tap.try_recv().unwrap().payload_bytes, &[0xf8, 0xff, 1]);
    assert!(tap.is_empty());
    for lane in [&mut tx.audio, &mut tx.video] {
        while let Ok(packet) = lane.try_recv() {
            west.inject_remote_rtp(packet).await.unwrap();
        }
    }
    drive(&mut alice, &mut remote, |_, b| b.received.len() == 3).await;
    let local_mic = verify_share_audio(&local);
    let remote_mic = verify_share_audio(&remote);

    // Muting the presentation must leave voice subscribed on its original MID.
    east.set_subscription("local", "alice", Kind::ScreenShare, Layer::High, false)
        .await
        .unwrap();
    alice.send(system, Codec::Opus, 2, 1920, &[0xf8, 0xff, 4]);
    alice.send(alice.audio, Codec::Opus, 2, 1920, &[0xf8, 0xff, 5]);
    drive(&mut alice, &mut local, |_, b| {
        b.received.len() >= 4 && tx.audio.len() == 2
    })
    .await;
    assert_eq!(local.received[3].2, [0xf8, 0xff, 5]);
    while let Ok(p) = tx.audio.try_recv() {
        west.inject_remote_rtp(p).await.unwrap();
    }
    drive(&mut alice, &mut remote, |_, b| b.received.len() == 5).await;
    change_share(&mut alice, Some(system)).await;
    let mut retired = Vec::new();
    while let Ok(Control::LocalTrackUnpublished {
        meeting_code,
        peer_id,
        track_id,
    }) = tx.control.try_recv()
    {
        west.remove_remote_track(&meeting_code, &peer_id, &track_id)
            .await
            .unwrap();
        retired.push(track_id);
    }
    assert_eq!(retired.len(), 2);
    assert!(retired.contains(&system.to_string()));
    assert!(retired.contains(&alice.screen.unwrap().to_string()));
    drive(&mut local, &mut remote, |l, r| {
        [l, r].into_iter().all(|ep| {
            ep.offers > 4
                && ep
                    .last_offer
                    .split("\nm=")
                    .filter(|s| s.contains("a=msid:alice-screen ") && s.contains("a=inactive"))
                    .count()
                    == 2
        })
    })
    .await;
    alice.send(system, Codec::Opus, 3, 2880, &[0xf8, 0xff, 7]);
    alice.send(alice.audio, Codec::Opus, 3, 2880, &[0xf8, 0xff, 6]);
    drive(&mut alice, &mut local, |_, b| b.received.len() >= 5).await;
    west.inject_remote_rtp(tx.audio.try_recv().unwrap())
        .await
        .unwrap();
    drive(&mut alice, &mut remote, |_, b| b.received.len() >= 6).await;
    for (ep, mid) in [(&local, local_mic), (&remote, remote_mic)] {
        let mic: Vec<_> = ep
            .received_headers
            .iter()
            .zip(&ep.received)
            .filter(|(h, _)| h.0 == mid)
            .map(|(_, p)| p.2[2])
            .collect();
        assert_eq!(mic, [1, 5, 6]);
        assert_eq!(ep.received.last().unwrap().2, [0xf8, 0xff, 6]);
    }
    assert_eq!(local.received.len(), 5);
    assert!(tx.audio.is_empty());
}
