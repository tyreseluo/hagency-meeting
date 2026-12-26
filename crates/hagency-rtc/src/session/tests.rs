use super::*;
use crate::{
    audio::rms,
    synthetic::{pattern, PatternCodec},
};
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
    ma.capture(camera.clone());
    ma.capture(screen.clone());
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
        tokio::select! {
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

async fn admitted_session() -> (RtcSessionController, TestSocket) {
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
            "join_url":"https://example.test","deep_link_url":"hagency://meet/123456782","participant_count":1
        },
        "participants":[{"peer_id":"bob","display_name":"Bob","role":"guest","audio_muted":true,"video_muted":true,"screen_sharing":false,"hand_raised":false,"speaking_level":0.0}]
    });
    ws.send(Message::Text(welcome.to_string().into()))
        .await
        .unwrap();
    assert!(
        matches!(read_command(&mut ws).await, Client::SdpOffer {sdp} if sdp.contains("a=candidate:"))
    );
    (session, ws)
}

#[tokio::test]
async fn waiting_room_heartbeat_admission_and_chat() {
    let server = async {
        let (session, mut ws) = admitted_session().await;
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
        let (session, mut ws) = admitted_session().await;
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
        let next = || async {
            loop {
                if let Some(signal) = session.pop_signal() {
                    return signal;
                }
                tokio::task::yield_now().await;
            }
        };
        assert_eq!(next().await, result);
        assert_eq!(next().await, media("bob", true));
        assert_eq!(next().await, request);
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
        assert_eq!(next().await, media("bob", false));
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
            assert_eq!(next().await, update);
        }
    };
    timeout(Duration::from_secs(5), server).await.unwrap();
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
