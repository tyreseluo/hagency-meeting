use hagency_meet_proto::{ClientSignalMsg as Client, ServerSignalMsg as Server};
use hagency_meet_sfu::{generate_turn_credentials, SfuConfig, SfuEngine};
use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};
use str0m::{
    ice::{StunMessage, TransId},
    media::{Direction, MediaKind},
    Rtc,
};
use tokio::{net::UdpSocket, time::timeout};
use turn_server_proto::types::{
    attribute::{ChannelNumber, Data, RequestedTransport, XorPeerAddress, XorRelayedAddress},
    message::{ALLOCATE, CHANNEL_BIND, CREATE_PERMISSION, DATA, SEND},
    stun::{
        attribute::{ErrorCode, Nonce, Realm, Username, XorMappedAddress},
        message::{
            IntegrityAlgorithm, LongTermKeyCredentials, Message, MessageClass, MessageWrite,
            MessageWriteExt, MessageWriteVec, BINDING,
        },
    },
};

async fn exchange(socket: &UdpSocket, msg: &[u8]) -> Vec<u8> {
    socket.send(msg).await.unwrap();
    let mut reply = vec![0; 2048];
    let n = timeout(Duration::from_secs(2), socket.recv(&mut reply))
        .await
        .expect("no STUN/TURN response")
        .unwrap();
    reply.truncate(n);
    reply
}

struct Auth {
    key: LongTermKeyCredentials,
    nonce: String,
}
impl Auth {
    fn sign(&self, mut msg: MessageWriteVec) -> Vec<u8> {
        msg.add_attribute(&Username::new(self.key.username()).unwrap())
            .unwrap();
        msg.add_attribute(&Realm::new(self.key.realm()).unwrap())
            .unwrap();
        msg.add_attribute(&Nonce::new(&self.nonce).unwrap())
            .unwrap();
        msg.add_message_integrity(&self.key.clone().into(), IntegrityAlgorithm::Sha1)
            .unwrap();
        msg.finish()
    }
    async fn challenge(socket: &UdpSocket, cfg: &SfuConfig, ttl: u64) -> Self {
        let client = generate_turn_credentials(cfg, "guest", ttl);
        let mut msg = Message::builder_request(ALLOCATE, MessageWriteVec::new());
        msg.add_attribute(&RequestedTransport::new(17)).unwrap();
        let reply = exchange(socket, &msg.finish()).await;
        let msg = Message::from_bytes(&reply).unwrap();
        assert_eq!(msg.attribute::<ErrorCode>().unwrap().code(), 401);
        let realm = msg.attribute::<Realm>().unwrap().realm().to_string();
        let nonce = msg.attribute::<Nonce>().unwrap().nonce().to_string();
        Self {
            key: LongTermKeyCredentials::new(
                client.username.unwrap(),
                client.credential.unwrap(),
                realm,
            ),
            nonce,
        }
    }
    fn allocate(&self) -> Vec<u8> {
        let mut msg = Message::builder_request(ALLOCATE, MessageWriteVec::new());
        msg.add_attribute(&RequestedTransport::new(17)).unwrap();
        self.sign(msg)
    }
    async fn success(&self, sock: &UdpSocket, request: Vec<u8>) -> Vec<u8> {
        let reply = exchange(sock, &request).await;
        let msg = Message::from_bytes(&reply).unwrap();
        assert_eq!(msg.class(), MessageClass::Success, "{msg}");
        assert_eq!(
            msg.transaction_id(),
            Message::from_bytes(&request).unwrap().transaction_id()
        );
        msg.validate_integrity(&self.key.clone().into()).unwrap();
        reply
    }
}

async fn socket(cfg: &SfuConfig) -> UdpSocket {
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    sock.connect((Ipv4Addr::LOCALHOST, cfg.stun_turn_port))
        .await
        .unwrap();
    sock
}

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

#[tokio::test]
async fn binding_and_rest_hmac_reject_expiry_and_wrong_secret() {
    let engine = bind().await;
    let cfg = engine.config();
    let sock = socket(cfg).await;
    let request = Message::builder_request(BINDING, MessageWriteVec::new()).finish();
    let reply = exchange(&sock, &request).await;
    let msg = Message::from_bytes(&reply).unwrap();
    assert_eq!(msg.class(), MessageClass::Success);
    assert_eq!(
        msg.transaction_id(),
        Message::from_bytes(&request).unwrap().transaction_id()
    );
    assert_eq!(
        msg.attribute::<XorMappedAddress>()
            .unwrap()
            .addr(msg.transaction_id()),
        sock.local_addr().unwrap()
    );
    for ttl in [0, 300] {
        let mut config = cfg.clone();
        if ttl != 0 {
            config.turn_secret = "different".into();
        }
        let sock = socket(&config).await;
        let auth = Auth::challenge(&sock, &config, ttl).await;
        let reply = exchange(&sock, &auth.allocate()).await;
        assert_eq!(
            Message::from_bytes(&reply).unwrap().class(),
            MessageClass::Error
        );
    }
}

// Build a real ICE check using the credentials from an actual SFU answer.
async fn ice_request(engine: &SfuEngine) -> (Vec<u8>, tokio::sync::mpsc::Receiver<Server>) {
    let mut rtc = Rtc::builder()
        .set_crypto_provider(Arc::new(rind_str0m::default_provider()))
        .build(Instant::now());
    let local = rtc.direct_api().local_ice_credentials().ufrag;
    let mut api = rtc.sdp_api();
    api.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
    let (offer, _) = api.apply().unwrap();
    let mut messages = engine.join("test", "guest").await.unwrap();
    engine
        .handle_signal(
            "guest",
            Client::SdpOffer {
                sdp: offer.to_sdp_string(),
            },
        )
        .await
        .unwrap();
    let Server::SdpAnswer { sdp } = messages.recv().await.unwrap() else {
        panic!()
    };
    let field = |prefix: &str| sdp.lines().find_map(|l| l.strip_prefix(prefix)).unwrap();
    let username = format!("{}:{}", field("a=ice-ufrag:"), local);
    let query = StunMessage::binding_request(&username, TransId::new(), true, 10, 1234, false);
    let mut buf = vec![0; 512];
    let size = query
        .to_bytes(
            Some(field("a=ice-pwd:").as_bytes()),
            &mut buf,
            |key, parts| {
                rind_str0m::default_provider()
                    .sha1_hmac_provider
                    .sha1_hmac(key, parts)
            },
        )
        .unwrap();
    buf.truncate(size);
    (buf, messages)
}

#[tokio::test]
async fn allocate_permission_send_indication_and_channel_data() {
    let engine = bind().await;
    let cfg = engine.config();
    let sock = socket(cfg).await;
    let auth = Auth::challenge(&sock, cfg, 300).await;
    let allocation = auth.success(&sock, auth.allocate()).await;
    let msg = Message::from_bytes(&allocation).unwrap();
    let relay = msg
        .attribute::<XorRelayedAddress>()
        .unwrap()
        .addr(msg.transaction_id());
    let target = SocketAddr::from((Ipv4Addr::LOCALHOST, cfg.udp_mux_port));
    let mut create = Message::builder_request(CREATE_PERMISSION, MessageWriteVec::new());
    create
        .add_attribute(&XorPeerAddress::new(target, create.transaction_id()))
        .unwrap();
    auth.success(&sock, auth.sign(create)).await;
    let (ice, _messages) = ice_request(&engine).await;
    let mut send = Message::builder_indication(SEND, MessageWriteVec::new());
    send.add_attribute(&XorPeerAddress::new(target, send.transaction_id()))
        .unwrap();
    send.add_attribute(&Data::new(&ice)).unwrap();
    let reply = exchange(&sock, &send.finish()).await;
    let msg = Message::from_bytes(&reply).unwrap();
    assert!(msg.has_method(DATA));
    let data = msg.attribute::<Data>().unwrap();
    let check = StunMessage::parse(data.data()).unwrap();
    assert!(check.is_successful_binding_response());
    assert_eq!(check.mapped_address(), Some(relay));
    let mut channel = Message::builder_request(CHANNEL_BIND, MessageWriteVec::new());
    channel.add_attribute(&ChannelNumber::new(0x4001)).unwrap();
    channel
        .add_attribute(&XorPeerAddress::new(target, channel.transaction_id()))
        .unwrap();
    auth.success(&sock, auth.sign(channel)).await;
    let mut frame = vec![0x40, 1];
    frame.extend_from_slice(&(ice.len() as u16).to_be_bytes());
    frame.extend_from_slice(&ice);
    let reply = exchange(&sock, &frame).await;
    assert_eq!(&reply[..2], &[0x40, 1]);
    let size = u16::from_be_bytes([reply[2], reply[3]]) as usize;
    assert_eq!(
        StunMessage::parse(&reply[4..4 + size])
            .unwrap()
            .mapped_address(),
        Some(relay)
    );
}

#[tokio::test]
async fn multi_ip_turn_uses_the_bound_control_port_and_probed_interface() {
    let engine = SfuEngine::bind(SfuConfig {
        advertised_ips: vec!["127.0.0.1".parse().unwrap(), "::1".parse().unwrap()],
        udp_mux_port: 0,
        ice_tcp_port: 0,
        stun_turn_port: 0,
        ..Default::default()
    })
    .await
    .unwrap();
    let cfg = engine.config();
    assert_ne!(cfg.stun_turn_port, 0);
    let ice = generate_turn_credentials(cfg, "guest", 300);
    assert_eq!(ice.urls.len(), 4);
    for &ip in &cfg.advertised_ips {
        let addr = SocketAddr::new(ip, cfg.stun_turn_port);
        assert!(ice.urls.contains(&format!("stun:{addr}")));
        assert!(ice.urls.contains(&format!("turn:{addr}?transport=udp")));
        let socket = UdpSocket::bind((ip, 0)).await.unwrap();
        socket.connect(addr).await.unwrap();
        let request = Message::builder_request(BINDING, MessageWriteVec::new()).finish();
        let reply = exchange(&socket, &request).await;
        let msg = Message::from_bytes(&reply).unwrap();
        assert_eq!(
            msg.attribute::<XorMappedAddress>()
                .unwrap()
                .addr(msg.transaction_id()),
            socket.local_addr().unwrap()
        );
        let _ = Auth::challenge(&socket, cfg, 300).await;
    }
}
