use super::*;
use crate::{
    audio::rms,
    synthetic::{pattern, PatternCodec},
};
use hagency_meet_proto::{HostControlCommand, ParticipantRole};
use str0m::net::Protocol;

#[tokio::test]
async fn encrypted_udp_audio_camera_and_screen() {
    udp_loopback(false).await
}

#[tokio::test]
async fn encrypted_loss_requests_pli_and_recovers() {
    udp_loopback(true).await
}

async fn udp_loopback(drop_fragment: bool) {
    let ip = "127.0.0.1".parse().unwrap();
    let mut ta = Transport::bind(ip).await.unwrap();
    let mut tb = Transport::bind(ip).await.unwrap();
    let ma = Arc::new(MediaBridge::new(Some(Arc::new(PatternCodec))));
    let mb = Arc::new(MediaBridge::new(Some(Arc::new(PatternCodec))));
    let mut a = Engine::new(ta.addr, ma.clone(), None).unwrap();
    let mut b = Engine::new(tb.addr, mb.clone(), None).unwrap();
    let offer = a.offer("alice").unwrap();
    assert!(offer.contains("G722/8000"));
    assert!(offer.contains("tcptype active"));
    assert!(!offer.contains("opus/"));
    let answer = b.answer(&offer).unwrap();
    a.accept(&answer).unwrap();
    a.enabled = [true; 3];
    let camera = pattern(120000);
    let mut screen = pattern(240000);
    screen.is_screen_share = true;
    let mut published = false;
    let mut dropped = false;
    let mut pli = false;
    let mut audio = false;
    let mut video = [false; 2];
    let mut encrypted_video = 0;
    let mut encrypted_audio = 0;
    let mut ba = Box::new([0; 65536]);
    let mut bb = Box::new([0; 65536]);
    let mut ticker = interval(Duration::from_millis(20));
    let end = Instant::now() + Duration::from_secs(6);
    while Instant::now() < end {
        let at = a.poll(&mut ta).await.unwrap();
        let bt = b.poll(&mut tb).await.unwrap();
        if !published && a.rtc.is_connected() && b.rtc.is_connected() {
            published = true;
            ma.capture(camera.clone());
            ma.capture(screen.clone());
        }
        tokio::select! {
            _=ma.video_ready.notified()=>a.drain_video(),
            data=ta.recv(&mut ba)=>{
                let (proto,src,dst,n)=data.unwrap();
                a.input(proto,src,dst,&ba[..n]).unwrap()
            }
            data=tb.recv(&mut bb)=>{
                let (proto,src,dst,n)=data.unwrap();
                assert_eq!(proto,Protocol::Udp);
                if n>12 && bb[0]>>6==2 {
                    match bb[1]&127{
                        108=>{
                            assert!(!bb[..n].windows(128).any(|w|w==&camera.y_plane[..128]));
                            encrypted_video+=1;
                            // Simulate losing an encrypted middle fragment of the camera IDR.
                            if drop_fragment && u32::from_be_bytes(bb[4..8].try_into().unwrap())==10800 &&
                               u16::from_be_bytes([bb[2],bb[3]])==3 {
                                dropped=true;
                                continue;
                            }
                        }
                        // Exercise expiry rather than successful RTX repair.
                        109 if drop_fragment && !pli => continue,
                        9=>{assert!(n>172);encrypted_audio+=1}
                        _=>{}
                    }
                }
                b.input(proto,src,dst,&bb[..n]).unwrap()
            }
            _=sleep_until(at.into())=>a.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
            _=sleep_until(bt.into())=>b.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
            _=ticker.tick()=>{
                ma.audio.push_mic_pcm_f32(&std::array::from_fn::<_,960,_>(|i|(i as f32*0.07).sin()*0.5));
                a.tick();b.tick();
                let mut pcm=[0.;960];
                mb.audio.mix_playback_pcm_f32(&mut pcm);
                audio|=rms(&pcm)>0.1;
            }
        }
        if dropped && !pli && ma.take_keyframe_request(false) {
            pli = true;
            ma.capture(camera.clone());
        }
        while let Some(f) = mb.pop_frame() {
            let expected = if f.is_screen_share { &screen } else { &camera };
            assert_eq!(f.pts_us, expected.pts_us);
            assert_eq!(f.y_plane, expected.y_plane);
            assert_eq!(f.peer_id, "alice");
            video[f.is_screen_share as usize] = true;
        }
        if audio && video == [true; 2] {
            break;
        }
    }
    assert!(a.rtc.is_connected() && b.rtc.is_connected());
    assert!(b
        .remote_levels()
        .any(|(peer, level)| peer == "alice" && level > 0.1));
    assert_eq!(dropped, drop_fragment);
    assert_eq!(pli, drop_fragment);
    assert!(
        audio && encrypted_audio > 0,
        "audio={audio} packets={encrypted_audio}"
    );
    assert!(
        video == [true; 2] && encrypted_video >= 10,
        "video={video:?} packets={encrypted_video}"
    );
}

type TestSocket = WebSocketStream<TcpStream>;

async fn read_command(ws: &mut TestSocket) -> Client {
    let msg = ws.next().await.unwrap().unwrap();
    serde_json::from_str(msg.to_text().unwrap()).unwrap()
}

async fn send_event(ws: &mut TestSocket, event: &Server) {
    ws.send(Message::Text(serde_json::to_string(event).unwrap().into()))
        .await
        .unwrap();
}

async fn next_signal(session: &RtcSessionController) -> Server {
    loop {
        if let Some(signal) = session.pop_signal() {
            return signal;
        }
        tokio::task::yield_now().await;
    }
}

async fn admitted_session() -> (RtcSessionController, TestSocket, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let join = JoinMeetingOutcome::Waiting {
        wait_id: "bob".into(),
        wait_ticket: "wait".into(),
        ws_url: format!("ws://{}/api/v1/ws", listener.local_addr().unwrap()),
        meeting_title: "Test".into(),
    };
    let session =
        RtcSessionController::start(join, Arc::new(MediaBridge::default()), None).unwrap();
    let accept = |ticket: &'static str| async {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        assert_eq!(
            read_command(&mut ws).await,
            Client::Auth {
                session_ticket: ticket.into()
            }
        );
        ws
    };
    let mut wait = accept("wait").await;
    send_event(&mut wait, &Server::Pong { ts_ms: 1 }).await;
    send_event(
        &mut wait,
        &Server::WaitingRoomDecision {
            admitted: true,
            session_ticket: Some("admitted".into()),
        },
    )
    .await;
    let mut ws = accept("admitted").await;
    let welcome = serde_json::json!({
        "type":"welcome","self_peer_id":"bob","ice_servers":[],
        "meeting":{
            "meeting_id":"1","meeting_code":"123456782","formatted_code":"123-456-782","title":"Test","host_display_name":"host",
            "status":"live","guest_join_policy":"passcode_direct","locked":false,"guest_screen_share_allowed":true,"has_passcode":false,
            "has_host_passcode":true,
            "join_url":"https://example.test","deep_link_url":"hagency://meet/123456782","participant_count":1
        },
        "participants":[{"peer_id":"bob","display_name":"Bob","role":"guest","audio_muted":true,"video_muted":true,"screen_sharing":false,"hand_raised":false,"speaking_level":0.0}]
    });
    ws.send(Message::Text(welcome.to_string().into()))
        .await
        .unwrap();
    let Client::SdpOffer { sdp } = read_command(&mut ws).await else {
        panic!("expected SDP offer");
    };
    assert!(sdp.contains("a=candidate:"));
    (session, ws, sdp)
}

#[tokio::test]
async fn waiting_room_heartbeat_admission_and_chat() {
    let server = async {
        let (session, mut ws, _) = admitted_session().await;
        for event in [
            Server::ChatBroadcast {
                sender_peer_id: "bob".into(),
                sender_name: "Bob".into(),
                text: "Hello".into(),
                sent_at_ms: 1,
            },
            Server::MeetingEnded {
                reason: "ended".into(),
            },
        ] {
            send_event(&mut ws, &event).await;
        }
        let mut received = Vec::new();
        loop {
            if let Some(e) = session.pop_event() {
                let done = matches!(e, Event::Disconnected { .. });
                received.push(e);
                if done {
                    break;
                }
            } else {
                tokio::task::yield_now().await
            }
        }
        assert!(matches!(
            session.pop_signal(),
            Some(Server::MeetingEnded { .. })
        ));
        assert!(
            matches!(&received[..],[Event::WaitingForHost{..},Event::Connected{..},Event::ParticipantsChanged(_),Event::ChatReceived{text,..},Event::Disconnected{reason}] if text=="Hello" && reason=="ended"),
            "{received:?}"
        );
    };
    timeout(Duration::from_secs(5), server).await.unwrap();
}

#[tokio::test]
async fn screen_takeover_and_recording_signals() {
    let server = async {
        let (session, mut ws, _) = admitted_session().await;
        session.request_screen_share().unwrap();
        assert_eq!(read_command(&mut ws).await, Client::RequestScreenShare);
        let result = Server::ScreenShareRequestResult {
            request_id: "outgoing".into(),
            approved: true,
            reason: None,
        };
        let media = |id: &str, screen_sharing| Server::PeerMediaUpdated {
            peer_id: id.into(),
            audio_muted: true,
            unmute_blocked: false,
            video_muted: false,
            screen_sharing,
            hand_raised: false,
            speaking_level: 0.,
        };
        let request = Server::ScreenShareRequested {
            request_id: "incoming".into(),
            requester_peer_id: "alice".into(),
            requester_name: "Alice".into(),
        };
        for msg in [
            &result,
            &media("alice", false),
            &media("bob", true),
            &request,
        ] {
            send_event(&mut ws, msg).await;
        }
        assert_eq!(next_signal(&session).await, result);
        assert_eq!(next_signal(&session).await, media("bob", true));
        assert_eq!(next_signal(&session).await, request);
        session
            .respond_screen_share_request("incoming".into(), true)
            .unwrap();
        assert_eq!(
            read_command(&mut ws).await,
            Client::RespondScreenShareRequest {
                request_id: "incoming".into(),
                approved: true,
            }
        );
        send_event(&mut ws, &media("bob", false)).await;
        assert_eq!(next_signal(&session).await, media("bob", false));
        let mut sharing = Vec::new();
        while let Some(event) = session.pop_event() {
            if let Event::ParticipantsChanged(peers) = event {
                sharing.push(peers[0].screen_sharing);
            }
        }
        assert_eq!(sharing, [false, true, false]);

        for recording in [true, false] {
            session.set_recording_state(recording).unwrap();
            assert_eq!(
                read_command(&mut ws).await,
                Client::SetRecordingState { recording }
            );
            let update = Server::RecordingStateChanged {
                recording_active: recording,
                by_peer_id: recording.then(|| "bob".into()),
                by_name: recording.then(|| "Bob".into()),
            };
            send_event(&mut ws, &update).await;
            assert_eq!(next_signal(&session).await, update);
        }
    };
    timeout(Duration::from_secs(5), server).await.unwrap();
}

#[tokio::test]
async fn private_claim_result_and_broadcast_role_are_independent() {
    let server = async {
        let (session, mut ws, _) = admitted_session().await;
        assert!(matches!(
            session.pop_event(),
            Some(Event::WaitingForHost { .. })
        ));
        let Some(Event::Connected {
            meeting,
            self_participant,
        }) = session.pop_event()
        else {
            panic!("expected admission");
        };
        assert!(meeting.has_host_passcode && meeting.host_passcode.is_none());
        assert_eq!(self_participant.role, ParticipantRole::Guest);
        assert!(matches!(
            session.pop_event(),
            Some(Event::ParticipantsChanged(_))
        ));

        for (passcode, approved) in [("001234", false), ("886699", true)] {
            session.claim_host(passcode).unwrap();
            assert_eq!(
                read_command(&mut ws).await,
                Client::ClaimHost {
                    host_passcode: passcode.into(),
                }
            );
            let result = Server::HostClaimResult {
                approved,
                host_passcode: approved.then(|| passcode.into()),
                reason: (!approved).then(|| "denied".into()),
            };
            send_event(&mut ws, &result).await;
            assert_eq!(next_signal(&session).await, result);
            assert!(session.pop_event().is_none());
        }

        for role in [
            ParticipantRole::Host,
            ParticipantRole::CoHost,
            ParticipantRole::Member,
        ] {
            let update = Server::PeerRoleUpdated {
                peer_id: "bob".into(),
                role,
            };
            send_event(&mut ws, &update).await;
            assert_eq!(next_signal(&session).await, update);
            assert!(
                matches!(session.pop_event(), Some(Event::ParticipantsChanged(peers))
                if peers[0].peer_id == "bob" && peers[0].role == role)
            );
        }
    };
    timeout(Duration::from_secs(5), server).await.unwrap();
}

#[tokio::test]
async fn personal_agent_updates_and_clears_reach_roster_and_signals() {
    timeout(Duration::from_secs(5), async {
        let (session, mut ws, _) = admitted_session().await;
        while session.pop_event().is_some() {}
        for agents in [vec!["Notes".to_owned(), "翻译".to_owned()], vec![]] {
            let update = Server::PeerAgentsUpdated {
                peer_id: "bob".into(),
                personal_agent_count: agents.len() as u8,
                personal_agents: agents.clone(),
            };
            send_event(&mut ws, &update).await;
            assert_eq!(next_signal(&session).await, update);
            let Some(Event::ParticipantsChanged(peers)) = session.pop_event() else {
                panic!("expected updated roster");
            };
            assert_eq!(peers[0].peer_id, "bob");
            assert_eq!(peers[0].personal_agent_count as usize, agents.len());
            assert_eq!(peers[0].personal_agents, agents);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn local_moderation_updates_roster_and_stops_audio() {
    verify_local_audio_gate(false).await;
}

#[tokio::test]
async fn whisper_and_tail_suppress_srtp_then_start_new_talkspurt() {
    verify_local_audio_gate(true).await;
}

async fn verify_local_audio_gate(whisper: bool) {
    let server = async {
        let (session, mut ws, offer) = admitted_session().await;
        let mut transport = Transport::bind("127.0.0.1".parse().unwrap()).await.unwrap();
        let mut peer = Engine::new(transport.addr, Arc::new(MediaBridge::default()), None).unwrap();
        let sdp = peer.answer(&offer).unwrap();
        send_event(&mut ws, &Server::SdpAnswer { sdp }).await;
        while session.pop_event().is_some() {}

        // Keep supplying microphone samples through mute and unmute. Count
        // encrypted G.722 packets at the other end of the UDP connection.
        let (tx, mut audio) = mpsc::unbounded_channel();
        let feed = std::cell::Cell::new(true);
        let io = &session.ui.media.audio;
        let pump = async {
            let mut buf = Box::new([0; 65536]);
            let mut tick = interval(Duration::from_millis(20));
            loop {
                let deadline = peer.poll(&mut transport).await.unwrap();
                tokio::select! {
                    data = transport.recv(&mut buf) => {
                        let (proto, src, dst, n) = data.unwrap();
                        peer.input(proto, src, dst, &buf[..n]).unwrap();
                        if n > 172 && buf[0] >> 6 == 2 && buf[1] & 127 == 9 {
                            tx.send(buf[1] & 0x80 != 0).unwrap();
                        }
                    }
                    _ = sleep_until(deadline.into()) => peer.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
                    _ = tick.tick() => {
                        if feed.get() { io.push_mic_pcm_f32(&[0.25; 960]); }
                    }
                }
            }
        };
        let moderate = async {
            if whisper {
                // Explicitly enable public speech before testing the local gate.
                let update = Server::PeerMediaUpdated {
                    peer_id: "bob".into(),
                    audio_muted: false,
                    unmute_blocked: false,
                    video_muted: false,
                    screen_sharing: false,
                    hand_raised: false,
                    speaking_level: 0.,
                };
                send_event(&mut ws, &update).await;
                assert_eq!(next_signal(&session).await, update);
                audio.recv().await.unwrap();
                io.set_whisper_mode(true);
                tokio::time::sleep(Duration::from_millis(60)).await;
                while audio.try_recv().is_ok() {}
                assert!(timeout(Duration::from_millis(100), audio.recv())
                    .await
                    .is_err());
                feed.set(false);
                io.set_whisper_mode(false);
                assert!(!io.take_whisper_pcm_16k().is_empty());
                io.push_mic_pcm_f32(&[0.25; 7199]);
                assert!(timeout(Duration::from_millis(100), audio.recv())
                    .await
                    .is_err());
                io.push_mic_pcm_f32(&[0.25; 961]);
                assert!(
                    audio.recv().await.unwrap(),
                    "expected RTP marker after whisper"
                );
                return;
            }
            for (audio_muted, unmute_blocked) in
                [(false, false), (true, true), (true, false), (false, false)]
            {
                let update = Server::PeerMediaUpdated {
                    peer_id: "bob".into(),
                    audio_muted,
                    unmute_blocked,
                    video_muted: false,
                    screen_sharing: false,
                    hand_raised: false,
                    speaking_level: 0.,
                };
                send_event(&mut ws, &update).await;
                assert_eq!(next_signal(&session).await, update);
                let mut snapshot = None;
                while let Some(event) = session.pop_event() {
                    if let Event::ParticipantsChanged(peers) = event {
                        snapshot = Some(peers);
                    }
                }
                let peers = snapshot.unwrap();
                assert_eq!(peers[0].audio_muted, audio_muted);
                assert_eq!(peers[0].unmute_blocked, unmute_blocked);
                if audio_muted {
                    let control = Server::HostControlApplied {
                        by_peer_id: "host".into(),
                        command: HostControlCommand::SetPeerUnmuteAllowed {
                            peer_id: "bob".into(),
                            allow_self_unmute: !unmute_blocked,
                        },
                    };
                    send_event(&mut ws, &control).await;
                    assert_eq!(next_signal(&session).await, control);
                    // Discard any packets in flight before the mute arrived.
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    while audio.try_recv().is_ok() {}
                    assert!(timeout(Duration::from_millis(160), audio.recv())
                        .await
                        .is_err());
                } else {
                    audio.recv().await.unwrap();
                }
            }
        };
        tokio::select! {
            _ = pump => unreachable!(),
            _ = moderate => {}
        }
    };
    timeout(Duration::from_secs(6), server).await.unwrap();
}

/// Passive, ICE-lite SFU advertises only TCP. Exercise the actual active
/// transport, DTLS handshake and SRTP framing without a UDP fallback.
#[tokio::test]
async fn ice_tcp_only_srtp() {
    use str0m::{
        change::SdpOffer,
        net::{Receive, TcpType},
        Output, Rtc,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mut server = Rtc::builder()
        .set_ice_lite(true)
        .set_rtp_mode(true)
        .set_crypto_provider(engine::crypto_provider())
        .clear_codecs()
        .enable_g722(true, false)
        .enable_h264(true)
        .build(Instant::now());
    server.add_local_candidate(
        Candidate::builder()
            .tcp()
            .host(addr)
            .tcptype(TcpType::Passive)
            .build()
            .unwrap(),
    );
    let mut transport = Transport::bind(addr.ip()).await.unwrap();
    let media = Arc::new(MediaBridge::default());
    let mut engine = Engine::new(transport.addr, media.clone(), None).unwrap();
    let offer = SdpOffer::from_sdp_string(&engine.offer("tcp").unwrap()).unwrap();
    let answer = server
        .sdp_api()
        .accept_offer(offer)
        .unwrap()
        .to_sdp_string();
    engine.accept(&answer).unwrap();
    engine.enabled[0] = true;
    let active = async {
        let mut buf = Box::new([0; 65536]);
        let mut tick = interval(Duration::from_millis(20));
        loop {
            let deadline = engine.poll(&mut transport).await.unwrap();
            tokio::select! {
                data=transport.recv(&mut buf)=>{
                    let (proto,src,dst,n)=data.unwrap();
                    assert_eq!(proto,Protocol::Tcp);
                    engine.input(proto,src,dst,&buf[..n]).unwrap();
                }
                _=sleep_until(deadline.into())=>engine.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
                _=tick.tick()=>{
                    media.audio.push_mic_pcm_f32(&[0.25;960]);
                    engine.tick();
                }
            }
        }
    };
    let passive = async {
        let (mut socket, src) = listener.accept().await.unwrap();
        let mut pending = Vec::new();
        loop {
            match server.poll_output().unwrap() {
                Output::Transmit(tx) => {
                    assert_eq!(tx.proto, Protocol::Tcp);
                    socket.write_u16(tx.contents.len() as u16).await.unwrap();
                    socket.write_all(&tx.contents).await.unwrap();
                }
                Output::Timeout(t) => {
                    if pending.len() >= 2 {
                        let len = u16::from_be_bytes([pending[0], pending[1]]) as usize;
                        if pending.len() >= 2 + len {
                            let rx = Receive::new(Protocol::Tcp, src, addr, &pending[2..2 + len])
                                .unwrap();
                            server
                                .handle_input(Input::Receive(Instant::now(), rx))
                                .unwrap();
                            pending.drain(..2 + len);
                            continue;
                        }
                    }
                    tokio::select! {
                        _=sleep_until(t.into())=>server.handle_input(Input::Timeout(Instant::now())).unwrap(),
                        n=socket.read_buf(&mut pending)=>assert!(n.unwrap()>0),
                    }
                }
                Output::Event(str0m::Event::RtpPacket(p)) => {
                    assert_eq!(p.payload.len(), 160);
                    assert_eq!(*p.header.payload_type, 9);
                    return;
                }
                _ => {}
            }
        }
    };
    tokio::select! {
        _=active=>panic!("client closed"),
        _=passive=>{},
        _=tokio::time::sleep(Duration::from_secs(5))=>panic!("ICE TCP handshake timed out")
    }
}

#[tokio::test]
async fn notify_drains_four_per_track_and_decoder_pli_targets_screen_only() {
    timeout(Duration::from_secs(5), video_wakes(false))
        .await
        .unwrap();
}

#[tokio::test]
async fn full_decode_queue_requests_pli_without_a_decoder_or_audio_tick() {
    timeout(Duration::from_secs(5), video_wakes(true))
        .await
        .unwrap();
}

async fn video_wakes(overflow: bool) {
    let ip = "127.0.0.1".parse().unwrap();
    let mut ta = Transport::bind(ip).await.unwrap();
    let mut tb = Transport::bind(ip).await.unwrap();
    let ma = Arc::new(MediaBridge::new(Some(Arc::new(PatternCodec))));
    let mb = Arc::new(MediaBridge::default());
    if overflow {
        for pts_us in 0..64 {
            assert!(mb.receive(crate::media::VideoAccessUnit {
                peer_id: "other".into(),
                is_screen_share: false,
                pts_us,
                annex_b: vec![0, 0, 1, 1]
            }));
        }
    }
    let mut a = Engine::new(ta.addr, ma.clone(), None).unwrap();
    let mut b = Engine::new(tb.addr, mb.clone(), None).unwrap();
    let answer = b.answer(&a.offer("alice").unwrap()).unwrap();
    a.accept(&answer).unwrap();
    a.set_enabled([true; 3]);
    ma.capture(pattern(1000));
    let mut ba = Box::new([0; 65536]);
    let mut bb = Box::new([0; 65536]);
    let mut published = false;
    let mut requested = false;
    loop {
        let at = a.poll(&mut ta).await.unwrap();
        let bt = b.poll(&mut tb).await.unwrap();
        if !published && a.rtc.is_connected() && b.rtc.is_connected() {
            published = true;
            assert!(ma.outgoing[0].is_empty(), "stale pre-connect frame");
            assert!(ma.take_keyframe_request(false));
            assert!(ma.take_keyframe_request(true));
            if overflow {
                ma.capture(pattern(33000));
                ma.video_ready.notified().await;
                a.drain_video();
                continue;
            }
            for t in 1..=5 {
                for screen in [false, true] {
                    let mut frame = pattern(t * 33000);
                    frame.is_screen_share = screen;
                    ma.capture(frame);
                }
            }
            // No audio ticks in this test. One retained permit drives
            // the first batch, re-notification must drive the second.
            for left in [1, 0] {
                ma.video_ready.notified().await;
                a.drain_video();
                assert!(ma.outgoing.iter().all(|q| q.len() == left));
            }
            continue;
        }
        if overflow && published && ma.take_keyframe_request(false) {
            assert!(!ma.take_keyframe_request(true));
            return;
        }
        if requested && ma.take_keyframe_request(true) {
            assert!(!ma.take_keyframe_request(false));
            break;
        }
        if !overflow {
            while let Some(unit) = mb.pop_encoded() {
                if !requested && unit.is_screen_share {
                    requested = true;
                    mb.request_remote_pli(&unit.peer_id, true);
                }
            }
        }
        tokio::select! {
            _ = mb.recovery_ready.notified() => b.drain_recovery(),
            data = ta.recv(&mut ba) => {
                let (proto, src, dst, n) = data.unwrap();
                a.input(proto, src, dst, &ba[..n]).unwrap();
            }
            data = tb.recv(&mut bb) => {
                let (proto, src, dst, n) = data.unwrap();
                b.input(proto, src, dst, &bb[..n]).unwrap();
            }
            _ = sleep_until(at.into()) => a.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
            _ = sleep_until(bt.into()) => b.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
        }
    }
    ma.capture(pattern(999));
    a.set_enabled([true, false, true]);
    ma.capture(pattern(1000));
    a.set_enabled([true, true, true]);
    assert!(ma.outgoing[0].is_empty());
    assert!(ma.take_keyframe_request(false));
}

#[tokio::test]
async fn network_quality_is_latest_only_and_resets_after_disconnect() {
    let monitor = async {
        let (session, mut ws, offer) = admitted_session().await;
        assert_eq!(session.network_quality(), NetworkQualitySnapshot::default());
        assert_eq!(session.estimated_uplink_bps(), None);
        let mut transport = Transport::bind("127.0.0.1".parse().unwrap()).await.unwrap();
        let mut peer = Engine::new(transport.addr, Arc::new(MediaBridge::default()), None).unwrap();
        send_event(
            &mut ws,
            &Server::SdpAnswer {
                sdp: peer.answer(&offer).unwrap(),
            },
        )
        .await;
        let mut buf = Box::new([0; 65536]);
        let mut check = interval(Duration::from_millis(25));
        loop {
            let deadline = peer.poll(&mut transport).await.unwrap();
            tokio::select! {
                data = transport.recv(&mut buf) => {
                    let (proto, src, dst, n) = data.unwrap();
                    peer.input(proto, src, dst, &buf[..n]).unwrap();
                }
                _ = sleep_until(deadline.into()) => peer.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
                _ = check.tick() => {
                    let quality = session.network_quality();
                    if quality.bars != 0 {
                        assert_eq!(quality.transport, "UDP");
                        assert!(quality.rtt_ms.is_some());
                        assert_eq!(session.network_quality(), quality);
                        assert!(session.pop_signal().is_none());
                        break;
                    }
                }
            }
        }
        send_event(
            &mut ws,
            &Server::MeetingEnded {
                reason: "done".into(),
            },
        )
        .await;
        session.closed().await;
        assert_eq!(session.network_quality(), NetworkQualitySnapshot::default());
        assert_eq!(session.estimated_uplink_bps(), None);
    };
    timeout(Duration::from_secs(6), monitor).await.unwrap();
}
