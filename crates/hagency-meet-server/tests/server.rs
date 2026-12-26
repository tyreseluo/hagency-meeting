use axum::{extract::Query, http::StatusCode, routing::get, Json, Router};
use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use hagency_meet_proto::{JoinMeetingOutcome, MeetingCode};
use hagency_meet_server::{router, Config};
use reqwest::Client;
use serde_json::{json, Value};
use std::{collections::HashMap, net::SocketAddr, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    task::JoinHandle,
    time::timeout,
};
use tokio_tungstenite::{connect_async, tungstenite::Message, MaybeTlsStream, WebSocketStream};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;
const MEET: &str = "/api/v1/meetings";
const KEY: &str = "test-secret-of-at-least-32-bytes-long";

struct TestServer {
    dir: tempfile::TempDir,
    http: Client,
    base: String,
    task: JoinHandle<()>,
}
impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort()
    }
}
impl TestServer {
    async fn new() -> Self {
        Self::start(tempfile::tempdir().unwrap(), None).await
    }
    async fn start(dir: tempfile::TempDir, homeserver: Option<String>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let mut cfg = Config::parse_from([
            "meet",
            "--meet-hmac-secret",
            KEY,
            "--udp-mux-port",
            "0",
            "--ice-tcp-port",
            "0",
            "--stun-turn-port",
            "0",
            "--ice-candidate-ips",
            "127.0.0.1",
        ]);
        cfg.meet_public_base_url = base.parse().unwrap();
        cfg.database_path = dir.path().join("meet.db");
        cfg.meet_hmac_secret_file = None;
        cfg.meet_ws_public_url = None;
        cfg.matrix_rtc_membership_token_file = None;
        cfg.require_sfu = cfg!(feature = "sfu");
        cfg.allow_dev_openid_bypass = homeserver.is_none();
        cfg.trusted_proxy_ip = None;
        if let Some(url) = homeserver {
            cfg.matrix_homeserver_url = url.parse().unwrap();
            let file = dir.path().join("matrix.key");
            std::fs::write(&file, "test-matrix-service").unwrap();
            cfg.matrix_rtc_membership_token_file = Some(file);
        }
        let app = router(cfg).await.unwrap();
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap()
        });
        Self {
            dir,
            http: Client::builder().no_proxy().build().unwrap(),
            base,
            task,
        }
    }
    async fn restart(mut self) -> Self {
        self.task.abort();
        let dir = std::mem::replace(&mut self.dir, tempfile::tempdir().unwrap());
        Self::start(dir, None).await
    }
    async fn get(&self, path: &str) -> Value {
        self.http
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    }
    async fn status(&self, path: &str, body: Value, status: u16) -> Value {
        let res = self
            .http
            .post(format!("{}{path}", self.base))
            .json(&body)
            .send()
            .await
            .unwrap();
        let actual = res.status().as_u16();
        let text = res.text().await.unwrap();
        assert_eq!(actual, status, "{path}: {text}");
        serde_json::from_str(&text).unwrap()
    }
    async fn post(&self, path: &str, body: Value) -> Value {
        self.status(path, body, 200).await
    }
    async fn room(&self) -> (String, Value, Value) {
        let m=self.post(MEET,json!({"title":"Call","openid_access_token":"@host:hagency.org","passcode":"003210"})).await;
        let path = format!("{MEET}/{}", m["meeting_code"].as_str().unwrap());
        let host = self
            .post(
                &format!("{path}/join"),
                json!({"display_name":"Host","openid_access_token":"@host:hagency.org"}),
            )
            .await;
        assert_eq!(host["self_participant"]["role"], "host");
        (path, m, host)
    }
    async fn ws(&self, ticket: &Value, via_query: bool) -> Ws {
        let mut url = self.base.replacen("http", "ws", 1) + "/api/v1/ws";
        if via_query {
            url.push_str(&format!("?ticket={}", ticket.as_str().unwrap()))
        }
        let (mut socket, _) = connect_async(url).await.unwrap();
        if !via_query {
            send(&mut socket, json!({"type":"auth","session_ticket":ticket})).await;
        }
        socket
    }
    async fn control(&self, path: &str, host: &Value, command: Value, status: u16) {
        self.status(
            &format!("{path}/control"),
            json!({"session_ticket":host["session_ticket"],"command":command}),
            status,
        )
        .await;
    }
}
async fn send(socket: &mut Ws, msg: Value) {
    socket
        .send(Message::Text(msg.to_string().into()))
        .await
        .unwrap()
}
async fn event(socket: &mut Ws, kind: &str) -> Value {
    timeout(Duration::from_secs(4), async {
        loop {
            let frame = socket.next().await.expect("closed before event").unwrap();
            let data: Value = serde_json::from_str(&frame.into_text().unwrap()).unwrap();
            if data["type"] == kind {
                return data;
            }
            assert_ne!(
                data["type"], "error",
                "unexpected error {data} awaiting {kind}"
            );
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timeout awaiting {kind}"))
}

#[tokio::test]
async fn discovery_quick_scheduled_pmi_and_cooldown() {
    let s = TestServer::new().await;
    assert_eq!(s.get("/healthz").await["active_meetings"], 0);
    let (path, m, _) = s.room().await;
    let code = MeetingCode::parse(m["meeting_code"].as_str().unwrap()).unwrap();
    assert!(!code.is_pmi());
    assert_eq!(m["guest_join_policy"], "passcode_direct");
    assert_eq!(
        m["deep_link_url"],
        format!(
            "hagency://meet/{}?pwd={}",
            code.digits(),
            m["pwd_token"].as_str().unwrap()
        )
    );
    for (page, mime) in [
        ("/", "text/html"),
        ("/room/", "text/html"),
        (&format!("/j/{}", code.digits()), "text/html"),
        ("/assets/app.js", "application/javascript"),
        ("/assets/styles.css", "text/css"),
    ] {
        let resp = s
            .http
            .get(format!("{}{page}", s.base))
            .header("Origin", "https://client.hagency.org")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.headers()["access-control-allow-origin"], "*");
        assert!(resp.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with(mime));
        assert!(!resp.text().await.unwrap().is_empty());
    }
    let scheduled = s
        .post(
            MEET,
            json!({"title":"Later","scheduled_start_ms":4102444800000_i64}),
        )
        .await;
    assert_eq!(scheduled["status"], "scheduled");
    let generated = scheduled["passcode"].as_str().unwrap();
    assert_eq!(generated.len(), 6);
    assert!(generated.bytes().all(|b| b.is_ascii_digit()));
    let pmi = json!({"title":"Personal","use_pmi":true});
    let p = s.post(MEET, pmi.clone()).await;
    let id = p["meeting_code"].as_str().unwrap();
    assert!(MeetingCode::parse(id).unwrap().is_pmi());
    s.status(MEET, pmi.clone(), 409).await;
    let list = s.get(MEET).await;
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert!(list
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["meeting_code"] != id));
    let preview = s.get(&format!("{path}/preview")).await;
    assert_eq!(preview["has_passcode"], true);
    for v in [list, preview] {
        let text = v.to_string();
        for secret in [
            "\"passcode\":",
            "pwd_token",
            "?pwd=",
            m["pwd_token"].as_str().unwrap(),
        ] {
            assert!(!text.contains(secret))
        }
    }
    let db = rusqlite::Connection::open(s.dir.path().join("meet.db")).unwrap();
    assert_eq!(
        db.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "wal"
    );
    let host = s
        .post(
            &format!("{MEET}/{id}/join"),
            json!({"display_name":"Owner"}),
        )
        .await;
    s.control(
        &format!("{MEET}/{id}"),
        &host,
        json!({"action":"end_meeting_for_all"}),
        200,
    )
    .await;
    let s = s.restart().await;
    assert_eq!(s.post(MEET, pmi).await["meeting_code"], id);
    assert_eq!(s.get(&format!("{path}/preview")).await["title"], "Call");
}

#[tokio::test]
async fn direct_guest_pin_token_and_shared_ip_lockout() {
    let s = TestServer::new().await;
    let (path, m, _) = s.room().await;
    let guest = format!("{path}/join-guest");
    let valid = json!({"display_name":"Browser","passcode":"003210"});
    for joined in [
        s.post(&guest, valid.clone()).await,
        s.post(
            &guest,
            json!({"display_name":"Token","pwd_token":m["pwd_token"]}),
        )
        .await,
        s.post(
            &format!("{guest}?pwd={}", m["pwd_token"].as_str().unwrap()),
            json!({"display_name":"Link"}),
        )
        .await,
    ] {
        let JoinMeetingOutcome::Joined {
            session_ticket,
            ws_url,
            ice_servers,
            meeting,
            ..
        } = serde_json::from_value(joined).unwrap()
        else {
            panic!()
        };
        assert!(
            !session_ticket.is_empty() && ws_url.starts_with("ws://") && !ice_servers.is_empty()
        );
        assert!(meeting.passcode.is_none() && meeting.pwd_token.is_none());
        #[cfg(feature = "sfu")]
        assert!(ice_servers[0].credential.is_some());
    }
    for i in 0..5 {
        let path = if i % 2 == 0 {
            guest.clone()
        } else {
            format!("{path}/join")
        };
        s.status(
            &path,
            json!({"display_name":"Guess","passcode":"000000","openid_access_token":"other"}),
            if i == 4 { 429 } else { 403 },
        )
        .await;
    }
    s.status(&guest, valid.clone(), 429).await;
    let (path, _, _) = s.room().await;
    s.post(&format!("{path}/join-guest"), valid).await;
}

#[tokio::test]
async fn waiting_room_ws_admission_mute_kick_and_persistent_ban() {
    let s = TestServer::new().await;
    let (path, _, host) = s.room().await;
    let mut moderator = s.ws(&host["session_ticket"], false).await;
    event(&mut moderator, "welcome").await;
    s.control(
        &path,
        &host,
        json!({"action":"set_waiting_room","enabled":true}),
        200,
    )
    .await;
    let guest = format!("{path}/join-guest");
    let body = json!({"display_name":"Browser","passcode":"003210"});
    let waiting = s.post(&guest, body.clone()).await;
    assert_eq!(waiting["state"], "waiting");
    let mut lobby = s.ws(&waiting["wait_ticket"], true).await;
    assert_eq!(
        event(&mut moderator, "waiting_guest_arrived").await["wait_id"],
        waiting["wait_id"]
    );
    send(&mut moderator,json!({"type":"host_control","command":{"action":"admit_waiting","wait_id":waiting["wait_id"]}})).await;
    let decision = event(&mut lobby, "waiting_room_decision").await;
    assert_eq!(decision["admitted"], true);
    let mut peer = s.ws(&decision["session_ticket"], false).await;
    let id = event(&mut peer, "welcome").await["self_peer_id"].clone();
    assert_eq!(
        event(&mut moderator, "peer_joined").await["participant"]["peer_id"],
        id
    );
    send(&mut peer, json!({"type":"chat_message","text":"hello"})).await;
    assert_eq!(
        event(&mut moderator, "chat_broadcast").await["text"],
        "hello"
    );
    let unmute = json!({"type":"update_media_state","audio_muted":false,"video_muted":true,"screen_sharing":false});
    send(&mut peer, unmute.clone()).await;
    assert_eq!(
        event(&mut peer, "peer_media_updated").await["audio_muted"],
        false
    );
    send(
        &mut moderator,
        json!({"type":"host_control","command":{"action":"mute_all","allow_self_unmute":false}}),
    )
    .await;
    assert_eq!(
        event(&mut peer, "peer_media_updated").await["audio_muted"],
        true
    );
    send(&mut peer, unmute).await;
    assert_eq!(event(&mut peer, "error").await["code"], "muted_by_host");
    s.control(
        &path,
        &decision,
        json!({"action":"end_meeting_for_all"}),
        403,
    )
    .await;
    s.control(
        &path,
        &host,
        json!({"action":"kick_peer","peer_id":id,"ban_rejoin":true}),
        200,
    )
    .await;
    assert_eq!(event(&mut peer, "peer_left").await["reason"], "kicked");
    s.status(&guest, body.clone(), 403).await;
    let mut replay = s.ws(&decision["session_ticket"], true).await;
    assert_eq!(event(&mut replay, "error").await["code"], "invalid_ticket");
    let s = s.restart().await;
    assert_eq!(s.status(&guest, body, 403).await["code"], "banned");
}

#[tokio::test]
async fn roles_lock_reject_and_late_subscriber() {
    let s = TestServer::new().await;
    let (path, _, host) = s.room().await;
    let member = s
        .post(
            &format!("{path}/join"),
            json!({"display_name":"M","openid_access_token":"@m:hagency.org","passcode":"003210"}),
        )
        .await;
    assert_eq!(member["self_participant"]["role"], "member");
    let mut ws = s.ws(&member["session_ticket"], true).await;
    event(&mut ws, "welcome").await;
    let lock = json!({"action":"set_locked","locked":true});
    s.control(&path, &member, lock.clone(), 403).await;
    s.control(&path,&host,json!({"action":"set_co_host","peer_id":member["self_participant"]["peer_id"],"is_cohost":true}),200).await;
    s.control(&path, &member, lock, 200).await;
    let guest = format!("{path}/join-guest");
    let body = json!({"display_name":"Browser","passcode":"003210"});
    s.status(&guest, body.clone(), 403).await;
    s.control(
        &path,
        &member,
        json!({"action":"set_locked","locked":false}),
        200,
    )
    .await;
    let mut owner = s.ws(&host["session_ticket"], false).await;
    event(&mut owner, "welcome").await;
    s.control(
        &path,
        &member,
        json!({"action":"set_waiting_room","enabled":true}),
        200,
    )
    .await;
    for admit in [false, true] {
        let wait = s.post(&guest, body.clone()).await;
        let action = if admit {
            json!({"action":"admit_all_waiting"})
        } else {
            json!({"action":"reject_waiting","wait_id":wait["wait_id"]})
        };
        s.control(&path, &member, action, 200).await;
        let mut late = s.ws(&wait["wait_ticket"], false).await;
        let decision = event(&mut late, "waiting_room_decision").await;
        assert_eq!(decision["admitted"], admit);
        assert_eq!(decision["session_ticket"].is_string(), admit);
    }
    // Co-host authority applies even with a second participant present.
    s.control(&path, &member, json!({"action":"end_meeting_for_all"}), 200)
        .await;
    event(&mut owner, "meeting_ended").await;
    event(&mut ws, "meeting_ended").await;
    assert_eq!(s.get("/healthz").await["active_meetings"], 0);
}

#[tokio::test]
async fn pinned_matrix_openid_and_matrix_rtc_mapping() {
    let hs = Router::new()
        .route(
            "/_matrix/federation/v1/openid/userinfo",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                match q["access_token"].as_str() {
                    "a&b" => Ok(Json(json!({"sub":"@alice:hagency.org"}))),
                    "bob" => Ok(Json(json!({"sub":"@bob:hagency.org"}))),
                    "foreign" => Ok(Json(json!({"sub":"@bob:evil.org"}))),
                    _ => Err(StatusCode::UNAUTHORIZED),
                }
            }),
        )
        .route(
            "/_matrix/client/v3/rooms/{room}/state/m.room.member/{user}",
            get(
                |axum::extract::Path((room, user)): axum::extract::Path<(String, String)>,
                 headers: axum::http::HeaderMap| async move {
                    assert_eq!(headers["authorization"], "Bearer test-matrix-service");
                    assert!(user.ends_with(":hagency.org"));
                    Json(json!({"membership": if room=="!test:hagency.org"{"join"}else{"leave"}}))
                },
            ),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mock = tokio::spawn(async move { axum::serve(listener, hs).await.unwrap() });
    let s = TestServer::start(tempfile::tempdir().unwrap(), Some(format!("http://{addr}"))).await;
    s.status(MEET, json!({"title":"No token"}), 401).await;
    s.status(
        MEET,
        json!({"title":"Foreign","openid_access_token":"foreign"}),
        401,
    )
    .await;
    let m=s.post(MEET,json!({"title":"Mine","openid_access_token":"a&b","matrix_room_id":"!test:hagency.org"})).await;
    let path = format!("{MEET}/{}/join", m["meeting_code"].as_str().unwrap());
    let host=s.post(&path,json!({"display_name":"A","openid_access_token":"a&b","matrix_server_name":"127.0.0.1:1"})).await;
    assert_eq!(host["self_participant"]["role"], "host");
    let rtc = "/matrix-rtc/sfu/get";
    s.status(
        rtc,
        json!({"room":"!other:hagency.org","openid_access_token":"bob"}),
        403,
    )
    .await;
    let mut code = Value::Null;
    // A MatrixRTC call exists only while its participants overlap.
    let mut sockets = Vec::new();
    for user in ["a&b", "bob"] {
        let result=s.post(rtc,json!({"room":"!test:hagency.org","openid_token":{"access_token":user,"matrix_server_name":"ignored.invalid"},"device_id":"D"})).await;
        let next = result["meeting"]["meeting_code"].clone();
        assert_ne!(next, m["meeting_code"]);
        if !code.is_null() {
            assert_eq!(code, next)
        }
        code = next;
        assert_eq!(result["url"], result["ws_url"]);
        let mut ws = s.ws(&result["jwt"], true).await;
        event(&mut ws, "welcome").await;
        sockets.push(ws);
    }
    let rtc_join = format!("{MEET}/{}/join", code.as_str().unwrap());
    s.status(
        &rtc_join,
        json!({"display_name":"A","openid_access_token":"a&b"}),
        404,
    )
    .await;
    mock.abort();
}

#[cfg(not(feature = "sfu"))]
#[tokio::test]
async fn queued_offer_answer_and_trickle_ice() {
    let s = TestServer::new().await;
    let (path, _, host) = s.room().await;
    let mut a = s.ws(&host["session_ticket"], true).await;
    event(&mut a, "welcome").await;
    send(&mut a, json!({"type":"sdp_offer","sdp":"offer"})).await;
    let g = s
        .post(
            &format!("{path}/join-guest"),
            json!({"display_name":"Guest","passcode":"003210"}),
        )
        .await;
    let mut b = s.ws(&g["session_ticket"], false).await;
    event(&mut b, "welcome").await;
    assert_eq!(event(&mut b, "sdp_offer").await["sdp"], "offer");
    send(&mut b, json!({"type":"sdp_answer","sdp":"answer"})).await;
    assert_eq!(event(&mut a, "sdp_answer").await["sdp"], "answer");
    send(
        &mut a,
        json!({"type":"ice_candidate","candidate":"ice","sdp_mid":"0","sdp_mline_index":0}),
    )
    .await;
    assert_eq!(event(&mut b, "ice_candidate").await["candidate"], "ice");
}

#[cfg(feature = "sfu")]
#[tokio::test]
async fn sfu_accepts_browser_audio_offer_over_real_ws() {
    let s = TestServer::new().await;
    let (_, _, host) = s.room().await;
    let mut ws = s.ws(&host["session_ticket"], true).await;
    let welcome = event(&mut ws, "welcome").await;
    assert!(welcome["ice_servers"][0]["urls"][1]
        .as_str()
        .unwrap()
        .starts_with("turn:127.0.0.1:"));
    let offer=[
        "v=0","o=- 123456 1 IN IP4 127.0.0.1","s=-","t=0 0","a=group:BUNDLE 0",
        "m=audio 9 UDP/TLS/RTP/SAVPF 111","c=IN IP4 0.0.0.0","a=mid:0",
        "a=ice-ufrag:abcde","a=ice-pwd:abcdefghijklmnopqrstuvwxyz",
        "a=ice-options:trickle","a=setup:actpass",
        "a=fingerprint:sha-256 01:02:03:04:05:06:07:08:09:0A:0B:0C:0D:0E:0F:10:11:12:13:14:15:16:17:18:19:1A:1B:1C:1D:1E:1F:20",
        "a=sendrecv","a=rtcp-mux","a=rtpmap:111 opus/48000/2","a=ssrc:1234 cname:peer",""
    ].join("\r\n");
    send(&mut ws, json!({"type":"sdp_offer","sdp":offer})).await;
    let answer = event(&mut ws, "sdp_answer").await;
    let sdp = answer["sdp"].as_str().unwrap();
    assert!(sdp.contains("m=audio ") && sdp.contains("a=candidate:"));
}

#[tokio::test]
async fn native_bearer_control_and_guest_media_permissions() {
    let s = TestServer::new().await;
    let (path, meeting, host) = s.room().await;
    assert_eq!(meeting["guest_screen_share_allowed"], true);
    let guest = s
        .post(
            &format!("{path}/join-guest"),
            json!({"display_name":"Guest","passcode":"003210"}),
        )
        .await;
    let mut ws = s.ws(&guest["session_ticket"], false).await;
    let welcome = event(&mut ws, "welcome").await;
    assert_eq!(welcome["meeting"]["guest_screen_share_allowed"], true);
    let id = welcome["self_peer_id"].clone();
    let screen = json!({"type":"update_media_state","audio_muted":false,"video_muted":false,"screen_sharing":true});
    send(&mut ws, screen.clone()).await;
    assert_eq!(
        event(&mut ws, "peer_media_updated").await["screen_sharing"],
        true
    );
    s.control(
        &path,
        &host,
        json!({"action":"set_guest_screen_share","allowed":false}),
        200,
    )
    .await;
    assert_eq!(
        event(&mut ws, "peer_media_updated").await["screen_sharing"],
        false
    );
    send(&mut ws, screen.clone()).await;
    assert_eq!(
        event(&mut ws, "error").await["code"],
        "guest_screen_share_disabled"
    );
    let res = s
        .http
        .post(format!("{}{path}/control", s.base))
        .bearer_auth(host["session_ticket"].as_str().unwrap())
        .json(&json!({"action":"set_guest_screen_share","allowed":true}))
        .send()
        .await
        .unwrap();
    assert!(res.status().is_success());
    send(&mut ws, screen).await;
    assert_eq!(
        event(&mut ws, "peer_media_updated").await["screen_sharing"],
        true
    );
    s.control(
        &path,
        &host,
        json!({"action":"mute_peer","peer_id":id}),
        200,
    )
    .await;
    assert_eq!(
        event(&mut ws, "peer_media_updated").await["audio_muted"],
        true
    );
    s.control(
        &path,
        &host,
        json!({"action":"request_unmute","peer_id":id}),
        200,
    )
    .await;
    send(&mut ws, json!({"type":"raise_hand","raised":true})).await;
    let state = event(&mut ws, "peer_media_updated").await;
    assert_eq!(state["audio_muted"], true);
    assert_eq!(state["hand_raised"], true);
    send(
        &mut ws,
        json!({"type":"host_control","command":{"action":"mute_all","allow_self_unmute":false}}),
    )
    .await;
    assert_eq!(event(&mut ws, "error").await["code"], "moderator_required");
    let pending = s
        .post(
            &format!("{path}/join-guest"),
            json!({"display_name":"Pending","passcode":"003210"}),
        )
        .await;
    s.control(
        &path,
        &pending,
        json!({"action":"end_meeting_for_all"}),
        403,
    )
    .await;
    send(
        &mut ws,
        json!({"type":"host_control","command":{"action":"end_meeting_for_all"}}),
    )
    .await;
    event(&mut ws, "meeting_ended").await;
    assert!(s.get(MEET).await.as_array().unwrap().is_empty());
}

impl TestServer {
    // A client close frame and the server's disconnect handler run on different tasks.
    // Observe only preview here, so an agenda sweep cannot mask a missed disconnect.
    async fn wait_for_preview(&self, path: &str, status: Option<&str>) {
        timeout(Duration::from_secs(3), async {
            loop {
                let resp = self
                    .http
                    .get(format!("{}{path}/preview", self.base))
                    .send()
                    .await
                    .unwrap();
                if resp.status() == StatusCode::NOT_FOUND && status.is_none() {
                    return;
                }
                let info: Value = resp.error_for_status().unwrap().json().await.unwrap();
                if status.is_some()
                    && info["status"].as_str() == status
                    && info["participant_count"] == 0
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("room did not settle after disconnect");
    }

    fn assert_stored_status(&self, code: &str, status: &str) {
        let db = rusqlite::Connection::open(self.dir.path().join("meet.db")).unwrap();
        let (data, ended): (String, bool) = db
            .query_row(
                "SELECT data, ended_ms IS NOT NULL FROM meetings WHERE code=?",
                [code],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let stored: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(stored["info"]["status"], status);
        assert_eq!(ended, status == "ended");
    }
}

#[tokio::test]
async fn instant_dissolves_immediately_after_second_socket_leaves() {
    let s = TestServer::new().await;
    let (path, meeting, host) = s.room().await;
    let code = meeting["meeting_code"].as_str().unwrap();
    assert_eq!(meeting["status"], "scheduled");
    assert_eq!(s.get(MEET).await[0]["status"], "scheduled");
    assert_eq!(s.get("/healthz").await["active_meetings"], 0);
    let mut a = s.ws(&host["session_ticket"], false).await;
    let welcome = event(&mut a, "welcome").await;
    assert_eq!(welcome["meeting"]["status"], "live");
    s.assert_stored_status(code, "live");
    let guest = s
        .post(
            &format!("{path}/join-guest"),
            json!({"display_name":"Peer","passcode":"003210"}),
        )
        .await;
    let mut b = s.ws(&guest["session_ticket"], true).await;
    assert_eq!(
        event(&mut b, "welcome").await["meeting"]["participant_count"],
        2
    );
    a.close(None).await.unwrap();
    event(&mut b, "peer_left").await;
    let current = s.get(MEET).await;
    assert_eq!(current[0]["status"], "live");
    assert_eq!(current[0]["participant_count"], 1);
    // Even an unredeemed ticket must not keep a previously active quick room alive.
    let pending = s
        .post(
            &format!("{path}/join-guest"),
            json!({"display_name":"Late","passcode":"003210"}),
        )
        .await;
    b.close(None).await.unwrap();
    s.wait_for_preview(&path, None).await;
    s.assert_stored_status(code, "ended");
    assert!(s.get(MEET).await.as_array().unwrap().is_empty());
    let mut stale = s.ws(&pending["session_ticket"], true).await;
    assert_eq!(event(&mut stale, "error").await["code"], "invalid_ticket");
}

#[tokio::test]
async fn scheduled_meeting_returns_to_idle_until_host_ends_it() {
    let s = TestServer::new().await;
    let meeting = s
        .post(
            MEET,
            json!({"title":"Window","scheduled_start_ms":1,"scheduled_end_ms":4102444800000_i64}),
        )
        .await;
    let code = meeting["meeting_code"].as_str().unwrap();
    let path = format!("{MEET}/{code}");
    let data = json!({"display_name":"Visitor","pwd_token":meeting["pwd_token"]});
    let guest = s.post(&format!("{path}/join-guest"), data.clone()).await;
    assert_eq!(guest["meeting"]["status"], "scheduled");
    let mut ws = s.ws(&guest["session_ticket"], false).await;
    let m = event(&mut ws, "welcome").await;
    assert_eq!(m["meeting"]["status"], "live");
    assert_eq!(m["meeting"]["participant_count"], 1);
    s.control(&path, &guest, json!({"action":"end_meeting_for_all"}), 403)
        .await;
    ws.close(None).await.unwrap();
    s.wait_for_preview(&path, Some("scheduled")).await;
    s.assert_stored_status(code, "scheduled");
    let agenda = s.get(MEET).await;
    assert_eq!(agenda[0]["status"], "scheduled");
    assert_eq!(agenda[0]["participant_count"], 0);
    assert_eq!(s.get("/healthz").await["active_meetings"], 0);
    let again = s.post(&format!("{path}/join-guest"), data).await;
    let mut peer = s.ws(&again["session_ticket"], true).await;
    assert_eq!(
        event(&mut peer, "welcome").await["meeting"]["status"],
        "live"
    );
    let host = s
        .post(&format!("{path}/join"), json!({"display_name":"Host"}))
        .await;
    s.control(&path, &host, json!({"action":"end_meeting_for_all"}), 200)
        .await;
    event(&mut peer, "meeting_ended").await;
    s.wait_for_preview(&path, None).await;
    s.assert_stored_status(code, "ended");
    assert!(s.get(MEET).await.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn idle_pmi_is_unlocked_hidden_and_reusable() {
    let s = TestServer::new().await;
    let m = s.post(MEET, json!({"title":"PMI","use_pmi":true})).await;
    let code = m["meeting_code"].as_str().unwrap();
    let path = format!("{MEET}/{code}");
    let host = s
        .post(&format!("{path}/join"), json!({"display_name":"Owner"}))
        .await;
    let mut owner = s.ws(&host["session_ticket"], true).await;
    event(&mut owner, "welcome").await;
    s.control(
        &path,
        &host,
        json!({"action":"set_locked","locked":true}),
        200,
    )
    .await;
    assert_eq!(s.get(MEET).await[0]["locked"], true);
    owner.close(None).await.unwrap();
    s.wait_for_preview(&path, Some("scheduled")).await;
    s.assert_stored_status(code, "scheduled");
    let s = s.restart().await;
    assert_eq!(s.get(&format!("{path}/preview")).await["locked"], false);
    assert!(s.get(MEET).await.as_array().unwrap().is_empty());
    let guest = s
        .post(
            &format!("{path}/join-guest"),
            json!({"display_name":"Visitor","pwd_token":m["pwd_token"]}),
        )
        .await;
    let mut peer = s.ws(&guest["session_ticket"], true).await;
    event(&mut peer, "welcome").await;
    s.control(&path, &guest, json!({"action":"end_meeting_for_all"}), 403)
        .await;
    assert_eq!(s.get(MEET).await[0]["status"], "live");
}

#[tokio::test]
async fn kicking_the_only_connected_guest_also_dissolves_quick_room() {
    let s = TestServer::new().await;
    let (path, meeting, host) = s.room().await;
    let guest = s
        .post(
            &format!("{path}/join-guest"),
            json!({"display_name":"Visitor","passcode":"003210"}),
        )
        .await;
    let mut ws = s.ws(&guest["session_ticket"], true).await;
    let id = event(&mut ws, "welcome").await["self_peer_id"].clone();
    s.control(
        &path,
        &host,
        json!({"action":"kick_peer","peer_id":id,"ban_rejoin":false}),
        200,
    )
    .await;
    s.assert_stored_status(meeting["meeting_code"].as_str().unwrap(), "ended");
    assert_eq!(event(&mut ws, "peer_left").await["reason"], "kicked");
    s.wait_for_preview(&path, None).await;
}
