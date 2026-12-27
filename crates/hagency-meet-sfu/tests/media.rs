use hagency_meet_proto::{
    ClientSignalMsg as Client, MediaTrackKind as Kind, ServerSignalMsg as Server,
    VideoQualityLayer as Layer,
};
use hagency_meet_sfu::{Codec, SfuConfig, SfuEngine, SfuRoom};
use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};
use str0m::{
    change::{SdpAnswer, SdpOffer},
    media::{Direction, KeyframeRequestKind, MediaKind, Mid},
    net::{Protocol, Receive, TcpType},
    rtp::RtpWrite,
    Candidate, Event, Input, Output, Rtc,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    sync::mpsc,
    time::{sleep_until, timeout},
};

async fn bind() -> SfuEngine {
    SfuEngine::bind(SfuConfig {
        udp_mux_port: 0,
        ice_tcp_port: 0,
        stun_turn_port: 0,
        ..Default::default()
    })
    .await
    .unwrap()
}

fn client() -> Rtc {
    client_with_audio(true, false)
}
fn client_with_audio(opus: bool, red: bool) -> Rtc {
    let mut b = Rtc::builder()
        .set_crypto_provider(Arc::new(rind_str0m::default_provider()))
        .set_rtp_mode(true)
        .clear_codecs()
        .enable_opus(opus, red)
        .enable_g722(true, false)
        .enable_pcma(true, false)
        .enable_pcmu(true, false);
    b.codec_config()
        .add_h264(102.into(), Some(103.into()), true, 0x42e01f);
    b.enable_vp8(true).build(Instant::now())
}

struct Endpoint {
    rtc: Rtc,
    id: &'static str,
    room: SfuRoom,
    signals: mpsc::Receiver<Server>,
    socket: UdpSocket,
    ice_local: SocketAddr,
    audio: Mid,
    video: Mid,
    screen: Option<Mid>,
    received_headers: Vec<(Mid, bool)>,
    initial_offer: String,
    received: Vec<(Codec, u32, Vec<u8>)>,
    sequences: Vec<u16>,
    reject_next_camera: bool,
    plis: usize,
    firs: usize,
    offers: usize,
    answer_sdp: String,
    last_offer: String,
    deadline: Instant,
    drop_h264: Option<u16>,
    held_video: Option<Vec<(SocketAddr, Vec<u8>)>>,
    preferred_audio: Option<String>,
}
impl Endpoint {
    async fn new(engine: &SfuEngine, id: &'static str, publish: bool) -> Self {
        Self::with_audio(engine, id, publish, true).await
    }
    async fn with_audio(engine: &SfuEngine, id: &'static str, publish: bool, opus: bool) -> Self {
        Self::with_codecs(engine, id, publish, opus, false).await
    }
    async fn with_codecs(
        engine: &SfuEngine,
        id: &'static str,
        publish: bool,
        opus: bool,
        red: bool,
    ) -> Self {
        let peer = Self::with_rtc(engine, id, publish, client_with_audio(opus, red), false).await;
        assert!(peer.initial_offer.contains("profile-level-id=42e01f"));
        assert!(peer.answer_sdp.contains("profile-level-id=42e033"));
        peer
    }
    async fn with_rtc(
        engine: &SfuEngine,
        id: &'static str,
        publish: bool,
        mut rtc: Rtc,
        share: bool,
    ) -> Self {
        let room = engine.room("meeting");
        let mut signals = room.join(id).await.unwrap();
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let cand = Candidate::host(socket.local_addr().unwrap(), "udp").unwrap();
        let mut changes = rtc.sdp_api();
        let dir = if publish {
            Direction::SendOnly
        } else {
            Direction::RecvOnly
        };
        let audio = changes.add_media(MediaKind::Audio, dir, None, None, None);
        let video = changes.add_media(MediaKind::Video, dir, None, None, None);
        let screen = share.then(|| {
            changes.add_media(
                MediaKind::Video,
                Direction::SendOnly,
                Some(format!("{id}-screen")),
                None,
                None,
            )
        });
        let (offer, pending) = changes.apply().unwrap();
        let initial_offer = offer.to_sdp_string();
        room.handle_signal(
            id,
            Client::SdpOffer {
                sdp: initial_offer.clone(),
            },
        )
        .await
        .unwrap();
        let Server::SdpAnswer { sdp } = signals.recv().await.unwrap() else {
            panic!()
        };
        assert!(sdp.contains("tcptype passive"));
        rtc.sdp_api()
            .accept_answer(pending, SdpAnswer::from_sdp_string(&sdp).unwrap())
            .unwrap();
        room.handle_signal(
            id,
            Client::IceCandidate {
                candidate: cand.to_sdp_string(),
                sdp_mid: Some(audio.to_string()),
                sdp_mline_index: Some(0),
            },
        )
        .await
        .unwrap();
        rtc.add_local_candidate(cand).unwrap();
        Self {
            rtc,
            id,
            room,
            signals,
            ice_local: socket.local_addr().unwrap(),
            socket,
            audio,
            video,
            screen,
            initial_offer,
            received_headers: vec![],
            received: vec![],
            sequences: vec![],
            reject_next_camera: false,
            plis: 0,
            firs: 0,
            offers: 0,
            answer_sdp: sdp,
            last_offer: String::new(),
            deadline: Instant::now(),
            drop_h264: None,
            held_video: None,
            preferred_audio: None,
        }
    }
    async fn drain(&mut self) {
        loop {
            match self.rtc.poll_output().unwrap() {
                Output::Timeout(t) => {
                    self.deadline = t;
                    break;
                }
                Output::Transmit(tx) => {
                    if let Some(held) = &mut self.held_video {
                        if tx.contents.len() >= 12
                            && tx.contents[0] >> 6 == 2
                            && tx.contents[1] & 127 == 108
                        {
                            held.push((tx.destination, tx.contents.to_vec()));
                            continue;
                        }
                    }
                    self.socket
                        .send_to(&tx.contents, tx.destination)
                        .await
                        .unwrap();
                }
                Output::Event(Event::KeyframeRequest(req)) => {
                    if req.mid == self.video {
                        match req.kind {
                            KeyframeRequestKind::Pli => self.plis += 1,
                            KeyframeRequestKind::Fir => self.firs += 1,
                        }
                    }
                }
                Output::Event(Event::RtpPacket(p)) => {
                    let codec = self
                        .rtc
                        .codec_config()
                        .find(|v| v.pt() == p.header.payload_type)
                        .unwrap()
                        .spec()
                        .codec;
                    let mid = self
                        .rtc
                        .direct_api()
                        .stream_rx(&p.header.ssrc)
                        .unwrap()
                        .mid();
                    self.received_headers.push((mid, p.header.marker));
                    self.sequences.push(p.header.sequence_number);
                    self.received
                        .push((codec, p.header.timestamp, p.payload.to_vec()));
                }
                _ => {}
            }
        }
    }
    async fn input(&mut self) -> Option<Server> {
        let mut buf = [0; 2048];
        tokio::select! {
            res=self.socket.recv_from(&mut buf)=>{
                let (n,src)=res.unwrap();
                if n>=12 && buf[0]>>6==2 && buf[1]&0x7f==102 && self.drop_h264==Some(u16::from_be_bytes([buf[2],buf[3]])){
                    self.drop_h264=None;
                    return None;
                }
                let rx=Receive::new(Protocol::Udp,src,self.ice_local,&buf[..n]).unwrap();
                self.rtc.handle_input(Input::Receive(Instant::now(),rx)).unwrap();
            }
            _=sleep_until(self.deadline.into())=>self.rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
            Some(signal)=self.signals.recv()=>return Some(signal),
        }
        None
    }

    async fn answer(&mut self, signal: Server) {
        let Server::SdpOffer { sdp } = signal else {
            panic!("expected offer")
        };
        self.preferred_audio = sdp
            .lines()
            .find(|l| l.starts_with("m=audio "))
            .and_then(|l| l.split_whitespace().nth(3))
            .map(str::to_owned);
        let answer = self
            .rtc
            .sdp_api()
            .accept_offer(SdpOffer::from_sdp_string(&sdp).unwrap())
            .unwrap();
        let mut response = answer.to_sdp_string();
        if self.reject_next_camera && sdp.rsplit("\nm=").next().unwrap().starts_with("video ") {
            let pos = response.rfind("\nm=video ").unwrap();
            assert!(response[pos..].contains("a=recvonly"));
            response = format!(
                "{}{}",
                &response[..pos],
                response[pos..].replace("a=recvonly", "a=inactive")
            );
            self.reject_next_camera = false;
        }
        self.room
            .handle_signal(self.id, Client::SdpAnswer { sdp: response })
            .await
            .unwrap();
        self.last_offer = sdp;
        self.offers += 1;
    }

    fn send(&mut self, mid: Mid, codec: Codec, seq: u64, ts: u32, payload: &[u8]) {
        self.send_packet(mid, codec, seq, ts, payload, true);
    }

    fn send_packet(
        &mut self,
        mid: Mid,
        codec: Codec,
        seq: u64,
        ts: u32,
        payload: &[u8],
        marker: bool,
    ) {
        // Two H.264 profiles can share a codec enum, but only the agreed
        // payload type may be used for this media section.
        let negotiated = self.rtc.media(mid).unwrap().remote_pts();
        let pt = self
            .rtc
            .codec_config()
            .find(|p| p.spec().codec == codec && negotiated.contains(&p.pt()))
            .unwrap()
            .pt();
        self.rtc
            .direct_api()
            .stream_tx_by_mid(mid, None)
            .unwrap()
            .write_rtp(
                RtpWrite::new(pt, seq.into(), ts, Instant::now(), payload.to_vec())
                    .marker(marker)
                    .nackable(mid != self.audio),
            );
    }
}

async fn drive(a: &mut Endpoint, b: &mut Endpoint, until: impl Fn(&Endpoint, &Endpoint) -> bool) {
    let result = timeout(Duration::from_secs(6), async {
        loop {
            a.drain().await;
            b.drain().await;
            if until(a, b) {
                return;
            }
            // select! only wraps cancellation-safe receives and timers. Once
            // a signal arrives, its answer must be applied before advancing.
            tokio::select! {msg=a.input()=>if let Some(msg)=msg{a.answer(msg).await;},msg=b.input()=>if let Some(msg)=msg{b.answer(msg).await;}}
        }
    })
    .await;
    assert!(
        result.is_ok(),
        "connected {:?}, offers {:?}, PLIs {}, received packet counts {:?}",
        (a.rtc.is_connected(), b.rtc.is_connected()),
        (a.offers, b.offers),
        a.plis,
        (a.received.len(), b.received.len())
    );
}

#[tokio::test]
async fn udp_mux_renegotiates_forwards_rtp_and_requests_keyframes() {
    let engine = bind().await;
    let mut audio = engine.subscribe_audio();
    let mut a = Endpoint::new(&engine, "a", true).await;
    let mut b = Endpoint::new(&engine, "b", false).await;
    drive(&mut a, &mut b, |a, b| {
        a.rtc.is_connected() && b.rtc.is_connected() && b.offers > 0
    })
    .await;
    let opus = [0xf8, 0xff, 0xfe];
    let h264 = [0x65, 0x88, 0x84, 0x21];
    a.send(a.audio, Codec::Opus, 1, 960, &opus);
    a.send(a.video, Codec::H264, 1, 3000, &h264);
    drive(&mut a, &mut b, |a, b| b.received.len() >= 2 && a.plis > 0).await;
    assert!(b.received.contains(&(Codec::Opus, 960, opus.to_vec())));
    assert!(b.received.contains(&(Codec::H264, 3000, h264.to_vec())));
    let tap = audio.try_recv().unwrap();
    assert_eq!(
        (
            &*tap.meeting_code,
            &*tap.peer_id,
            tap.rtp_timestamp,
            tap.codec,
            &*tap.payload_bytes
        ),
        ("meeting", "a", 960, Codec::Opus, &opus[..])
    );

    engine
        .set_subscription("b", "a", Kind::Camera, Layer::Low, false)
        .await
        .unwrap();
    a.send(a.video, Codec::H264, 2, 6000, &h264);
    a.send(a.audio, Codec::G722, 2, 1120, &[0x44; 160]);
    drive(&mut a, &mut b, |_, b| {
        b.received.iter().any(|p| p.0 == Codec::G722)
    })
    .await;
    let plis = a.plis;
    engine
        .set_subscription("b", "a", Kind::Camera, Layer::Low, true)
        .await
        .unwrap();
    a.send(a.video, Codec::Vp8, 3, 9000, &[0x10, 0, 0, 0]);
    drive(&mut a, &mut b, |a, b| {
        a.plis > plis && b.received.iter().any(|p| p.0 == Codec::Vp8)
    })
    .await;
    // Resuming re-anchors the VP8 frame at 6000. Only the disabled
    // H.264 packet with that source timestamp must be absent.
    assert!(!b.received.iter().any(|p| p.0 == Codec::H264 && p.1 == 6000));
    assert!(b
        .received
        .contains(&(Codec::Vp8, 6000, vec![0x10, 0, 0, 0])));
    let _other = engine.join("other", "c").await.unwrap();
    assert!(engine
        .set_subscription("c", "a", Kind::Camera, Layer::Low, true)
        .await
        .is_err());
    assert!(engine.room("other").leave("a").await.is_err());
    let before = b.offers;
    engine.leave("a").await.unwrap();
    drive(&mut a, &mut b, |_, b| b.offers > before).await;
    assert!(b.last_offer.matches("a=inactive").count() >= 2);
}

#[tokio::test]
async fn ice_tcp_real_framed_dtls_roundtrip() {
    timeout(Duration::from_secs(6),async {
        let engine=bind().await;
        let mut signals=engine.join("room","tcp").await.unwrap();
        let target=SocketAddr::from((Ipv4Addr::LOCALHOST,engine.config().ice_tcp_port));
        let mut sock=TcpStream::connect(target).await.unwrap();
        let local=sock.local_addr().unwrap();
        let mut rtc=client();
        let cand=Candidate::builder().tcp().host(local).tcptype(TcpType::Active).build().unwrap();
        rtc.add_local_candidate(cand).unwrap();
        let mut changes=rtc.sdp_api();
        changes.add_media(MediaKind::Audio,Direction::SendOnly,None,None,None);
        let (offer,pending)=changes.apply().unwrap();
        engine.handle_signal("tcp",Client::SdpOffer{sdp:offer.to_sdp_string()}).await.unwrap();
        let Server::SdpAnswer{sdp}=signals.recv().await.unwrap() else{panic!()};
        assert!(sdp.contains("tcptype passive"));
        rtc.sdp_api().accept_answer(pending,SdpAnswer::from_sdp_string(&sdp).unwrap()).unwrap();
        sock.write_u16(0).await.unwrap();
        let (mut reader,mut writer)=sock.into_split();
        let mut frames=0;
        let (tx,mut rx)=mpsc::channel(32);
        let read=async move {
            loop{
                let n=reader.read_u16().await.unwrap();
                let mut data=vec![0;n as usize];
                reader.read_exact(&mut data).await.unwrap();
                tx.send(data).await.unwrap();
            }
        };
        let run=async {
            loop{
                match rtc.poll_output().unwrap(){
                    Output::Timeout(t)=>tokio::select!{
                        data=rx.recv()=>{
                            let data:Vec<u8>=data.unwrap();
                            frames+=1;
                            let rx=Receive::new(Protocol::Tcp,target,local,&data).unwrap();
                            rtc.handle_input(Input::Receive(Instant::now(),rx)).unwrap();
                        }
                        _=sleep_until(t.into())=>rtc.handle_input(Input::Timeout(Instant::now())).unwrap(),
                    },
                    Output::Transmit(t)=>{
                        assert_eq!(t.proto,Protocol::Tcp);
                        writer.write_u16(t.contents.len() as u16).await.unwrap();
                        writer.write_all(&t.contents).await.unwrap();
                    }
                    Output::Event(Event::Connected)=>break,
                    _=>{}
                }
            }
        };
        tokio::select!{_=read=>unreachable!(),_=run=>{}}
        assert!(frames>=2);
    }).await.unwrap();
}

#[tokio::test]
async fn all_configured_hosts_are_advertised_for_udp_and_ice_tcp() {
    let engine = SfuEngine::bind(SfuConfig {
        udp_mux_port: 0,
        ice_tcp_port: 0,
        stun_turn_port: 0,
        advertised_ips: vec![
            "127.0.0.1".parse().unwrap(),
            "192.168.2.188".parse().unwrap(),
            "100.111.75.16".parse().unwrap(),
            "::1".parse().unwrap(),
        ],
        ..Default::default()
    })
    .await
    .unwrap();
    let mut signals = engine.join("room", "offer").await.unwrap();
    let mut rtc = client();
    let mut api = rtc.sdp_api();
    api.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
    let (offer, _) = api.apply().unwrap();
    engine
        .handle_signal(
            "offer",
            Client::SdpOffer {
                sdp: offer.to_sdp_string(),
            },
        )
        .await
        .unwrap();
    let Server::SdpAnswer { sdp } = signals.recv().await.unwrap() else {
        panic!()
    };
    for ip in &engine.config().advertised_ips {
        for (port, tcp) in [
            (engine.config().udp_mux_port, false),
            (engine.config().ice_tcp_port, true),
        ] {
            assert!(
                sdp.lines().any(|l| l.starts_with("a=candidate:")
                    && l.contains(&format!(" {ip} {port} typ host"))
                    && l.contains("tcptype passive") == tcp),
                "{sdp}"
            );
        }
    }
}

async fn add_simulcast_screen(a: &mut Endpoint, b: &mut Endpoint) -> (Mid, str0m::media::Pt) {
    use str0m::media::{Simulcast, SimulcastLayer};
    let mut layers = Simulcast::new();
    for id in ["f", "h", "q"] {
        layers.add_send_layer(SimulcastLayer::new(id));
    }
    let mut api = a.rtc.sdp_api();
    let screen = api.add_media(
        MediaKind::Video,
        Direction::SendOnly,
        Some("screen".into()),
        None,
        Some(layers),
    );
    let (offer, pending) = api.apply().unwrap();
    a.room
        .handle_signal(
            a.id,
            Client::SdpOffer {
                sdp: offer.to_sdp_string(),
            },
        )
        .await
        .unwrap();
    let Server::SdpAnswer { sdp } = a.signals.recv().await.unwrap() else {
        panic!()
    };
    a.rtc
        .sdp_api()
        .accept_answer(pending, SdpAnswer::from_sdp_string(&sdp).unwrap())
        .unwrap();
    drive(a, b, |_, b| b.offers == 3).await;

    let pt = a
        .rtc
        .codec_config()
        .find(|p| p.spec().codec == Codec::H264)
        .unwrap()
        .pt();
    (screen, pt)
}

#[tokio::test]
async fn added_screen_track_switches_simulcast_rids() {
    let engine = bind().await;
    let mut demand = engine.subscribe_layer_demand();
    let mut a = Endpoint::new(&engine, "alice", true).await;
    let mut b = Endpoint::new(&engine, "bob", false).await;
    drive(&mut a, &mut b, |a, b| a.rtc.is_connected() && b.offers == 2).await;
    a.send(a.video, Codec::H264, 1, 3000, &[0x65, 1]);
    drive(&mut a, &mut b, |a, b| a.plis > 0 && !b.received.is_empty()).await;
    let camera_plis = a.plis;
    b.received.clear();
    let (screen, pt) = add_simulcast_screen(&mut a, &mut b).await;
    for (i, (layer, expected)) in [
        (Layer::High, b'f'),
        (Layer::Low, b'q'),
        (Layer::Medium, b'h'),
    ]
    .into_iter()
    .enumerate()
    {
        engine
            .set_subscription("bob", "alice", Kind::ScreenShare, layer, true)
            .await
            .unwrap();
        let mut found = false;
        while let Ok(d) = demand.try_recv() {
            if d.peer_id == "alice" && d.track_kind == Kind::ScreenShare && d.layers == [layer] {
                found = true;
            }
        }
        assert!(found, "no demand for {layer:?}");
        for rid in ["f", "h", "q"] {
            let packet = RtpWrite::new(
                pt,
                (1 + i as u64).into(),
                (i as u32 + 1) * 3000,
                Instant::now(),
                vec![0x67, 0x42, 0xe0, 0x1f, rid.as_bytes()[0]],
            )
            .marker(true)
            .nackable(true);
            a.rtc
                .direct_api()
                .stream_tx_by_mid(screen, Some(rid.into()))
                .unwrap()
                .write_rtp(packet);
        }
        a.send(
            a.audio,
            if i % 2 == 0 { Codec::PCMA } else { Codec::PCMU },
            i as u64 + 1,
            160 * (i as u32 + 1),
            &[0x55; 160],
        );
        drive(&mut a, &mut b, |_, b| b.received.len() >= 2 * (i + 1)).await;
        let video: Vec<_> = b.received.iter().filter(|p| p.0 == Codec::H264).collect();
        assert_eq!(video.len(), i + 1);
        assert_eq!(video[i].2, [0x67, 0x42, 0xe0, 0x1f, expected]);
    }
    assert_eq!(
        a.plis, camera_plis,
        "screen negotiation requested an unrelated camera keyframe"
    );
    assert!(b.last_offer.contains("a=msid:alice-screen "));
    assert!(b.received.iter().any(|p| p.0 == Codec::PCMA));
    assert!(b.received.iter().any(|p| p.0 == Codec::PCMU));
}

#[tokio::test]
async fn nack_recovers_a_lost_downlink_packet() {
    let engine = bind().await;
    let mut a = Endpoint::new(&engine, "alice", true).await;
    let mut b = Endpoint::new(&engine, "bob", false).await;
    drive(&mut a, &mut b, |a, b| {
        a.rtc.is_connected() && b.rtc.is_connected() && b.offers > 0
    })
    .await;
    b.drop_h264 = Some(2);
    for seq in 1..=6 {
        a.send(
            a.video,
            Codec::H264,
            seq,
            seq as u32 * 3000,
            &[0x65, seq as u8],
        );
    }
    drive(&mut a, &mut b, |_, b| b.received.len() >= 6).await;
    assert!(b.drop_h264.is_none());
    assert!(b.received.contains(&(Codec::H264, 6000, vec![0x65, 2])));
}

#[tokio::test]
async fn bidirectional_audio_prefers_g722_with_a_non_opus_peer() {
    let engine = bind().await;
    let mut web = Endpoint::new(&engine, "web", true).await;
    let mut native = Endpoint::with_audio(&engine, "native", true, false).await;
    drive(&mut web, &mut native, |a, b| a.offers > 0 && b.offers > 0).await;
    assert_eq!(web.preferred_audio.as_deref(), Some("9"));
    // The subsequent camera answer replaces TX grants and purges old queued
    // packets. Send the single G.722 probe after both bindings are stable.
    drive(&mut web, &mut native, |a, b| a.offers == 2 && b.offers == 2).await;
    assert_eq!(web.preferred_audio.as_deref(), Some("9"));
    web.send(web.audio, Codec::G722, 1, 160, &[0x11; 160]);
    native.send(native.audio, Codec::G722, 1, 160, &[0x22; 160]);
    drive(&mut web, &mut native, |a, b| {
        !a.received.is_empty() && !b.received.is_empty()
    })
    .await;
    assert_eq!(web.received[0].2, vec![0x22; 160]);
    assert_eq!(native.received[0].2, vec![0x11; 160]);
}

#[tokio::test]
async fn red_recovers_missing_opus_for_plain_subscriber_and_tap() {
    use hagency_meet_sfu::fluxrtc_transport::red;
    let engine = bind().await;
    let mut tap = engine.subscribe_audio();
    let mut a = Endpoint::with_codecs(&engine, "alice", true, true, true).await;
    let mut b = Endpoint::new(&engine, "bob", false).await;
    assert!(a.answer_sdp.contains("red/48000"));
    drive(&mut a, &mut b, |a, b| a.rtc.is_connected() && b.offers == 2).await;
    assert_eq!(
        b.last_offer
            .lines()
            .filter(|l| l.starts_with("a=msid:alice "))
            .count(),
        2
    );
    let params = a
        .rtc
        .codec_config()
        .find(|p| p.spec().codec == Codec::Opus)
        .unwrap();
    let (pt, red_pt) = (*params.pt(), params.red().unwrap());
    for n in [1u32, 3] {
        let payload = red::pack(
            pt,
            n * 960,
            &[0xf8, n as u8],
            (n == 3).then_some((1920, &[0xf8, 2][..])),
        )
        .unwrap();
        a.rtc
            .direct_api()
            .stream_tx_by_mid(a.audio, None)
            .unwrap()
            .write_rtp(RtpWrite::new(
                red_pt,
                u64::from(n).into(),
                n * 960,
                Instant::now(),
                payload,
            ));
    }
    drive(&mut a, &mut b, |_, b| b.received.len() >= 3).await;
    for n in 1..=3 {
        let event = tap.try_recv().unwrap();
        assert_eq!(event.codec, Codec::Opus);
        assert_eq!(event.payload_bytes.as_ref(), &[0xf8, n]);
        assert_eq!(
            b.received[n as usize - 1],
            (Codec::Opus, u32::from(n) * 960, vec![0xf8, n])
        );
    }
}

#[tokio::test]
async fn valid_ice_nomination_restores_encrypted_audio_after_udp_rebinding() {
    use str0m::ice::{StunMessage, TransId};
    let engine = bind().await;
    let mut a = Endpoint::new(&engine, "publisher", true).await;
    let mut b = Endpoint::new(&engine, "subscriber", false).await;
    drive(&mut a, &mut b, |a, b| a.rtc.is_connected() && b.offers == 2).await;
    // Establish SRTP before changing the external NAT mapping. The client
    // still sees its original local candidate on the private side of the NAT.
    a.send(a.audio, Codec::Opus, 1, 960, &[0xf8, 1]);
    drive(&mut a, &mut b, |_, b| !b.received.is_empty()).await;
    assert_eq!(b.received[0].2, vec![0xf8, 1]);
    b.room
        .handle_signal(
            b.id,
            Client::IceCandidate {
                candidate: "candidate:1 1 UDP 123 camera.local 8888 typ host".into(),
                sdp_mid: None,
                sdp_mline_index: None,
            },
        )
        .await
        .unwrap();
    let creds = b.rtc.direct_api().local_ice_credentials();
    let attr = |name: &str| {
        b.answer_sdp
            .lines()
            .find_map(|l| l.strip_prefix(name))
            .unwrap()
    };
    let user = format!("{}:{}", attr("a=ice-ufrag:"), creds.ufrag);
    let destination = (Ipv4Addr::LOCALHOST, engine.config().udp_mux_port);
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();

    let mut data = [0; 2048];
    for valid in [false, true] {
        let id = TransId::new();
        let check = StunMessage::binding_request(&user, id, true, 100, 2_130_706_431, true);
        let pwd = if valid { attr("a=ice-pwd:") } else { "wrong" };
        let size = check
            .to_bytes(Some(pwd.as_bytes()), &mut data, |key, parts| {
                rind_str0m::default_provider()
                    .sha1_hmac_provider
                    .sha1_hmac(key, parts)
            })
            .unwrap();
        socket.send_to(&data[..size], destination).await.unwrap();
        let response = timeout(Duration::from_millis(150), socket.recv_from(&mut data)).await;
        if !valid {
            assert!(response.is_err());
            continue;
        }
        let (n, from) = response.unwrap().unwrap();
        assert_eq!(from, destination.into());
        let msg = StunMessage::parse(&data[..n]).unwrap();
        assert!(msg.is_successful_binding_response());
        assert_eq!(msg.trans_id(), id);
    }
    let _old_path = std::mem::replace(&mut b.socket, socket);
    a.send(a.audio, Codec::Opus, 2, 1920, &[0xf8, 2]);
    drive(&mut a, &mut b, |_, b| b.received.len() == 2).await;
    assert_eq!(b.received[1].2, vec![0xf8, 2]);
}

#[tokio::test]
async fn leaving_and_rejoining_reuses_slots_without_cross_room_membership() {
    let engine = bind().await;
    let a = engine.room("alpha");
    let b = engine.room("beta");
    for _ in 0..4 {
        let mut old = a.join("alice").await.unwrap();
        assert!(b.join("alice").await.is_err());
        assert!(b.leave("alice").await.is_err());
        a.leave("alice").await.unwrap();
        a.leave("alice").await.unwrap();
        assert!(old.recv().await.is_none());
        let _new = b.join("alice").await.unwrap();
        assert!(a.leave("alice").await.is_err());
        b.leave("alice").await.unwrap();
    }
}

#[tokio::test]
async fn subscriber_pli_and_fir_reach_the_original_publisher_mid() {
    let engine = bind().await;
    let mut a = Endpoint::new(&engine, "alice", true).await;
    let mut b = Endpoint::new(&engine, "bob", false).await;
    drive(&mut a, &mut b, |a, b| a.rtc.is_connected() && b.offers == 2).await;
    a.send(a.video, Codec::H264, 1, 3000, &[0x65, 0x88, 0x84]);
    drive(&mut a, &mut b, |a, b| a.plis > 0 && !b.received.is_empty()).await;
    let mid = b
        .last_offer
        .split("\nm=")
        .find(|s| s.starts_with("video ") && s.contains("a=msid:alice "))
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix("a=mid:"))
        .unwrap()
        .into();
    for kind in [KeyframeRequestKind::Fir, KeyframeRequestKind::Pli] {
        let before = (a.plis, a.firs);
        b.rtc
            .direct_api()
            .stream_rx_by_mid(mid, None)
            .unwrap()
            .request_keyframe(kind);
        drive(&mut a, &mut b, |a, _| match kind {
            KeyframeRequestKind::Pli => a.plis > before.0,
            KeyframeRequestKind::Fir => a.firs > before.1,
        })
        .await;
    }
}

fn last_mid(sdp: &str) -> Mid {
    sdp.lines()
        .rev()
        .find_map(|l| l.strip_prefix("a=mid:"))
        .unwrap()
        .into()
}

#[tokio::test]
async fn subscriber_stops_downlink_then_resubscribes_on_a_fresh_mid() {
    let engine = bind().await;
    let mut a = Endpoint::new(&engine, "alice", true).await;
    let mut b = Endpoint::new(&engine, "bob", false).await;
    drive(&mut a, &mut b, |a, b| a.rtc.is_connected() && b.offers == 2).await;
    a.send(a.video, Codec::H264, 1, 3000, &[0x65, 1]);
    drive(&mut a, &mut b, |_, b| !b.received.is_empty()).await;
    let stopped = last_mid(&b.last_offer);
    let mut change = b.rtc.sdp_api();
    change.stop_media(stopped);
    let (offer, pending) = change.apply().unwrap();
    b.room
        .handle_signal(
            b.id,
            Client::SdpOffer {
                sdp: offer.to_sdp_string(),
            },
        )
        .await
        .unwrap();
    let Server::SdpAnswer { sdp } = b.signals.recv().await.unwrap() else {
        panic!()
    };
    b.rtc
        .sdp_api()
        .accept_answer(pending, SdpAnswer::from_sdp_string(&sdp).unwrap())
        .unwrap();
    assert!(b.signals.try_recv().is_err());
    engine
        .set_subscription("bob", "alice", Kind::Camera, Layer::High, true)
        .await
        .unwrap();
    drive(&mut a, &mut b, |_, b| b.offers == 3).await;
    assert_ne!(last_mid(&b.last_offer), stopped);
    a.send(a.video, Codec::H264, 2, 6000, &[0x65, 2]);
    drive(&mut a, &mut b, |_, b| b.received.len() == 2).await;
    assert_eq!(b.received[1], (Codec::H264, 6000, vec![0x65, 2]));
}

#[tokio::test]
async fn rejected_camera_waits_for_explicit_retry_then_uses_a_fresh_mid() {
    let engine = bind().await;
    let mut a = Endpoint::new(&engine, "alice", true).await;
    let mut b = Endpoint::new(&engine, "bob", false).await;
    b.reject_next_camera = true;
    drive(&mut a, &mut b, |a, b| a.rtc.is_connected() && b.offers == 2).await;
    assert!(!b.reject_next_camera);
    let rejected = last_mid(&b.last_offer);
    assert!(b.signals.try_recv().is_err());
    engine
        .set_subscription("bob", "alice", Kind::Camera, Layer::High, false)
        .await
        .unwrap();
    assert!(b.signals.try_recv().is_err());
    engine
        .set_subscription("bob", "alice", Kind::Camera, Layer::High, true)
        .await
        .unwrap();
    drive(&mut a, &mut b, |_, b| b.offers == 3).await;
    assert_ne!(last_mid(&b.last_offer), rejected);
    assert!(b.signals.try_recv().is_err());
    a.send(a.video, Codec::H264, 1, 3000, &[0x65, 42]);
    drive(&mut a, &mut b, |_, b| !b.received.is_empty()).await;
    assert_eq!(b.received, [(Codec::H264, 3000, vec![0x65, 42])]);
}

#[tokio::test]
async fn same_ssrc_resume_skips_suppressed_audio_without_sequence_holes() {
    let engine = bind().await;
    let mut tap = engine.subscribe_audio();
    let mut a = Endpoint::new(&engine, "alice", true).await;
    let mut b = Endpoint::new(&engine, "bob", false).await;
    drive(&mut a, &mut b, |a, b| a.rtc.is_connected() && b.offers == 2).await;
    a.send(a.audio, Codec::Opus, 1, 960, &[0xf8, 1]);
    drive(&mut a, &mut b, |_, b| !b.received.is_empty()).await;
    engine
        .set_subscription("bob", "alice", Kind::Audio, Layer::High, false)
        .await
        .unwrap();
    for n in 2u8..=100 {
        a.send(
            a.audio,
            Codec::Opus,
            n.into(),
            u32::from(n) * 960,
            &[0xf8, n],
        );
        a.drain().await;
    }
    // Confirm that packet 100 passed through the SFU before resubscribing.
    timeout(Duration::from_secs(3), async {
        loop {
            tokio::select! {
                event = tap.recv() => if event.unwrap().rtp_timestamp == 96000 { break; },
                _ = a.input() => a.drain().await,
            }
        }
    })
    .await
    .unwrap();
    engine
        .set_subscription("bob", "alice", Kind::Audio, Layer::High, true)
        .await
        .unwrap();
    a.send(a.audio, Codec::Opus, 101, 96960, &[0xf8, 101]);
    drive(&mut a, &mut b, |_, b| {
        b.received.iter().any(|p| p.2 == [0xf8, 101])
    })
    .await;
    assert_eq!(b.sequences, [1, 2]);
}

fn interop_client(browser_profiles: Option<&[u32]>) -> Rtc {
    let mut builder = Rtc::builder()
        .set_crypto_provider(Arc::new(rind_str0m::default_provider()))
        .set_rtp_mode(true)
        .clear_codecs()
        .enable_g722(true, false)
        .enable_pcmu(true, false)
        .enable_pcma(true, false);
    if let Some(profiles) = browser_profiles {
        builder = builder.enable_vp8(true);
        for &profile in profiles {
            let pt: u8 = if profile == 0x42001f { 104 } else { 102 };
            builder
                .codec_config()
                .add_h264(pt.into(), Some((pt + 1).into()), true, profile);
        }
    } else {
        // Match the native client's sole video codec and payload assignments.
        builder
            .codec_config()
            .add_h264(108.into(), Some(109.into()), true, 0x42e033);
    }
    builder.build(Instant::now())
}

fn video_sections(sdp: &str) -> Vec<&str> {
    sdp.split("\nm=")
        .filter(|s| s.starts_with("video "))
        .collect()
}

fn first_video_codec(section: &str) -> &str {
    let primary = section.split_ascii_whitespace().nth(3).unwrap();
    let prefix = format!("a=rtpmap:{primary} ");
    section
        .lines()
        .find_map(|l| l.strip_prefix(&prefix))
        .unwrap()
}

// Synthetic IDR fragments with distinct contents for each stream and sequence.
// Keep one RTP timestamp for the whole NAL and mark only its final fragment.
fn idr_burst(tag: u8, count: usize) -> Vec<Vec<u8>> {
    (0..count)
        .map(|i| {
            let mut payload = vec![tag; 1200];
            payload[0] = 0x7c; // FU-A, NRI = 3
            payload[1] = 5 | if i == 0 {
                0x80
            } else if i + 1 == count {
                0x40
            } else {
                0
            };
            payload[2] = i as u8;
            payload
        })
        .collect()
}

#[tokio::test]
async fn vp8_first_browser_sends_camera_and_slides_to_h264_only_native() {
    for profiles in [
        &[0x42e01f][..],
        &[0x42001f, 0x42e01f],
        &[0x42e02a],
        &[0x42001f, 0x42e02a],
    ] {
        let constrained = format!("profile-level-id={:06x}", profiles.last().unwrap());
        let engine = bind().await;
        let mut browser = Endpoint::with_rtc(
            &engine,
            "browser",
            true,
            interop_client(Some(profiles)),
            true,
        )
        .await;
        let mut native =
            Endpoint::with_rtc(&engine, "native", false, interop_client(None), false).await;
        assert!(!native.initial_offer.contains("VP8/90000"));
        let offered = video_sections(&browser.initial_offer);
        let answered = video_sections(&browser.answer_sdp);
        assert_eq!((offered.len(), answered.len()), (2, 2));
        for (offer, answer) in offered.into_iter().zip(answered) {
            assert!(first_video_codec(offer).eq_ignore_ascii_case("VP8/90000"));
            let pts: Vec<_> = offer
                .lines()
                .next()
                .unwrap()
                .split_ascii_whitespace()
                .skip(3)
                .collect();
            assert!(offer
                .lines()
                .any(|l| l.starts_with("a=fmtp:102 ") && l.contains(&constrained)));
            if profiles.len() == 2 {
                assert!(
                    offer
                        .lines()
                        .any(|l| l.starts_with("a=fmtp:104 ")
                            && l.contains("profile-level-id=42001f"))
                );
                assert_eq!(&pts[2..], ["104", "105", "102", "103"]);
            }
            // Level asymmetry preserves the browser's CB PT 102 (3.1 or 4.2)
            // while the SFU advertises its own receive capability (Level 5.1).
            assert_eq!(
                answer.split_ascii_whitespace().nth(3),
                Some("102"),
                "{answer}"
            );
            assert!(first_video_codec(answer).eq_ignore_ascii_case("H264/90000"));
            assert!(
                answer.lines().any(|l| l.starts_with("a=fmtp:102 ")
                    && l.contains("profile-level-id=42e033")
                    && l.contains("level-asymmetry-allowed=1")),
                "{answer}"
            );
            assert!(!answer.contains("42001f"));
            assert!(!answer
                .lines()
                .next()
                .unwrap()
                .split_ascii_whitespace()
                .any(|pt| matches!(pt, "104" | "105")));
        }
        drive(&mut browser, &mut native, |a, b| {
            a.rtc.is_connected() && b.offers == 3
        })
        .await;
        let offer = &native.last_offer;
        assert_eq!(offer.matches("a=content:slides").count(), 1);
        let mut expected = Vec::new();
        for (stream, mid, fragments) in [
            ("browser", browser.video, idr_burst(1, 16)),
            ("browser-screen", browser.screen.unwrap(), idr_burst(2, 96)),
        ] {
            let section = offer
                .split("\nm=")
                .find(|s| s.starts_with("video ") && s.contains(&format!("a=msid:{stream} ")))
                .unwrap();
            assert!(
                first_video_codec(section).eq_ignore_ascii_case("H264/90000"),
                "{section}"
            );
            assert!(section.contains("profile-level-id=42e033"));
            assert!(section.contains("level-asymmetry-allowed=1"));
            assert!(!section.contains("profile-level-id=42001f"));
            assert_eq!(
                section.contains("a=content:slides"),
                stream == "browser-screen"
            );
            for (i, payload) in fragments.iter().enumerate() {
                browser.send_packet(
                    mid,
                    Codec::H264,
                    i as u64 + 1,
                    1500,
                    payload,
                    i + 1 == fragments.len(),
                );
            }
            expected.push((last_mid(section), fragments));
        }
        let total: usize = expected.iter().map(|(_, packets)| packets.len()).sum();
        drive(&mut browser, &mut native, |_, b| b.received.len() >= total).await;
        for (mid, fragments) in expected {
            let mut indices: Vec<_> = native
                .received_headers
                .iter()
                .enumerate()
                .filter_map(|(i, &(m, _))| (m == mid).then_some(i))
                .collect();
            indices.sort_unstable_by_key(|&i| native.sequences[i]);
            assert_eq!(indices.len(), fragments.len());
            for (n, i) in indices.into_iter().enumerate() {
                assert_eq!(native.sequences[i] as usize, n + 1);
                assert_eq!(native.received_headers[i].1, n + 1 == fragments.len());
                let (codec, timestamp, payload) = &native.received[i];
                assert_eq!((*codec, *timestamp), (Codec::H264, 1500));
                assert_eq!(payload, &fragments[n], "MID {mid} fragment {n}");
            }
        }
    }
}

fn symmetric_receiver(asymmetry: Option<bool>) -> Rtc {
    let mut builder = Rtc::builder()
        .set_crypto_provider(Arc::new(rind_str0m::default_provider()))
        .set_rtp_mode(true)
        .clear_codecs()
        .enable_pcmu(true, false);
    builder.codec_config().add_config(
        102.into(),
        Some(103.into()),
        Codec::H264,
        str0m::media::Frequency::NINETY_KHZ,
        None,
        str0m::format::FormatParams {
            profile_level_id: Some(0x42e01f),
            packetization_mode: Some(1),
            level_asymmetry_allowed: asymmetry,
            ..Default::default()
        },
    );
    builder.build(Instant::now())
}

#[tokio::test]
async fn symmetric_receiver_blocks_high_sps_and_resumes_without_renegotiation() {
    for asymmetry in [None, Some(false)] {
        let engine = bind().await;
        let mut publisher =
            Endpoint::with_rtc(&engine, "source", true, interop_client(None), false).await;
        assert!(publisher.initial_offer.contains("profile-level-id=42e033"));
        let mut strict = Endpoint::with_rtc(
            &engine,
            "strict",
            false,
            symmetric_receiver(asymmetry),
            false,
        )
        .await;
        assert_eq!(
            strict.initial_offer.contains("level-asymmetry-allowed=0"),
            asymmetry.is_some()
        );
        assert!(!strict.initial_offer.contains("level-asymmetry-allowed=1"));
        assert!(strict.answer_sdp.contains("profile-level-id=42e01f"));
        assert!(!strict.answer_sdp.contains("profile-level-id=42e033"));
        assert!(!strict.answer_sdp.contains("level-asymmetry-allowed=1"));
        drive(&mut publisher, &mut strict, |_, b| b.offers == 2).await;

        let mut browser = Endpoint::with_rtc(
            &engine,
            "browser",
            false,
            interop_client(Some(&[0x42001f, 0x42e01f])),
            false,
        )
        .await;
        assert!(browser.initial_offer.contains("level-asymmetry-allowed=1"));
        drive(&mut publisher, &mut browser, |_, b| b.offers == 2).await;

        // Put the SPS after an AUD to exercise the full STAP-A walk.
        let high = [
            0x78, 0, 2, 9, 0xf0, 0, 4, 0x67, 0x42, 0xe0, 0x33, 0, 2, 0x68, 1,
        ];
        let low = [0x67, 0x42, 0xe0, 0x1f];
        let mut allowed = Vec::new();
        for (i, sps) in [high.as_slice(), low.as_slice(), &high, &low]
            .into_iter()
            .enumerate()
        {
            let idr = [0x65, 0x88, 0x84, i as u8];
            if sps == low {
                allowed.push(low.to_vec());
                allowed.push(idr.to_vec());
            }
            let seq = 2 * i as u64 + 1;
            let ts = (i as u32 + 1) * 3000;
            publisher.send_packet(publisher.video, Codec::H264, seq, ts, sps, false);
            publisher.send(publisher.video, Codec::H264, seq + 1, ts, &idr);
            drive(&mut publisher, &mut browser, |_, b| {
                b.received.iter().any(|(_, t, p)| *t == ts && p == &idr)
            })
            .await;
            assert!(browser.received.contains(&(Codec::H264, ts, sps.to_vec())));

            // Use an independent encrypted audio packet as a progress barrier
            // even when the strict subscriber has no video grant.
            publisher.send(
                publisher.audio,
                Codec::PCMU,
                i as u64 + 1,
                (i as u32 + 1) * 160,
                &[i as u8; 160],
            );
            drive(&mut publisher, &mut strict, |_, b| {
                b.received
                    .iter()
                    .any(|(c, _, p)| *c == Codec::PCMU && p[0] == i as u8)
                    && b.received.iter().filter(|p| p.0 == Codec::H264).count() >= allowed.len()
            })
            .await;
            // SequenceMapper rebases timestamps across a suspended grant.
            // Compare every payload including the frame-specific IDR tag.
            let video: Vec<_> = strict
                .received
                .iter()
                .filter(|p| p.0 == Codec::H264)
                .map(|p| p.2.clone())
                .collect();
            assert_eq!(video, allowed);
        }
        assert_eq!(strict.offers, 2);
    }
}

// Hold actual SRTP datagrams after serialization so the publisher's pacer,
// SRTP index and retransmission cache all see normal, increasing sequences.
async fn capture_video(
    a: &mut Endpoint,
    b: &mut Endpoint,
    seq: u64,
    payload: &[u8],
) -> (SocketAddr, Vec<u8>) {
    a.held_video = Some(Vec::new());
    a.send(a.video, Codec::H264, seq, seq as u32 * 3000, payload);
    drive(a, b, |a, _| !a.held_video.as_ref().unwrap().is_empty()).await;
    let wire = a.held_video.take().unwrap().pop().unwrap();
    assert_eq!(u16::from_be_bytes([wire.1[2], wire.1[3]]), seq as u16);
    wire
}

async fn strict_pair(engine: &SfuEngine) -> (Endpoint, Endpoint) {
    let mut a = Endpoint::with_rtc(engine, "alice", true, interop_client(None), false).await;
    let mut b = Endpoint::with_rtc(engine, "bob", false, symmetric_receiver(None), false).await;
    drive(&mut a, &mut b, |_, b| b.offers == 2).await;
    a.send(
        a.video,
        Codec::H264,
        10,
        30000,
        &[0x67, 0x42, 0xe0, 0x1f, 10],
    );
    drive(&mut a, &mut b, |_, b| b.received.len() == 1).await;
    (a, b)
}

#[tokio::test]
async fn strict_reordered_level_switches_never_forward_high_idr() {
    for order in [[12, 11, 13], [13, 11, 12]] {
        let engine = bind().await;
        let (mut a, mut b) = strict_pair(&engine).await;
        let high = [0x67, 0x42, 0xe0, 0x33, 11];
        let idr = [0x65, 12];
        let low = [0x67, 0x42, 0xe0, 0x1f, 13];
        let packets = [
            capture_video(&mut a, &mut b, 11, &high).await,
            capture_video(&mut a, &mut b, 12, &idr).await,
            capture_video(&mut a, &mut b, 13, &low).await,
        ];
        for seq in order {
            let (dst, packet) = &packets[seq - 11];
            a.socket.send_to(packet, *dst).await.unwrap();
            if seq == 13 {
                // Confirm the compatible anchor was delivered before a late
                // SPS can revoke any still-queued packets on its grant.
                drive(&mut a, &mut b, |_, b| b.received.iter().any(|p| p.2 == low)).await;
            }
        }
        a.send(a.video, Codec::H264, 14, 42000, &[0x65, 14]);
        let mut expected = vec![vec![0x67, 0x42, 0xe0, 0x1f, 10], low.to_vec()];
        if order[0] == 13 {
            // Late high SPS 11 arrived after 13. Neither 12 nor 14 has
            // a level proof now. Only a fresh, in-order SPS can resume.
            let fresh = vec![0x67, 0x42, 0xe0, 0x1f, 15];
            a.send(a.video, Codec::H264, 15, 45000, &fresh);
            a.send(a.video, Codec::H264, 16, 48000, &[0x65, 16]);
            expected.extend([fresh, vec![0x65, 16]]);
        } else {
            expected.push(vec![0x65, 14]);
        }
        drive(&mut a, &mut b, |_, b| {
            b.received.last().map(|p| &p.2) == expected.last()
        })
        .await;
        let video: Vec<_> = b.received.iter().map(|p| p.2.clone()).collect();
        assert_eq!(video, expected, "{order:?}");
    }
}

#[tokio::test]
async fn retired_ssrc_cannot_reopen_a_strict_grant_with_a_late_low_sps() {
    let engine = bind().await;
    let (mut a, mut b) = strict_pair(&engine).await;
    let (dst, stale) = capture_video(&mut a, &mut b, 11, &[0x67, 0x42, 0xe0, 0x1f, 11]).await;
    // Rotate twice: str0m itself may suppress a flip to the *last* SSRC.
    for seq in [20, 30] {
        let mut api = a.rtc.direct_api();
        let ssrc = api.new_ssrc();
        let rtx = api.new_ssrc();
        api.reset_stream_tx(a.video, None, ssrc, Some(rtx)).unwrap();
        let (dst, packet) = capture_video(&mut a, &mut b, seq, &[0x67, 0x42, 0xe0, 0x33]).await;
        assert_eq!(u32::from_be_bytes(packet[8..12].try_into().unwrap()), *ssrc);
        a.socket.send_to(&packet, dst).await.unwrap();
    }
    a.socket.send_to(&stale, dst).await.unwrap();
    a.send(a.video, Codec::H264, 31, 93000, &[0x65, 31]);
    let low = [0x67, 0x42, 0xe0, 0x1f, 32];
    a.send(a.video, Codec::H264, 32, 96000, &low);
    drive(&mut a, &mut b, |_, b| b.received.iter().any(|p| p.2 == low)).await;
    assert_eq!(b.received.len(), 2, "{:?}", b.received);
}

#[tokio::test]
async fn over_cap_simulcast_probes_lower_layers_before_forwarding() {
    let engine = bind().await;
    let mut demand = engine.subscribe_layer_demand();
    let mut a = Endpoint::new(&engine, "alice", true).await;
    let mut b = Endpoint::new(&engine, "bob", false).await;
    drive(&mut a, &mut b, |a, b| a.rtc.is_connected() && b.offers == 2).await;
    let (screen, pt) = add_simulcast_screen(&mut a, &mut b).await;
    for (rid, expected) in [("f", Layer::Medium), ("h", Layer::Low)] {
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
                    vec![0x67, 0x42, 0xe0, 0x33, rid.as_bytes()[0]],
                )
                .marker(true),
            );
        a.drain().await;
        timeout(Duration::from_secs(2), async {
            loop {
                tokio::select! {
                    d = demand.recv() => {
                        let d = d.unwrap();
                        if d.track_kind == Kind::ScreenShare && d.layers == [expected] {
                            break;
                        }
                    }
                    msg = a.input() => {
                        assert!(msg.is_none());
                        a.drain().await;
                    }
                }
            }
        })
        .await
        .unwrap();
    }
    let low = vec![0x67, 0x42, 0xe0, 0x1f, b'q'];
    a.rtc
        .direct_api()
        .stream_tx_by_mid(screen, Some("q".into()))
        .unwrap()
        .write_rtp(RtpWrite::new(pt, 1.into(), 3000, Instant::now(), low.clone()).marker(true));
    drive(&mut a, &mut b, |_, b| b.received.iter().any(|p| p.2 == low)).await;
    assert_eq!(b.received, [(Codec::H264, 3000, low)]);
}

#[tokio::test]
async fn strict_gap_requests_pli_and_waits_for_fresh_sps() {
    let engine = bind().await;
    let (mut a, mut b) = strict_pair(&engine).await;
    drive(&mut a, &mut b, |a, _| a.plis > 0).await;
    let before = a.plis;
    a.send(a.video, Codec::H264, 12, 36000, &[0x65, 12]);
    drive(&mut a, &mut b, |a, _| a.plis > before).await;
    a.send(a.video, Codec::H264, 13, 39000, &[0x65, 13]);
    let low = [0x67, 0x42, 0xe0, 0x1f, 14];
    a.send(a.video, Codec::H264, 14, 42000, &low);
    drive(&mut a, &mut b, |_, b| b.received.iter().any(|p| p.2 == low)).await;
    assert_eq!(b.received.len(), 2, "{:?}", b.received);
}

#[tokio::test]
async fn asymmetric_single_stream_keeps_reordered_srtp_without_pli() {
    for late in [&[0x65, 11][..], &[0x67, 0x42, 0xe0, 0x33, 11]] {
        let engine = bind().await;
        let mut a = Endpoint::with_rtc(&engine, "native", true, interop_client(None), false).await;
        let mut b = Endpoint::with_rtc(
            &engine,
            "browser",
            false,
            interop_client(Some(&[0x42001f, 0x42e01f])),
            false,
        )
        .await;
        drive(&mut a, &mut b, |_, b| b.offers == 2).await;
        assert!(a.initial_offer.contains("profile-level-id=42e033"));
        assert!(b.initial_offer.contains("profile-level-id=42e01f"));
        assert!(b.initial_offer.contains("level-asymmetry-allowed=1"));

        let start = [0x67, 0x42, 0xe0, 0x1f, 10];
        a.send(a.video, Codec::H264, 10, 30000, &start);
        // Consume the legitimate subscription PLI before opening the gap.
        drive(&mut a, &mut b, |a, b| a.plis > 0 && b.received.len() == 1).await;
        let initial_plis = a.plis;
        let (dst, eleven) = capture_video(&mut a, &mut b, 11, late).await;
        let (_, twelve) = capture_video(&mut a, &mut b, 12, &[0x65, 12]).await;
        a.socket.send_to(&twelve, dst).await.unwrap();
        a.socket.send_to(&eleven, dst).await.unwrap();
        a.send(a.video, Codec::H264, 13, 39000, &[0x41, 13]);
        drive(&mut a, &mut b, |_, b| b.received.len() >= 4).await;
        // The original grant maps 10 to 1. A reset would close the hole
        // and lose the late packet instead of preserving its sequence.
        assert_eq!(b.sequences, [1, 3, 2, 4]);
        assert_eq!(
            b.received,
            [
                (Codec::H264, 30000, start.to_vec()),
                (Codec::H264, 36000, vec![0x65, 12]),
                (Codec::H264, 33000, late.to_vec()),
                (Codec::H264, 39000, vec![0x41, 13]),
            ]
        );
        assert!(timeout(
            Duration::from_millis(100),
            drive(&mut a, &mut b, |a, _| a.plis > initial_plis)
        )
        .await
        .is_err());
        assert_eq!(a.plis, initial_plis);
    }
}

#[tokio::test]
async fn asymmetric_uplink_rtx_repairs_a_real_srtp_hole() {
    let engine = bind().await;
    let mut a = Endpoint::with_rtc(&engine, "native", true, interop_client(None), false).await;
    let mut b = Endpoint::with_rtc(
        &engine,
        "browser",
        false,
        interop_client(Some(&[0x42e01f])),
        false,
    )
    .await;
    drive(&mut a, &mut b, |_, b| b.offers == 2).await;
    a.send(a.video, Codec::H264, 10, 30000, &[0x67, 0x42, 0xe0, 0x33]);
    drive(&mut a, &mut b, |a, b| a.plis > 0 && b.received.len() == 1).await;
    let initial_plis = a.plis;

    // Lose the original on the publisher -> SFU hop. Only the publisher
    // has a copy of 11, so a subscriber-side NACK alone cannot recover it.
    drop(capture_video(&mut a, &mut b, 11, &[0x65, 11]).await);
    for seq in 12..=16 {
        a.send(
            a.video,
            Codec::H264,
            seq,
            seq as u32 * 3000,
            &[0x41, seq as u8],
        );
    }
    drive(&mut a, &mut b, |_, b| b.received.len() >= 7).await;
    let repaired = b.sequences.iter().position(|n| *n == 2).unwrap();
    assert_eq!(b.received[repaired], (Codec::H264, 33000, vec![0x65, 11]));
    assert_eq!(a.plis, initial_plis);
}

#[tokio::test]
async fn strict_revocation_does_not_interrupt_a_sibling_browser_grant() {
    let engine = bind().await;
    let (mut a, mut strict) = strict_pair(&engine).await;
    let mut browser = Endpoint::with_rtc(
        &engine,
        "browser",
        false,
        interop_client(Some(&[0x42e01f])),
        false,
    )
    .await;
    drive(&mut a, &mut browser, |_, b| b.offers == 2).await;

    let low = [0x67, 0x42, 0xe0, 0x1f, 11];
    a.send(a.video, Codec::H264, 11, 33000, &low);
    drive(&mut a, &mut browser, |_, b| b.received.len() == 1).await;
    drive(&mut a, &mut strict, |_, b| b.received.len() == 2).await;
    let high = [0x67, 0x42, 0xe0, 0x33, 12];
    let (dst, twelve) = capture_video(&mut a, &mut browser, 12, &high).await;
    let (_, thirteen) = capture_video(&mut a, &mut browser, 13, &[0x65, 13]).await;
    a.socket.send_to(&thirteen, dst).await.unwrap();
    a.socket.send_to(&twelve, dst).await.unwrap();
    a.send(a.video, Codec::H264, 14, 42000, &[0x41, 14]);
    drive(&mut a, &mut browser, |_, b| b.received.len() >= 4).await;

    let fresh = [0x67, 0x42, 0xe0, 0x1f, 15];
    a.send(a.video, Codec::H264, 15, 45000, &fresh);
    drive(&mut a, &mut strict, |_, b| {
        b.received.iter().any(|p| p.2 == fresh)
    })
    .await;
    drive(&mut a, &mut browser, |_, b| b.received.len() >= 5).await;
    assert_eq!(browser.sequences, [1, 3, 2, 4, 5]);
    assert_eq!(browser.received[2].2, high);
    assert_eq!(strict.received.len(), 3, "{:?}", strict.received);
    assert_eq!(strict.received[1].2, low);
    assert_eq!(strict.received[2].2, fresh);
}

#[path = "media/cascade.rs"]
mod cascade;
