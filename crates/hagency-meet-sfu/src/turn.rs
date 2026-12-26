//! RFC 5389 and TURN over UDP. Each control tuple owns a separate sans-I/O
//! server so expired REST credentials, nonces and permissions die together.
use crate::{
    mux::{local_ip, normalized, packet_queue, wire},
    SfuConfig,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use hagency_meet_proto::IceServerConfig;
use hmac::{Hmac, Mac};
use sha1::Sha1;
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{net::UdpSocket, sync::mpsc, task::JoinSet, time::interval};
use turn_server_proto::{
    api::{SocketAllocateError, Transmit, TurnServerApi, TurnServerPollRet as Poll},
    server::TurnServer,
    types::{
        stun::{attribute::Username, message::Message},
        AddressFamily, Instant as TurnTime,
        TransportType::Udp,
    },
};

fn unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn password(secret: &str, username: &str) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret.as_bytes())
        .expect("HMAC accepts arbitrary length keys");
    mac.update(username.as_bytes());
    STANDARD.encode(mac.finalize().into_bytes())
}

/// TURN REST convention: base64(HMAC-SHA1(secret, "expiry:peer_id")).
pub fn generate_turn_credentials(
    config: &SfuConfig,
    peer_id: &str,
    ttl_secs: u64,
) -> IceServerConfig {
    let username = format!("{}:{}", unix().saturating_add(ttl_secs), peer_id);
    let credential = password(&config.turn_secret, &username);
    let urls = config
        .advertised_ips
        .iter()
        .flat_map(|ip| {
            let addr = SocketAddr::new(*ip, config.stun_turn_port);
            [format!("stun:{addr}"), format!("turn:{addr}?transport=udp")]
        })
        .collect();
    IceServerConfig {
        urls,
        username: Some(username),
        credential: Some(credential),
    }
}

const REALM: &str = "meet.hagency.org";

pub(crate) async fn run(socket: UdpSocket, cfg: Arc<SfuConfig>, dual: bool) {
    let socket = Arc::new(socket);
    let mut sessions = JoinSet::new();
    let mut clients = HashMap::<SocketAddr, mpsc::Sender<Vec<u8>>>::new();
    let mut buf = vec![0; 65536];
    let mut binding = TurnServer::new(Udp, socket.local_addr().unwrap(), REALM.into());
    let start = Instant::now();
    loop {
        tokio::select! {
            Some(Ok(addr))=sessions.join_next(),if !sessions.is_empty()=>{clients.remove(&addr);}
            Ok((len,from))=socket.recv_from(&mut buf)=>{
                let src=normalized(from);
                let bytes=&buf[..len];
                if bytes.starts_with(&[0,1]){
                    let tx=Transmit::new(bytes,Udp,src,binding.listen_address());
                    if let Some(reply)=binding.recv(tx,TurnTime::ZERO+start.elapsed()){
                        let _=socket.send_to(&reply.build().data,from).await;
                    }
                    continue;
                }
                if let Some(tx)=clients.get(&src){
                    if let Err(mpsc::error::TrySendError::Full(_))=tx.try_send(bytes.to_vec()){
                        tracing::warn!("TURN relay queue full, dropping packet");
                    }
                }else if sessions.len()<1024 && bytes.starts_with(&[0,3]) && Message::from_bytes(bytes).is_ok(){
                    let (tx,rx)=packet_queue();
                    let _=tx.try_send(bytes.to_vec());
                    clients.insert(src,tx);
                    let socket=socket.clone();
                    let cfg=cfg.clone();
                    sessions.spawn(async move {
                        session(socket,cfg,src,dual,rx).await;
                        src
                    });
                }
            }
        }
    }
}

struct Relay {
    socket: UdpSocket,
    advertised: SocketAddr,
}

impl Relay {
    async fn allocate(ip: IpAddr, family: AddressFamily) -> Result<Self, SocketAllocateError> {
        if (family == AddressFamily::IPV4) != ip.is_ipv4() {
            return Err(SocketAllocateError::AddressFamilyNotSupported);
        }
        let any = if ip.is_ipv4() {
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        } else {
            IpAddr::V6(Ipv6Addr::UNSPECIFIED)
        };
        let socket = UdpSocket::bind((any, 0))
            .await
            .map_err(|_| SocketAllocateError::InsufficientCapacity)?;
        let port = socket
            .local_addr()
            .map_err(|_| SocketAllocateError::InsufficientCapacity)?
            .port();
        Ok(Self {
            socket,
            advertised: SocketAddr::new(ip, port),
        })
    }
}

async fn session(
    control: Arc<UdpSocket>,
    cfg: Arc<SfuConfig>,
    client: SocketAddr,
    dual: bool,
    mut rx: mpsc::Receiver<Vec<u8>>,
) {
    let ip = local_ip(&cfg, client.ip());
    let local = SocketAddr::new(ip, cfg.stun_turn_port);
    let mut server = TurnServer::new(Udp, local, REALM.into());
    let mut relay: Option<Relay> = None;
    let mut buf = Vec::new();
    let mut tick = interval(Duration::from_secs(1));
    let start = Instant::now();
    let mut expires = None;
    loop {
        let input = tokio::select! {
            _=tick.tick()=>None,
            Some(data)=rx.recv()=>{
                if expires.is_none(){
                    if let Ok(msg)=Message::from_bytes(&data){
                        if let Ok(user)=msg.attribute::<Username>(){
                            let name=user.username();
                            if let Some((stamp,_))=name.split_once(':'){
                                if let Ok(end)=stamp.parse::<u64>(){
                                    if end>unix(){
                                        server.add_user(name.into(),password(&cfg.turn_secret,name));
                                        expires=Some(end);
                                    }
                                }
                            }
                        }
                    }
                }
                Some(Transmit::new(data,Udp,client,local))
            }
            Ok((n,peer))=async{relay.as_ref().unwrap().socket.recv_from(&mut buf).await},if relay.is_some()=>{
                Some(Transmit::new(buf[..n].to_vec(),Udp,peer,relay.as_ref().unwrap().advertised))
            }
        };
        if expires.is_some_and(|end| end <= unix())
            || (relay.is_none() && start.elapsed() > Duration::from_secs(20))
        {
            return;
        }
        let now = TurnTime::ZERO + start.elapsed();
        if let Some(tx) = input
            .and_then(|input| server.recv(input, now))
            .map(|tx| tx.build())
        {
            if tx.from == local && tx.to == client {
                let _ = control.send_to(&tx.data, wire(client, dual)).await;
            } else if let Some(r) = &relay {
                // This embedded relay only serves the SFU. Even an authenticated
                // guest cannot use it to reach another port or an internal host.
                if tx.from == r.advertised
                    && tx.to.port() == cfg.udp_mux_port
                    && cfg.advertised_ips.contains(&tx.to.ip())
                {
                    let _ = r.socket.send_to(&tx.data, tx.to).await;
                }
            }
        }
        loop {
            match server.poll(now) {
                Poll::AllocateSocket {
                    transport,
                    listen_addr,
                    client_addr,
                    allocation_transport,
                    family,
                } => {
                    let answer =
                        if allocation_transport != Udp || relay.is_some() || expires.is_none() {
                            Err(SocketAllocateError::InsufficientCapacity)
                        } else {
                            Relay::allocate(ip, family).await.map(|r| {
                                let addr = r.advertised;
                                buf.resize(65536, 0);
                                relay = Some(r);
                                addr
                            })
                        };
                    server.allocated_socket(
                        transport,
                        listen_addr,
                        client_addr,
                        allocation_transport,
                        family,
                        answer,
                        now,
                    );
                }
                Poll::WaitUntil(_) => break,
                _ => return,
            }
        }
        while let Some(tx) = server.poll_transmit(now) {
            if tx.to == client {
                let _ = control.send_to(&tx.data, wire(client, dual)).await;
            }
        }
    }
}
