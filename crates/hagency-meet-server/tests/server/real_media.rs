//! Exercise the actual WS signaling and cascade adapters, including the UDP
//! legs on both sides. The subscriber has no publishing MIDs of its own.
use super::*;
use hagency_meet_sfu::fluxrtc_transport::str0m::{
    change::{SdpAnswer, SdpOffer, SdpPendingOffer},
    media::{Direction, MediaKind, Mid},
    net::{Protocol, Receive},
    rtp::RtpWrite,
    Candidate, Event, Input, Output, Rtc,
};
use std::time::Instant;
use tokio::net::UdpSocket;

struct Endpoint {
    socket: UdpSocket,
    rtc: Rtc,
}

impl Endpoint {
    async fn new() -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut cfg = Rtc::builder()
            .set_crypto_provider(Arc::new(
                hagency_meet_sfu::fluxrtc_transport::str0m::crypto::from_feature_flags(),
            ))
            .set_rtp_mode(true)
            .clear_codecs()
            .enable_opus(true, false);
        cfg.codec_config()
            .add_h264(108.into(), Some(109.into()), true, 0x42e033);
        let mut rtc = cfg.build(Instant::now());
        rtc.add_local_candidate(Candidate::host(socket.local_addr().unwrap(), "udp").unwrap())
            .unwrap();
        Self { socket, rtc }
    }

    async fn negotiate(&mut self, ws: &mut Ws, (offer, pending): (SdpOffer, SdpPendingOffer)) {
        send(ws, json!({"type":"sdp_offer","sdp":offer.to_sdp_string()})).await;
        let answer = event(ws, "sdp_answer").await;
        self.rtc
            .sdp_api()
            .accept_answer(
                pending,
                SdpAnswer::from_sdp_string(answer["sdp"].as_str().unwrap()).unwrap(),
            )
            .unwrap();
    }

    async fn drain(&mut self, received: &mut HashMap<Mid, (String, Vec<u8>)>) -> Instant {
        loop {
            match self.rtc.poll_output().unwrap() {
                Output::Transmit(tx) => {
                    self.socket
                        .send_to(&tx.contents, tx.destination)
                        .await
                        .unwrap();
                }
                Output::Timeout(at) => return at,
                Output::Event(Event::RtpPacket(p)) => {
                    let mid = self
                        .rtc
                        .direct_api()
                        .stream_rx(&p.header.ssrc)
                        .unwrap()
                        .mid();
                    let stream = self.rtc.media(mid).unwrap().stream_id();
                    received.insert(mid, (stream.into(), p.payload.to_vec()));
                }
                _ => {}
            }
        }
    }

    async fn input(&mut self, at: Instant) {
        let mut buf = [0; 2048];
        let input = tokio::select! {
            data=self.socket.recv_from(&mut buf)=>{
                let (n,source)=data.unwrap();
                let rx=Receive::new(Protocol::Udp,source,self.socket.local_addr().unwrap(),&buf[..n]).unwrap();
                Input::Receive(Instant::now(),rx)
            }
            _=tokio::time::sleep_until(at.into())=> Input::Timeout(Instant::now()),
        };
        self.rtc.handle_input(input).unwrap();
    }

    fn publish(&mut self, mid: Mid, pt: u8, seq: u64, bytes: &[u8]) {
        let ts = seq as u32 * if pt == 111 { 960 } else { 3000 };
        self.rtc
            .direct_api()
            .stream_tx_by_mid(mid, None)
            .unwrap()
            .write_rtp(
                RtpWrite::new(pt.into(), seq.into(), ts, Instant::now(), bytes.to_vec())
                    .marker(true),
            );
    }
}

pub(super) async fn exchange(cn_ws: &mut Ws, us_ws: &mut Ws, id: &str) {
    let mut cn = Endpoint::new().await;
    let mut us = Endpoint::new().await;
    let screen = format!("{id}-screen");
    let mut changes = cn.rtc.sdp_api();
    let mic = changes.add_media(
        MediaKind::Audio,
        Direction::SendOnly,
        Some(id.into()),
        None,
        None,
    );
    let slides = changes.add_media(
        MediaKind::Video,
        Direction::SendOnly,
        Some(screen.clone()),
        None,
        None,
    );
    let system = changes.add_media(
        MediaKind::Audio,
        Direction::SendOnly,
        Some(screen.clone()),
        None,
        None,
    );
    let offer = changes.apply().unwrap();
    cn.negotiate(cn_ws, offer).await;
    let mut changes = us.rtc.sdp_api();
    changes.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None);
    let offer = changes.apply().unwrap();
    us.negotiate(us_ws, offer).await;

    let mut received = HashMap::new();
    let mut ticker = tokio::time::interval(Duration::from_millis(30));
    let mut seq = 0;
    let mut offers = 0;
    let mut stopped = false;
    let mut retired = false;
    loop {
        let at = cn.drain(&mut HashMap::new()).await;
        let bt = us.drain(&mut received).await;
        if !stopped && received.len() == 3 {
            for expected in [
                (id.to_owned(), vec![0xf8, 0xff, 1]),
                (screen.clone(), vec![0xf8, 0xff, 2]),
                (screen.clone(), vec![0x65, 3]),
            ] {
                assert!(received.values().any(|v| v == &expected), "{received:?}");
            }
            let mut changes = cn.rtc.sdp_api();
            changes.stop_media(system);
            changes.stop_media(slides);
            let offer = changes.apply().unwrap();
            cn.negotiate(cn_ws, offer).await;
            stopped = true;
            continue;
        }
        if stopped
            && retired
            && received
                .values()
                .any(|(stream, p)| stream == id && p == &[0xf8, 0xff, 4])
        {
            return;
        }
        tokio::select! {
            _=cn.input(at)=>{}
            _=us.input(bt)=>{}
            msg=event(us_ws,"sdp_offer")=>{
                let sdp=msg["sdp"].as_str().unwrap();
                let answer=us.rtc.sdp_api().accept_offer(SdpOffer::from_sdp_string(sdp).unwrap()).unwrap();
                send(us_ws,json!({"type":"sdp_answer","sdp":answer.to_sdp_string()})).await;
                offers+=1;
                if offers==3 {
                    assert!(sdp.contains("a=content:slides"));
                    assert!(sdp.contains(&format!("a=msid:{id} ")));
                    assert_eq!(sdp.matches(&format!("a=msid:{screen} ")).count(),2);
                } else if stopped {
                    // The subscriber's recv-only bootstrap MID is also send-only
                    // at the SFU. Inspect only the three actual downlinks.
                    retired = received.iter().all(|(mid, (stream, _))| {
                        let section = sdp.split("\nm=").find(|s|
                            s.lines().any(|line| line.strip_prefix("a=mid:") == Some(&**mid))
                        ).unwrap();
                        section.contains(if stream == id {"a=sendonly"} else {"a=inactive"})
                    });
                }
            }
            _=ticker.tick(),if offers>=3 && cn.rtc.is_connected()=>{
                seq+=1;
                if !stopped {
                    cn.publish(mic,111,seq,&[0xf8,0xff,1]);
                    cn.publish(system,111,seq,&[0xf8,0xff,2]);
                    cn.publish(slides,108,seq,&[0x65,3]);
                } else if retired {
                    cn.publish(mic,111,seq,&[0xf8,0xff,4]);
                }
            }
        }
    }
}
