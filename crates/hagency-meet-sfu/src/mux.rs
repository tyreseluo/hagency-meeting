//! UDP and passive ICE-TCP share an ICE-Lite router and deadline queue.
use crate::{
    invalid,
    media::{Id, Peer, Router},
    turn, Command, Request, SfuConfig, SfuEngine,
};
use hagency_meet_proto::ClientSignalMsg;
use std::{
    collections::{BTreeSet, HashMap},
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};
use str0m::{
    ice::StunMessage,
    net::{Protocol, Receive, Transmit},
    Input, Output,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::{broadcast, mpsc},
    task::JoinSet,
    time::{sleep_until, timeout},
};

fn socket(port: u16, dual: bool, kind: socket2::Type) -> io::Result<socket2::Socket> {
    let ip = if dual {
        IpAddr::V6(Ipv6Addr::UNSPECIFIED)
    } else {
        IpAddr::V4(Ipv4Addr::UNSPECIFIED)
    };
    let addr = socket2::SockAddr::from(SocketAddr::new(ip, port));
    let s = socket2::Socket::new(addr.domain(), kind, None)?;
    if dual {
        s.set_only_v6(false)?;
    }
    s.set_nonblocking(true)?;
    s.bind(&addr)?;
    Ok(s)
}

pub(crate) fn normalized(addr: SocketAddr) -> SocketAddr {
    SocketAddr::new(addr.ip().to_canonical(), addr.port())
}

pub(crate) fn wire(addr: SocketAddr, dual: bool) -> SocketAddr {
    match (addr.ip(), dual) {
        (IpAddr::V4(ip), true) => SocketAddr::new(ip.to_ipv6_mapped().into(), addr.port()),
        _ => addr,
    }
}

pub(crate) async fn bind(mut cfg: SfuConfig) -> io::Result<SfuEngine> {
    if cfg.advertised_ips.is_empty()
        || cfg
            .advertised_ips
            .iter()
            .any(|ip| ip.is_unspecified() || ip.is_multicast())
    {
        return Err(invalid("expected concrete ICE candidate addresses"));
    }
    if cfg.turn_secret.is_empty() {
        return Err(invalid("empty TURN secret"));
    }
    let dual = cfg.advertised_ips.iter().any(IpAddr::is_ipv6);
    let udp = UdpSocket::from_std(socket(cfg.udp_mux_port, dual, socket2::Type::DGRAM)?.into())?;
    let stun = UdpSocket::from_std(socket(cfg.stun_turn_port, dual, socket2::Type::DGRAM)?.into())?;
    let tcp = socket(cfg.ice_tcp_port, dual, socket2::Type::STREAM)?;
    tcp.listen(128)?;
    let listener = TcpListener::from_std(tcp.into())?;
    cfg.udp_mux_port = udp.local_addr()?.port();
    cfg.ice_tcp_port = listener.local_addr()?.port();
    cfg.stun_turn_port = stun.local_addr()?.port();
    let config = Arc::new(cfg);
    let (commands, rx) = mpsc::channel(256);
    let (audio, _) = broadcast::channel(512);
    let (demand, _) = broadcast::channel(128);
    let router = Router::new(audio.clone(), demand.clone());
    let mut mux = Mux {
        config: config.clone(),
        router,
        udp,
        dual,
        timers: BTreeSet::new(),
        ufrags: HashMap::new(),
        routes: HashMap::new(),
        writers: HashMap::new(),
    };
    tokio::spawn(async move {
        tokio::select! {
            _=turn::run(stun,mux.config.clone(),dual)=>tracing::error!("TURN listener stopped"),
            _=mux.run(listener,rx)=>{}
        }
    });
    Ok(SfuEngine {
        config,
        commands,
        audio,
        demand,
    })
}

type TcpPacket = (SocketAddr, SocketAddr, Vec<u8>);
struct Mux {
    config: Arc<SfuConfig>,
    router: Router,
    udp: UdpSocket,
    dual: bool,
    timers: BTreeSet<(Instant, Id)>,
    ufrags: HashMap<String, Id>,
    routes: HashMap<(Protocol, SocketAddr), Id>,
    writers: HashMap<SocketAddr, mpsc::Sender<Vec<u8>>>,
}

impl Mux {
    async fn run(&mut self, listener: TcpListener, mut rx: mpsc::Receiver<Request>) {
        let (tx, mut frames) = mpsc::channel::<TcpPacket>(512);
        let mut streams = JoinSet::new();
        let mut buf = vec![0; 65536];
        loop {
            while let Some(id) = self.router.dirty.iter().next().cloned() {
                self.router.dirty.remove(&id);
                if self.router.peers.contains_key(&id) {
                    self.drain(id).await;
                }
            }
            let next = self
                .timers
                .first()
                .map(|t| t.0)
                .unwrap_or_else(|| Instant::now() + Duration::from_secs(60));
            tokio::select! {
                req=rx.recv()=>{
                    let Some(req)=req else{return;};
                    let res=self.command(&req.id,req.room,req.command);
                    let _=req.result.send(res);
                }
                Ok((n,addr))=self.udp.recv_from(&mut buf)=>{
                    let addr=normalized(addr);
                    let ip=local_ip(&self.config,addr.ip());
                    self.receive(Protocol::Udp,addr,(ip,self.config.udp_mux_port).into(),&buf[..n]);
                }
                Ok((socket,addr))=listener.accept(),if streams.len()<1024=>{
                    let addr=normalized(addr);
                    if self.writers.contains_key(&addr){continue;}
                    let (out,packets)=mpsc::channel(128);
                    self.writers.insert(addr,out);
                    let tx=tx.clone();
                    streams.spawn(async move {let _=tcp_stream(socket,addr,tx,packets).await;addr});
                }
                Some(Ok(addr))=streams.join_next(),if !streams.is_empty()=>{
                    self.writers.remove(&addr);
                    self.routes.remove(&(Protocol::Tcp,addr));
                }
                Some((from,to,frame))=frames.recv()=>{
                    if self.writers.contains_key(&from){self.receive(Protocol::Tcp,from,to,&frame);}
                }
                _=sleep_until(next.into())=>{
                    let now=Instant::now();
                    while self.timers.first().is_some_and(|t|t.0<=now){
                        let (_,id)=self.timers.pop_first().unwrap();
                        if let Some(peer)=self.router.peers.get_mut(&id){
                            if peer.rtc.handle_input(Input::Timeout(now)).is_err(){peer.rtc.disconnect();}
                            self.router.dirty.insert(id);
                        }
                    }
                }
            }
        }
    }

    fn command(&mut self, id: &str, room: Option<String>, cmd: Command) -> io::Result<()> {
        if let Command::Join(code, tx) = cmd {
            if id.is_empty() || code.is_empty() {
                return Err(invalid("empty peer or meeting ID"));
            }
            if self.router.peers.contains_key(id) {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            let peer = Peer::new(&self.config, code.into(), tx)?;
            if self.ufrags.contains_key(&peer.ufrag) {
                return Err(io::Error::other("ICE username collision"));
            }
            let id: Id = id.into();
            self.ufrags.insert(peer.ufrag.clone(), id.clone());
            self.router.peers.insert(id, peer);
            return Ok(());
        }
        let Some((id, peer)) = self.router.peers.get_key_value(id) else {
            return Err(io::ErrorKind::NotFound.into());
        };
        if room.as_deref().is_some_and(|v| v != &*peer.room) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let room = peer.room.clone();
        let id = id.clone();
        let Command::Signal(msg) = cmd else {
            self.remove(&id);
            return Ok(());
        };
        if let ClientSignalMsg::SetSubscription { peer_id, .. } = &msg {
            if peer_id == id.as_ref()
                || !self
                    .router
                    .peers
                    .get(peer_id.as_str())
                    .is_some_and(|p| p.room == room)
            {
                return Err(invalid("publisher not in room"));
            }
        }
        let update = matches!(
            msg,
            ClientSignalMsg::SdpAnswer { .. } | ClientSignalMsg::SetSubscription { .. }
        );
        let peer = self.router.peers.get_mut(&id).unwrap();
        self.router.dirty.insert(id.clone());
        peer.signal(msg)?;
        let ufrag = peer.rtc.direct_api().local_ice_credentials().ufrag;
        if peer.ufrag != ufrag {
            self.ufrags.remove(&peer.ufrag);
            self.ufrags.insert(ufrag.clone(), id.clone());
            peer.ufrag = ufrag;
            self.routes.retain(|_, v| v != &id);
        }
        if update {
            self.router.reconcile(&room);
        }
        Ok(())
    }

    fn remove(&mut self, id: &Id) {
        let Some(peer) = self.router.peers.remove(id) else {
            return;
        };
        self.ufrags.remove(&peer.ufrag);
        self.routes.retain(|(proto, addr), v| {
            if v == id && *proto == Protocol::Tcp {
                self.writers.remove(addr);
            }
            v != id
        });
        if let Some(at) = peer.deadline {
            self.timers.remove(&(at, id.clone()));
        }
        for other in self.router.peers.values_mut() {
            other.forget(id);
        }
        self.router.reconcile(&peer.room);
    }

    fn receive(
        &mut self,
        proto: Protocol,
        source: SocketAddr,
        mut destination: SocketAddr,
        data: &[u8],
    ) {
        let key = (proto, source);
        let stun = data.starts_with(&[0, 1]);
        let id = if stun {
            let Ok(msg) = StunMessage::parse(data) else {
                return;
            };
            let Some((local, _)) = msg.split_username() else {
                return;
            };
            self.ufrags.get(local)
        } else {
            self.routes.get(&key)
        };
        let Some(id) = id.cloned() else {
            return;
        };
        let Some(peer) = self.router.peers.get_mut(&id) else {
            return;
        };
        if !self.config.advertised_ips.contains(&destination.ip()) {
            destination.set_ip(local_ip(&self.config, source.ip()));
        }
        let Ok(contents) = data.try_into() else {
            return;
        };
        let input = Input::Receive(
            Instant::now(),
            Receive {
                proto,
                source,
                destination,
                contents,
            },
        );
        // For an unknown tuple, accepts checks both ICE fragments and MESSAGE-INTEGRITY.
        if stun && !peer.rtc.accepts(&input) {
            return;
        }
        if peer.rtc.handle_input(input).is_ok() && stun {
            self.routes.insert(key, id.clone());
        }
        self.router.dirty.insert(id);
    }

    async fn drain(&mut self, id: Id) {
        let peer = self.router.peers.get_mut(&id).unwrap();
        if let Some(t) = peer.deadline.take() {
            self.timers.remove(&(t, id.clone()));
        }
        let room = peer.room.clone();
        let mut update = false;
        loop {
            let peer = self.router.peers.get_mut(&id).unwrap();
            if !peer.rtc.is_alive() || peer.signals.is_closed() {
                self.remove(&id);
                return;
            }
            match peer.rtc.poll_output() {
                Ok(Output::Timeout(t)) => {
                    self.timers.insert((t, id.clone()));
                    peer.deadline = Some(t);
                    break;
                }
                Ok(Output::Event(e)) => {
                    update |= self.router.event(&id, e);
                }
                Ok(Output::Transmit(packet)) => self.transmit(packet).await,
                Err(error) => {
                    tracing::warn!(%error,"WebRTC connection failed");
                    self.remove(&id);
                    return;
                }
            }
        }
        if update {
            self.router.reconcile(&room);
        }
    }

    async fn transmit(&self, packet: Transmit) {
        match packet.proto {
            Protocol::Udp => {
                let _ = self
                    .udp
                    .send_to(&packet.contents, wire(packet.destination, self.dual))
                    .await;
            }
            Protocol::Tcp => {
                if let Some(tx) = self.writers.get(&packet.destination) {
                    let _ = tx.try_send(packet.contents.into());
                }
            }
            _ => {}
        }
    }
}

// ICE-Lite uses one wildcard socket. Pick the most specific advertised path for
// the ICE pair, leaving source address selection on egress to the OS routing table.
pub(crate) fn local_ip(config: &SfuConfig, remote: IpAddr) -> IpAddr {
    *config
        .advertised_ips
        .iter()
        .max_by_key(|ip| match (**ip, remote) {
            (IpAddr::V4(a), IpAddr::V4(b)) => (a.to_bits() ^ b.to_bits()).leading_zeros() + 1,
            (IpAddr::V6(a), IpAddr::V6(b)) => (a.to_bits() ^ b.to_bits()).leading_zeros() + 1,
            _ => 0,
        })
        .unwrap()
}

// Separate reader and writer futures avoid cancelling a partial read_exact
// whenever an outbound frame arrives. A zero length is an RFC 4571 null frame.
async fn tcp_stream(
    socket: TcpStream,
    addr: SocketAddr,
    tx: mpsc::Sender<TcpPacket>,
    mut rx: mpsc::Receiver<Vec<u8>>,
) -> io::Result<()> {
    let local = normalized(socket.local_addr()?);
    socket.set_nodelay(true)?;
    let (mut read, mut write) = socket.into_split();
    let reader = async {
        loop {
            let n = timeout(Duration::from_secs(45), read.read_u16()).await??;
            if n == 0 {
                continue;
            }
            let mut buf = vec![0; n as usize];
            timeout(Duration::from_secs(15), read.read_exact(&mut buf)).await??;
            if tx.send((addr, local, buf)).await.is_err() {
                return Ok(());
            }
        }
    };
    let writer = async {
        while let Some(buf) = rx.recv().await {
            write
                .write_u16(u16::try_from(buf.len()).map_err(invalid)?)
                .await?;
            write.write_all(&buf).await?;
        }
        Ok(())
    };
    tokio::select! {res=reader=>res,res=writer=>res}
}
