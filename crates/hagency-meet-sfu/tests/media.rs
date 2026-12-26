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
    client_with_audio(true)
}
fn client_with_audio(opus: bool) -> Rtc {
    let mut b = Rtc::builder()
        .set_crypto_provider(Arc::new(rind_str0m::default_provider()))
        .set_rtp_mode(true)
        .clear_codecs()
        .enable_opus(opus, false)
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
    audio: Mid,
    video: Mid,
    received: Vec<(Codec, u32, Vec<u8>)>,
    plis: usize,
    offers: usize,
    deadline: Instant,
    drop_h264: Option<u16>,
    preferred_audio: Option<String>,
}
impl Endpoint {
    async fn new(engine: &SfuEngine, id: &'static str, publish: bool) -> Self {
        Self::with_audio(engine, id, publish, true).await
    }
    async fn with_audio(engine: &SfuEngine, id: &'static str, publish: bool, opus: bool) -> Self {
        let room = engine.room("meeting");
        let mut signals = room.join(id).await.unwrap();
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let mut rtc = client_with_audio(opus);
        let cand = Candidate::host(socket.local_addr().unwrap(), "udp").unwrap();
        let mut changes = rtc.sdp_api();
        let dir = if publish {
            Direction::SendOnly
        } else {
            Direction::RecvOnly
        };
        let audio = changes.add_media(MediaKind::Audio, dir, None, None, None);
        let video = changes.add_media(MediaKind::Video, dir, None, None, None);
        let (offer, pending) = changes.apply().unwrap();
        room.handle_signal(
            id,
            Client::SdpOffer {
                sdp: offer.to_sdp_string(),
            },
        )
        .await
        .unwrap();
        let Server::SdpAnswer { sdp } = signals.recv().await.unwrap() else {
            panic!()
        };
        assert!(sdp.contains("tcptype passive"));
        assert!(sdp.contains("42e01f"));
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
            socket,
            audio,
            video,
            received: vec![],
            plis: 0,
            offers: 0,
            deadline: Instant::now(),
            drop_h264: None,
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
                    self.socket
                        .send_to(&tx.contents, tx.destination)
                        .await
                        .unwrap();
                }
                Output::Event(Event::KeyframeRequest(req)) => {
                    if req.mid == self.video && req.kind == KeyframeRequestKind::Pli {
                        self.plis += 1;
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
                let rx=Receive::new(Protocol::Udp,src,self.socket.local_addr().unwrap(),&buf[..n]).unwrap();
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
        self.room
            .handle_signal(
                self.id,
                Client::SdpAnswer {
                    sdp: answer.to_sdp_string(),
                },
            )
            .await
            .unwrap();
        self.offers += 1;
    }

    fn send(&mut self, mid: Mid, codec: Codec, seq: u64, ts: u32, payload: &[u8]) {
        let pt = self
            .rtc
            .codec_config()
            .find(|p| p.spec().codec == codec)
            .unwrap()
            .pt();
        self.rtc
            .direct_api()
            .stream_tx_by_mid(mid, None)
            .unwrap()
            .write_rtp(
                RtpWrite::new(pt, seq.into(), ts, Instant::now(), payload.to_vec())
                    .marker(true)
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
        "connected {:?}, offers {:?}, PLIs {}, packets {:?}",
        (a.rtc.is_connected(), b.rtc.is_connected()),
        (a.offers, b.offers),
        a.plis,
        b.received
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
    assert!(!b.received.iter().any(|p| p.1 == 6000));
    let _other = engine.join("other", "c").await.unwrap();
    assert!(engine
        .set_subscription("c", "a", Kind::Camera, Layer::Low, true)
        .await
        .is_err());
    assert!(engine.room("other").leave("a").await.is_err());
    engine.leave("a").await.unwrap();
    drive(&mut a, &mut b, |_, b| b.offers > 1).await;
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

#[tokio::test]
async fn added_screen_track_switches_simulcast_rids() {
    use str0m::media::{Simulcast, SimulcastLayer};
    let engine = bind().await;
    let mut demand = engine.subscribe_layer_demand();
    let mut a = Endpoint::new(&engine, "alice", true).await;
    let mut b = Endpoint::new(&engine, "bob", false).await;
    drive(&mut a, &mut b, |a, b| {
        a.rtc.is_connected() && b.rtc.is_connected() && b.offers > 0
    })
    .await;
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
    drive(&mut a, &mut b, |_, b| b.offers >= 2).await;

    let pt = a
        .rtc
        .codec_config()
        .find(|p| p.spec().codec == Codec::H264)
        .unwrap()
        .pt();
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
        for rid in ["q", "h", "f"] {
            let packet = RtpWrite::new(
                pt,
                (1 + i as u64).into(),
                (i as u32 + 1) * 3000,
                Instant::now(),
                vec![0x65, rid.as_bytes()[0]],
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
        assert_eq!(video[i].2, [0x65, expected]);
    }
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
    web.send(web.audio, Codec::G722, 1, 160, &[0x11; 160]);
    native.send(native.audio, Codec::G722, 1, 160, &[0x22; 160]);
    drive(&mut web, &mut native, |a, b| {
        !a.received.is_empty() && !b.received.is_empty()
    })
    .await;
    assert_eq!(web.received[0].2, vec![0x22; 160]);
    assert_eq!(native.received[0].2, vec![0x11; 160]);
}
