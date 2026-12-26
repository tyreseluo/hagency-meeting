//! UDP plus ICE-TCP active opens. Stream reads run independently from the
//! select loop so cancellation can never lose part of an RFC 4571 frame.
use std::{
    collections::HashMap,
    io,
    net::{IpAddr, SocketAddr},
    time::Duration,
};
use str0m::net::{Protocol, Transmit};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    sync::mpsc,
    time::timeout,
};

type Incoming = (SocketAddr, Vec<u8>);
pub(super) struct Transport {
    udp: UdpSocket,
    pub addr: SocketAddr,
    tcp: HashMap<SocketAddr, mpsc::Sender<Vec<u8>>>,
    incoming: mpsc::Receiver<Incoming>,
    sink: mpsc::Sender<Incoming>,
}
impl Transport {
    pub async fn bind(ip: IpAddr) -> io::Result<Self> {
        let udp = UdpSocket::bind((ip, 0)).await?;
        let addr = udp.local_addr()?;
        let (sink, incoming) = mpsc::channel(64);
        Ok(Self {
            udp,
            addr,
            tcp: HashMap::new(),
            sink,
            incoming,
        })
    }
    pub async fn send(&mut self, tx: Transmit) {
        let dest = tx.destination;
        match tx.proto {
            Protocol::Udp => {
                if let Err(err) = self.udp.send_to(&tx.contents, dest).await {
                    tracing::debug!(%err,"UDP candidate unavailable")
                }
            }
            Protocol::Tcp => {
                self.tcp.retain(|_, s| !s.is_closed());
                if self.tcp.len() >= 8 && !self.tcp.contains_key(&dest) {
                    return;
                }
                let sender = self.tcp.entry(dest).or_insert_with(|| {
                    let (tx, rx) = mpsc::channel(128);
                    let sink = self.sink.clone();
                    tokio::spawn(async move {
                        if let Err(err) = tcp_pump(dest, rx, sink).await {
                            tracing::debug!(%err,"ICE-TCP stream closed")
                        }
                    });
                    tx
                });
                let _ = sender.try_send(tx.contents.to_vec());
            }
            _ => {}
        }
    }
    pub async fn recv(
        &mut self,
        buf: &mut [u8; 65536],
    ) -> io::Result<(Protocol, SocketAddr, SocketAddr, usize)> {
        tokio::select! {
            udp=self.udp.recv_from(buf)=>{
                let (n,src)=udp?;
                Ok((Protocol::Udp,src,self.addr,n))
            }
            Some((src,bytes))=self.incoming.recv()=>{
                buf[..bytes.len()].copy_from_slice(&bytes);
                Ok((Protocol::Tcp,src,(self.addr.ip(),9).into(),bytes.len()))
            }
        }
    }
}

async fn tcp_pump(
    dest: SocketAddr,
    mut rx: mpsc::Receiver<Vec<u8>>,
    sink: mpsc::Sender<Incoming>,
) -> io::Result<()> {
    let socket = timeout(Duration::from_secs(4), TcpStream::connect(dest)).await??;
    socket.set_nodelay(true)?;
    let (mut reader, mut writer) = socket.into_split();
    let receive = async {
        loop {
            let len = reader.read_u16().await?;
            if len == 0 {
                continue;
            }
            let mut bytes = vec![0; usize::from(len)];
            reader.read_exact(&mut bytes).await?;
            if sink.send((dest, bytes)).await.is_err() {
                return Ok(());
            }
        }
    };
    let send = async {
        while let Some(bytes) = rx.recv().await {
            let Ok(len) = u16::try_from(bytes.len()) else {
                continue;
            };
            writer.write_u16(len).await?;
            writer.write_all(&bytes).await?;
        }
        Ok(())
    };
    tokio::select! {r=receive=>r,r=send=>r}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn tcp_roundtrip() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let remote = listener.local_addr().unwrap();
        let mut t = Transport::bind(remote.ip()).await.unwrap();
        t.send(Transmit {
            proto: Protocol::Tcp,
            source: (remote.ip(), 9).into(),
            destination: remote,
            contents: vec![1, 2, 3].into(),
        })
        .await;
        let (mut s, _) = listener.accept().await.unwrap();
        let mut b = [0; 5];
        s.read_exact(&mut b).await.unwrap();
        assert_eq!(b, [0, 3, 1, 2, 3]);
        s.write_all(&[0, 0, 0]).await.unwrap();
        s.write_all(&[2, 98, 99]).await.unwrap();
        let mut buf = [0; 65536];
        let (proto, src, dst, n) = timeout(Duration::from_secs(2), t.recv(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!((proto, src, dst.port(), n), (Protocol::Tcp, remote, 9, 2));
        assert_eq!(&buf[..2], &[98, 99])
    }
}
