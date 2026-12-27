use super::*;
use hagency_meet_proto::MediaTrackKind as Kind;
use hagency_meet_server::cascade::*;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};

#[derive(Debug, PartialEq)]
enum Seen {
    Active(String, bool),
    Track(String),
    Unpublish(String),
    Remove(String),
    Clear,
    Keyframe(String, CascadeKeyframeKind),
    Rtp(CascadeMediaPacket),
}
struct MockMediaCascadeBridge {
    rx: Mutex<Option<CascadeReceivers>>,
    control: mpsc::Sender<CascadeControlEvent>,
    audio: mpsc::Sender<CascadeMediaPacket>,
    video: mpsc::Sender<CascadeMediaPacket>,
    log: mpsc::UnboundedSender<Seen>,
}
struct Probe {
    bridge: Arc<MockMediaCascadeBridge>,
    events: mpsc::UnboundedReceiver<Seen>,
}
impl Probe {
    fn new() -> Self {
        let (control, c) = mpsc::channel(8);
        let (audio, a) = mpsc::channel(8);
        let (video, v) = mpsc::channel(8);
        let (log, events) = mpsc::unbounded_channel();
        let bridge = Arc::new(MockMediaCascadeBridge {
            rx: Mutex::new(Some(CascadeReceivers {
                control: c,
                audio: a,
                video: v,
            })),
            control,
            audio,
            video,
            log,
        });
        Self { bridge, events }
    }
    async fn expect(&mut self, expected: Seen) {
        let seen = timeout(Duration::from_secs(4), self.events.recv())
            .await
            .unwrap_or_else(|_| panic!("missing {expected:?}"));
        assert_eq!(seen, Some(expected));
    }
}
impl MockMediaCascadeBridge {
    fn seen(&self, s: Seen) -> BridgeResult<'_> {
        let _ = self.log.send(s);
        Box::pin(async { Ok(()) })
    }
}
impl MediaCascadeBridge for MockMediaCascadeBridge {
    fn take_cascade_receivers(&self) -> Option<CascadeReceivers> {
        self.rx.lock().unwrap().take()
    }
    fn set_room_cascade_active<'a>(&'a self, c: &'a str, active: bool) -> BridgeResult<'a> {
        self.seen(Seen::Active(c.into(), active))
    }
    fn upsert_remote_track<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        t: &'a str,
        _: Kind,
        _: u8,
    ) -> BridgeResult<'a> {
        self.seen(Seen::Track(t.into()))
    }
    fn remove_remote_track<'a>(&'a self, _: &'a str, _: &'a str, t: &'a str) -> BridgeResult<'a> {
        self.seen(Seen::Unpublish(t.into()))
    }
    fn remove_remote_peer<'a>(&'a self, _: &'a str, p: &'a str) -> BridgeResult<'a> {
        self.seen(Seen::Remove(p.into()))
    }
    fn clear_all_remote_cascades(&self) -> BridgeResult<'_> {
        self.seen(Seen::Clear)
    }
    fn request_local_keyframe<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        t: &'a str,
        d: CascadeKeyframeKind,
    ) -> BridgeResult<'a> {
        self.seen(Seen::Keyframe(t.into(), d))
    }
    fn inject_remote_rtp(&self, p: CascadeMediaPacket) -> BridgeResult<'_> {
        self.seen(Seen::Rtp(p))
    }
}

async fn region(id: &str, url: Option<String>, probe: &Probe) -> TestServer {
    TestServer::configured(tempfile::tempdir().unwrap(),None,|cfg,base|{
        cfg.meet_public_base_url="https://meeting.hagency.org/".parse().unwrap();
        cfg.meet_ws_public_url=Some(format!("{}/api/v1/ws",base.replace("http","ws")).parse().unwrap());
        cfg.meet_node_id=id.into();
        cfg.meet_node_label=id.into();
        cfg.meet_region_edges=Some("cn-chengdu|中国西南|https://8.137.186.63/,us-west|北美美西|https://us-west.meeting.hagency.org".into());
        cfg.meet_peer_cascade_urls=url;
        cfg.set_cascade_bridge(probe.bridge.clone());
    }).await
}

struct Pair {
    cn: TestServer,
    us: TestServer,
    left: Probe,
    right: Probe,
    proxy: JoinHandle<()>,
    cut: watch::Sender<()>,
}
impl Drop for Pair {
    fn drop(&mut self) {
        self.proxy.abort();
    }
}
impl Pair {
    async fn start() -> Self {
        let left = Probe::new();
        let right = Probe::new();
        let cn = region("cn-chengdu", None, &left).await;
        // Seed before dialing to verify initial snapshot and wait for control readiness.
        let (_, seed, _) = cn.room_with_end(Some(4102444800000)).await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/api/v1/cascade", listener.local_addr().unwrap());
        let dest: SocketAddr = cn.base.trim_start_matches("http://").parse().unwrap();
        let (cut, _) = watch::channel(());
        let stop = cut.clone();
        let proxy = tokio::spawn(async move {
            while let Ok((mut a, _)) = listener.accept().await {
                let mut b = TcpStream::connect(dest).await.unwrap();
                let mut reset = stop.subscribe();
                tokio::spawn(async move {
                    tokio::select! {_=reset.changed()=>{},_=tokio::io::copy_bidirectional(&mut a,&mut b)=>{}}
                });
            }
        });
        let us = region("us-west", Some(url), &right).await;
        timeout(Duration::from_secs(4), async {
            while us.get(MEET).await[0]["meeting_code"] != seed["meeting_code"] {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        Self {
            cn,
            us,
            left,
            right,
            proxy,
            cut,
        }
    }

    async fn clients(&self) -> (String, Value, Value, Value, Ws, Ws) {
        let (path, room, host) = self.cn.room().await;
        let guest = self
            .us
            .post(
                &format!("{path}/join-guest"),
                json!({"display_name":"Bob","passcode":"003210"}),
            )
            .await;
        assert_eq!(
            room["join_url"],
            format!(
                "https://meeting.hagency.org/j/{}",
                room["meeting_code"].as_str().unwrap()
            )
        );
        assert_eq!(guest["meeting"]["join_url"], room["join_url"]);
        assert_eq!(
            guest["ws_url"],
            format!("{}/api/v1/ws", self.us.base.replace("http", "ws"))
        );
        let mut a = self.cn.ws(&host["session_ticket"], false).await;
        event(&mut a, "welcome").await;
        timeout(Duration::from_secs(4), async {
            while self.us.get(&format!("{path}/preview")).await["participant_count"] != 1 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let mut b = self.us.ws(&guest["session_ticket"], false).await;
        let roster = event(&mut b, "welcome").await["participants"].clone();
        assert_eq!(roster.as_array().unwrap().len(), 2);
        assert!(roster
            .as_array()
            .unwrap()
            .contains(&host["self_participant"]));
        assert_eq!(
            event(&mut a, "peer_joined").await["participant"],
            guest["self_participant"]
        );
        assert_eq!(
            self.cn.get(&format!("{path}/preview")).await["participant_count"],
            2
        );
        (path, room, host, guest, a, b)
    }
}

#[tokio::test]
async fn directory_and_immediate_join_chat_claim_and_end() {
    let pair = Pair::start().await;
    let directory = pair.cn.get("/api/v1/regions").await;
    assert_eq!(
        directory["canonical_base_url"],
        "https://meeting.hagency.org"
    );
    assert_eq!(directory["current_node_id"], "cn-chengdu");
    assert_eq!(
        directory["edges"][0],
        json!({"id":"cn-chengdu","label":"中国西南","api_base_url":"https://8.137.186.63"})
    );
    assert_eq!(
        pair.us.get("/api/v1/regions").await["edges"],
        directory["edges"]
    );
    let (path, room, host, guest, mut a, mut b) = pair.clients().await;
    for text in ["早上好", "Hello"] {
        let (from, to) = if text == "Hello" {
            (&mut b, &mut a)
        } else {
            (&mut a, &mut b)
        };
        send(from, json!({"type":"chat_message","text":text})).await;
        assert_eq!(event(to, "chat_broadcast").await["text"], text);
        assert_eq!(event(from, "chat_broadcast").await["text"], text);
    }
    send(
        &mut b,
        json!({"type":"update_personal_agents","agents":["Agent"]}),
    )
    .await;
    assert_eq!(
        event(&mut a, "peer_agents_updated").await["personal_agent_count"],
        1
    );
    send(
        &mut a,
        json!({"type":"set_recording_state","recording":true}),
    )
    .await;
    assert_eq!(
        event(&mut b, "recording_state_changed").await["by_name"],
        "Host"
    );
    let id = &guest["self_participant"]["peer_id"];
    send(&mut b,json!({"type":"update_media_state","audio_muted":false,"video_muted":true,"screen_sharing":false})).await;
    for ws in [&mut a, &mut b] {
        assert_eq!(event(ws, "peer_media_updated").await["audio_muted"], false);
    }
    pair.cn
        .control(
            &path,
            &host,
            json!({"action":"mute_peer","peer_id":id}),
            200,
        )
        .await;
    assert_eq!(
        event(&mut b, "peer_media_updated").await["audio_muted"],
        true
    );
    pair.cn
        .control(
            &path,
            &host,
            json!({"action":"mute_all","allow_self_unmute":false}),
            200,
        )
        .await;
    assert_eq!(
        event(&mut b, "peer_media_updated").await["unmute_blocked"],
        true
    );
    send(
        &mut b,
        json!({"type":"claim_host","host_passcode":room["host_passcode"]}),
    )
    .await;
    assert_eq!(event(&mut b, "host_claim_result").await["approved"], true);
    assert_eq!(event(&mut a, "peer_role_updated").await["role"], "co_host");
    assert_eq!(event(&mut a, "peer_role_updated").await["role"], "host");
    pair.us
        .control(
            &path,
            &guest,
            json!({"action":"set_locked","locked":true}),
            200,
        )
        .await;
    while event(&mut a, "host_control_applied").await["command"]["action"] != "set_locked" {}
    assert_eq!(
        pair.cn.get(&format!("{path}/preview")).await["locked"],
        true
    );
    pair.us
        .control(&path, &guest, json!({"action":"end_meeting_for_all"}), 200)
        .await;
    for ws in [&mut a, &mut b] {
        assert_eq!(event(ws, "meeting_ended").await["reason"], "host_ended");
    }
    for s in [&pair.cn, &pair.us] {
        assert_eq!(
            s.http
                .get(format!("{}{path}/preview", s.base))
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
    }
}

#[tokio::test]
async fn screen_handoff_preemption_and_bans() {
    let pair = Pair::start().await;
    let (path, _, host, guest, mut a, mut b) = pair.clients().await;
    let aid = &host["self_participant"]["peer_id"];
    let bid = &guest["self_participant"]["peer_id"];
    share(&mut a, true).await;
    assert_screen(&mut b, aid, true).await;
    let request = request_handoff(&mut b, &mut a).await;
    respond(&mut a, &request, true).await;
    assert_grant(&mut b, &request).await;
    share(&mut b, true).await;
    assert_screen(&mut a, aid, false).await;
    assert_screen(&mut a, bid, true).await;
    assert_screen(&mut b, bid, true).await;
    share(&mut a, true).await;
    assert_screen(&mut b, bid, false).await;
    assert_screen(&mut b, aid, true).await;
    for enabled in [true, false] {
        pair.cn
            .control(
                &path,
                &host,
                json!({"action":"set_co_host","peer_id":bid,"is_cohost":enabled}),
                200,
            )
            .await;
        assert_eq!(
            event(&mut a, "peer_role_updated").await["role"],
            if enabled { "co_host" } else { "guest" }
        );
    }
    pair.cn
        .control(
            &path,
            &host,
            json!({"action":"kick_peer","peer_id":bid,"ban_rejoin":true}),
            200,
        )
        .await;
    assert_eq!(event(&mut a, "peer_left").await["peer_id"], *bid);
    for s in [&pair.cn, &pair.us] {
        s.status(
            &format!("{path}/join-guest"),
            json!({"display_name":"Bob","passcode":"003210"}),
            403,
        )
        .await;
    }
}

async fn media_round_trip(from: &mut Probe, to: &mut Probe, code: &str, id: &str) {
    for (kind, codec, track) in [
        (Kind::Audio, 0, "a"),
        (Kind::Camera, 4, "v"),
        (Kind::ScreenShare, 5, "s"),
    ] {
        let meta = CascadeTrackMeta {
            meeting_code: code.into(),
            peer_id: id.into(),
            track_id: track.into(),
            kind,
            codec,
        };
        from.bridge
            .control
            .send(CascadeControlEvent::LocalTrackPublished(meta))
            .await
            .unwrap();
        to.expect(Seen::Track(track.into())).await;
        let pkt = CascadeMediaPacket {
            meeting_code: code.into(),
            peer_id: id.into(),
            track_id: track.into(),
            kind,
            codec,
            pt: 111,
            marker: true,
            seq_no: u64::MAX - 1,
            rtp_timestamp: 33,
            ssrc: 42,
            audio_level: Some(-21),
            voice_activity: Some(false),
            video_orientation: Some(3),
            is_presentation: kind == Kind::ScreenShare,
            payload: vec![0xfa; 20_000].into(),
        };
        let lane = if kind == Kind::Audio {
            &from.bridge.audio
        } else {
            &from.bridge.video
        };
        lane.send(pkt.clone()).await.unwrap();
        to.expect(Seen::Rtp(pkt)).await;
        if kind != Kind::Audio {
            to.bridge
                .control
                .send(CascadeControlEvent::RemoteKeyframeNeeded {
                    meeting_code: code.into(),
                    peer_id: id.into(),
                    track_id: track.into(),
                    demand: CascadeKeyframeKind::Pli,
                })
                .await
                .unwrap();
            from.expect(Seen::Keyframe(track.into(), CascadeKeyframeKind::Pli))
                .await;
        }
        from.bridge
            .control
            .send(CascadeControlEvent::LocalTrackUnpublished {
                meeting_code: code.into(),
                peer_id: id.into(),
                track_id: track.into(),
            })
            .await
            .unwrap();
        to.expect(Seen::Unpublish(track.into())).await;
    }
}

#[tokio::test]
async fn dual_lane_rtp_pli_disconnect_and_resync() {
    let mut pair = Pair::start().await;
    let (path, room, host, guest, mut a, mut b) = pair.clients().await;
    let code = room["meeting_code"].as_str().unwrap();
    let aid = host["self_participant"]["peer_id"].as_str().unwrap();
    let bid = guest["self_participant"]["peer_id"].as_str().unwrap();
    for probe in [&mut pair.left, &mut pair.right] {
        probe.expect(Seen::Active(code.into(), true)).await;
    }
    media_round_trip(&mut pair.left, &mut pair.right, code, aid).await;
    media_round_trip(&mut pair.right, &mut pair.left, code, bid).await;
    send(
        &mut b,
        json!({"type":"set_recording_state","recording":true}),
    )
    .await;
    assert_eq!(
        event(&mut a, "recording_state_changed").await["recording_active"],
        true
    );
    pair.cut.send_replace(());
    for (ws, probe, id) in [
        (&mut a, &mut pair.left, bid),
        (&mut b, &mut pair.right, aid),
    ] {
        assert_eq!(event(ws, "peer_left").await["peer_id"], id);
        probe.expect(Seen::Remove(id.into())).await;
        probe.expect(Seen::Active(code.into(), false)).await;
        probe.expect(Seen::Clear).await;
    }
    assert_eq!(
        event(&mut a, "recording_state_changed").await["recording_active"],
        false
    );
    for (ws, probe, id) in [
        (&mut a, &mut pair.left, bid),
        (&mut b, &mut pair.right, aid),
    ] {
        assert_eq!(event(ws, "peer_joined").await["participant"]["peer_id"], id);
        probe.expect(Seen::Active(code.into(), true)).await;
    }
    assert_eq!(
        event(&mut a, "recording_state_changed").await["recording_active"],
        true
    );
    assert_eq!(
        pair.cn.get(&format!("{path}/preview")).await["participant_count"],
        2
    );
    media_round_trip(&mut pair.left, &mut pair.right, code, aid).await;
}

#[tokio::test]
async fn authentication_freshness_self_and_replay() {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use hmac::{Hmac, Mac};
    let server = TestServer::new().await;
    let d = server.get("/api/v1/regions").await;
    assert_eq!(
        d["edges"],
        json!([{"id":"default","label":"Default","api_base_url":server.base}])
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let make = |node: &str, ts: u128, key: &str| {
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key.as_bytes()).unwrap();
        mac.update(format!("cascade:{node}:video:{ts}:nonce").as_bytes());
        let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        format!(
            "{}/api/v1/cascade?node_id={node}&lane=video&ts_ms={ts}&nonce=nonce&sig={sig}",
            server.base.replace("http", "ws")
        )
    };
    for url in [
        make("default", now, KEY),
        make("us", now - 61000, KEY),
        make("us", now, "wrong"),
    ] {
        assert!(connect_async(url).await.is_err());
    }
    let url = make("us", now, KEY);
    let (_lane, response) = connect_async(&url).await.unwrap();
    assert_eq!(response.headers()["x-cascade-node"], "default");
    assert!(connect_async(url).await.is_err());
}

#[tokio::test]
async fn remote_lobby_decision_delivers_ticket_only_on_guest_node() {
    let pair = Pair::start().await;
    let (path, _, host, _, mut a, mut b) = pair.clients().await;
    pair.cn
        .control(
            &path,
            &host,
            json!({"action":"set_waiting_room","enabled":true}),
            200,
        )
        .await;
    event(&mut b, "host_control_applied").await;
    let join = pair
        .us
        .post(
            &format!("{path}/join-guest"),
            json!({"display_name":"Cara","passcode":"003210"}),
        )
        .await;
    assert_eq!(join["state"], "waiting");
    let mut lobby = pair.us.ws(&join["wait_ticket"], true).await;
    assert_eq!(
        event(&mut a, "waiting_guest_arrived").await["wait_id"],
        join["wait_id"]
    );
    pair.cn
        .control(
            &path,
            &host,
            json!({"action":"admit_waiting","wait_id":join["wait_id"]}),
            200,
        )
        .await;
    let decision = event(&mut lobby, "waiting_room_decision").await;
    assert_eq!(decision["admitted"], true);
    let mut c = pair.us.ws(&decision["session_ticket"], false).await;
    assert_eq!(
        event(&mut c, "welcome").await["meeting"]["participant_count"],
        3
    );
    assert_eq!(
        event(&mut a, "peer_joined").await["participant"]["display_name"],
        "Cara"
    );
}

async fn control_lane(server: &TestServer) -> Ws {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use hmac::{Hmac, Mac};
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(KEY.as_bytes()).unwrap();
    mac.update(format!("cascade:relay:control_audio:{ts}:nonce").as_bytes());
    let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    let url = format!(
        "{}/api/v1/cascade?node_id=relay&lane=control_audio&ts_ms={ts}&nonce=nonce&sig={sig}",
        server.base.replace("http", "ws")
    );
    connect_async(url).await.unwrap().0
}

async fn frame(ws: &mut Ws) -> Value {
    timeout(Duration::from_secs(3), async {
        while let Some(Ok(msg)) = ws.next().await {
            if let Message::Text(t) = msg {
                return serde_json::from_str(&t).unwrap();
            }
        }
        panic!("cascade closed")
    })
    .await
    .unwrap()
}

// Hold back the normal snapshot so only an on-demand fetch can satisfy preview.
#[tokio::test]
async fn fetch_on_cache_miss_persists_only_verifiers() {
    let cn = TestServer::new().await;
    let us = TestServer::new().await;
    let (path, m, _) = cn.room_with_end(Some(4102444800000)).await;
    let mut source = control_lane(&cn).await;
    let snapshot = frame(&mut source).await;
    let state = &snapshot["Snapshot"];
    assert_eq!(state["record"]["info"]["meeting_id"], m["meeting_id"]);
    for field in ["passcode", "host_passcode", "pwd_token"] {
        assert!(state["record"]["info"][field].is_null());
    }
    let mut target = control_lane(&us).await;
    let (_, seed, _) = us.room_with_end(Some(4102444800000)).await;
    let initial = frame(&mut target).await;
    assert!(initial
        .to_string()
        .contains(seed["meeting_id"].as_str().unwrap()));
    let fetch = async {
        let req = frame(&mut target).await;
        let ask = &req["FetchRoomRequest"];
        assert_eq!(ask["code"], m["meeting_code"]);
        send(
            &mut target,
            json!({"FetchRoomResponse":{"req_id":ask["req_id"],"state":state}}),
        )
        .await;
    };
    let preview = format!("{path}/preview");
    let (_, result) = tokio::join!(fetch, us.get(&preview));
    assert_eq!(result["meeting_code"], m["meeting_code"]);
    drop(target);
    let us = us.restart().await;
    let body = json!({"display_name":"Bob","passcode":"003210"});
    let guest = us.post(&format!("{path}/join-guest"), body).await;
    assert_eq!(guest["meeting"]["meeting_id"], m["meeting_id"]);
    let mut ws = us.ws(&guest["session_ticket"], false).await;
    event(&mut ws, "welcome").await;
    send(
        &mut ws,
        json!({"type":"claim_host","host_passcode":m["host_passcode"]}),
    )
    .await;
    assert_eq!(event(&mut ws, "host_claim_result").await["approved"], true);
}

#[tokio::test]
async fn rejects_malformed_region_endpoints() {
    for bad in [
        "ftp://node",
        "https://user:pass@node",
        "https://node?q=1",
        "https://node/#frag",
    ] {
        let mut cfg = Config::parse_from(["test", "--meet-hmac-secret", KEY]);
        cfg.meet_region_edges = Some(format!("bad|Bad|{bad}"));
        assert!(router(cfg).await.is_err());
    }
}

#[cfg(feature = "sfu")]
#[tokio::test]
async fn real_sfu_engine_cascades_tracks_and_rtp_across_two_servers() {
    let cn = TestServer::configured(tempfile::tempdir().unwrap(), None, |cfg, base| {
        cfg.meet_public_base_url = "https://meeting.hagency.org".parse().unwrap();
        cfg.meet_ws_public_url = Some(
            format!("{}/api/v1/ws", base.replace("http", "ws"))
                .parse()
                .unwrap(),
        );
        cfg.meet_node_id = "cn-chengdu".into();
        cfg.meet_node_label = "中国西南".into();
    })
    .await;
    let cascade_url = format!("{}/api/v1/cascade", cn.base.replace("http", "ws"));
    let us = TestServer::configured(tempfile::tempdir().unwrap(), None, |cfg, base| {
        cfg.meet_public_base_url = "https://meeting.hagency.org".parse().unwrap();
        cfg.meet_ws_public_url = Some(
            format!("{}/api/v1/ws", base.replace("http", "ws"))
                .parse()
                .unwrap(),
        );
        cfg.meet_node_id = "us-west".into();
        cfg.meet_node_label = "北美美西".into();
        cfg.meet_peer_cascade_urls = Some(cascade_url);
    })
    .await;

    let (path, m, host) = cn.room_with_end(Some(4102444800000)).await;
    assert_eq!(
        m["join_url"],
        format!(
            "https://meeting.hagency.org/j/{}",
            m["meeting_code"].as_str().unwrap()
        )
    );
    let mut cn_ws = cn.ws(&host["session_ticket"], false).await;
    let cn_welcome = event(&mut cn_ws, "welcome").await;
    let cn_peer_id = cn_welcome["self_peer_id"].as_str().unwrap().to_owned();

    // Join the exact same meeting on the US-West server using the 6-digit PIN.
    let us_join = timeout(Duration::from_secs(5), async {
        loop {
            let resp = us
                .http
                .post(format!("{}{path}/join-guest", us.base))
                .json(&json!({"display_name":"US Colleague","passcode":"003210"}))
                .send()
                .await
                .unwrap();
            if resp.status() == StatusCode::OK {
                return resp.json::<Value>().await.unwrap();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    let mut us_ws = us.ws(&us_join["session_ticket"], false).await;
    let us_welcome = event(&mut us_ws, "welcome").await;
    assert_eq!(us_welcome["meeting"]["participant_count"], 2);
    let _ = event(&mut cn_ws, "peer_joined").await;

    // Publish an audio track on Chengdu SFU via SDP offer and verify US-West SFU
    // automatically offers `a=msid:<cn_peer_id>` to the US colleague!
    use hagency_meet_sfu::{
        fluxrtc_proto::PeerKey,
        fluxrtc_transport::{
            str0m::media::{Direction, MediaKind},
            Peer,
        },
    };
    let now = std::time::Instant::now();
    let mut cn_rtc = Peer::new(PeerKey::new(1, 1), false, false, now).unwrap();
    let (_cn_mid, offer_sdp) = cn_rtc
        .offer(MediaKind::Audio, Direction::SendOnly, cn_peer_id.clone())
        .unwrap();
    send(&mut cn_ws, json!({"type":"sdp_offer","sdp":offer_sdp})).await;
    let ans = event(&mut cn_ws, "sdp_answer").await;
    cn_rtc.accept(ans["sdp"].as_str().unwrap()).unwrap();

    // US-West peer negotiates an initial recv transceiver so its SFU session is active,
    // or receives the cascaded track offer once connected.
    let mut us_rtc = Peer::new(PeerKey::new(2, 1), false, false, now).unwrap();
    let (_, us_init_sdp) = us_rtc
        .offer(
            MediaKind::Audio,
            Direction::SendOnly,
            us_welcome["self_peer_id"].as_str().unwrap().into(),
        )
        .unwrap();
    send(&mut us_ws, json!({"type":"sdp_offer","sdp":us_init_sdp})).await;
    let us_ans = event(&mut us_ws, "sdp_answer").await;
    us_rtc.accept(us_ans["sdp"].as_str().unwrap()).unwrap();
}
