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

#[path = "server/cascade.rs"]
mod cascade;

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
        Self::configured(dir, homeserver, |_, _| {}).await
    }
    async fn configured(
        dir: tempfile::TempDir,
        homeserver: Option<String>,
        configure: impl FnOnce(&mut Config, &str),
    ) -> Self {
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
        cfg.meet_web_dist_dir = None;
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
        configure(&mut cfg, &base);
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
        self.room_with_end(None).await
    }
    async fn room_with_end(&self, end: Option<i64>) -> (String, Value, Value) {
        let m = self
            .post(
                MEET,
                json!({
                    "title":"Call","openid_access_token":"@host:hagency.org",
                    "passcode":"003210","scheduled_end_ms":end
                }),
            )
            .await;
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
                data["type"], "host_claim_result",
                "unexpected private claim reply while awaiting {kind}"
            );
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
    assert_eq!(m["join_url"], format!("{}/j/{}", s.base, code.digits()));
    assert_eq!(
        m["deep_link_url"],
        format!("hagency://meet/{}", code.digits())
    );
    assert!(hagency_meet_proto::verify_pwd_token(
        KEY.as_bytes(),
        &code,
        "003210",
        m["pwd_token"].as_str().unwrap()
    ));
    for (page, expected) in [
        ("/", reqwest::StatusCode::SERVICE_UNAVAILABLE),
        ("/room/", reqwest::StatusCode::SERVICE_UNAVAILABLE),
        (
            &format!("/j/{}", code.digits()),
            reqwest::StatusCode::SERVICE_UNAVAILABLE,
        ),
        ("/assets/app.js", reqwest::StatusCode::NOT_FOUND),
        ("/assets/styles.css", reqwest::StatusCode::NOT_FOUND),
    ] {
        let resp = s
            .http
            .get(format!("{}{page}", s.base))
            .header("Origin", "https://client.hagency.org")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.headers()["access-control-allow-origin"], "*");
        assert_eq!(resp.status(), expected, "unexpected status for {page}");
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
    let pmi = json!({"title":"Personal","use_pmi":true,"openid_access_token":"@owner:hagency.org"});
    let p = s.post(MEET, pmi.clone()).await;
    let id = p["meeting_code"].as_str().unwrap();
    assert!(MeetingCode::parse(id).unwrap().is_pmi());
    s.status(MEET, pmi.clone(), 409).await;
    let list = s.get(MEET).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["meeting_code"], scheduled["meeting_code"]);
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
            json!({"display_name":"Owner","openid_access_token":"@owner:hagency.org"}),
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
async fn direct_guest_requires_pin_and_shares_ip_lockout() {
    let s = TestServer::new().await;
    let (path, m, _) = s.room().await;
    let guest = format!("{path}/join-guest");
    let valid = json!({"display_name":"Browser","passcode":"003210"});
    for rejected in [
        s.status(
            &guest,
            json!({"display_name":"Token","pwd_token":m["pwd_token"]}),
            403,
        )
        .await,
        s.status(
            &format!("{guest}?pwd={}", m["pwd_token"].as_str().unwrap()),
            json!({"display_name":"Link"}),
            403,
        )
        .await,
    ] {
        assert_eq!(rejected["code"], "invalid_passcode");
    }
    let joined = s.post(&guest, valid.clone()).await;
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
    assert!(!session_ticket.is_empty() && ws_url.starts_with("ws://") && !ice_servers.is_empty());
    assert!(meeting.passcode.is_none() && meeting.pwd_token.is_none());
    #[cfg(feature = "sfu")]
    assert!(ice_servers[0].credential.is_some());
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
    // Use a scheduled room so the ban can be checked after a restart.
    let (path, _, host) = s.room_with_end(Some(4102444800000)).await;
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
    let correction = event(&mut peer, "peer_media_updated").await;
    assert_eq!(correction["audio_muted"], true);
    assert_eq!(correction["unmute_blocked"], true);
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
    let m = s.post(MEET, json!({"title":"No token"})).await;
    assert!(m["host_user_id"].is_null());
    let path = format!("{MEET}/{}/join", m["meeting_code"].as_str().unwrap());
    s.status(
        &path,
        json!({"display_name":"Bad","openid_access_token":"bad","pwd_token":m["pwd_token"]}),
        401,
    )
    .await;
    let creator = s
        .post(
            &path,
            json!({"display_name":"Creator","pwd_token":m["pwd_token"]}),
        )
        .await;
    assert_eq!(creator["self_participant"]["role"], "host");
    assert_eq!(
        s.status(MEET, json!({"title":"PMI","use_pmi":true}), 401)
            .await["code"],
        "invalid_openid"
    );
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
    let bearer = s
        .http
        .post(format!("{}{path}", s.base))
        .bearer_auth("a&b")
        .json(&json!({"display_name":"Alice"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(bearer["self_participant"]["role"], "host");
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
    let permission = event(&mut ws, "peer_media_updated").await;
    assert_eq!(permission["audio_muted"], true);
    assert_eq!(permission["unmute_blocked"], false);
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
async fn quick_room_is_joinable_by_pin_but_listed_only_with_an_active_socket() {
    let s = TestServer::new().await;
    let m = s.post(MEET, json!({"title":"Quick"})).await;
    let code = m["meeting_code"].as_str().unwrap();
    let path = format!("{MEET}/{code}");
    assert_eq!(s.get(MEET).await, json!([]));
    let guest = s
        .post(
            &format!("{path}/join-guest"),
            json!({
                "display_name":"Visitor","passcode":m["passcode"]
            }),
        )
        .await;
    assert_eq!(guest["state"], "joined");
    assert_eq!(s.get(MEET).await, json!([]));
    let mut ws = s.ws(&guest["session_ticket"], false).await;
    event(&mut ws, "welcome").await;
    let agenda = s.get(MEET).await;
    assert_eq!(agenda.as_array().unwrap().len(), 1);
    assert_eq!(agenda[0]["meeting_code"], code);
    assert_eq!(agenda[0]["status"], "live");
    assert_eq!(agenda[0]["participant_count"], 1);
    ws.close(None).await.unwrap();
    s.wait_for_preview(&path, None).await;
    assert_eq!(s.get(MEET).await, json!([]));
    s.assert_stored_status(code, "ended");
}

#[tokio::test]
async fn restart_ends_a_live_quick_room_before_the_first_agenda_request() {
    let s = TestServer::new().await;
    let (path, m, host) = s.room().await;
    let code = m["meeting_code"].as_str().unwrap();
    let mut ws = s.ws(&host["session_ticket"], false).await;
    let welcome = event(&mut ws, "welcome").await;
    assert!(welcome["meeting"]["live_started_at_ms"].is_number());
    s.assert_stored_status(code, "live");

    // Snapshot the live WAL database before any socket can disconnect gracefully.
    let dir = tempfile::tempdir().unwrap();
    let db = rusqlite::Connection::open(s.dir.path().join("meet.db")).unwrap();
    db.execute(
        "VACUUM INTO ?",
        [dir.path().join("meet.db").to_str().unwrap()],
    )
    .unwrap();
    let restarted = TestServer::start(dir, None).await;
    restarted.assert_stored_status(code, "ended");
    restarted.wait_for_preview(&path, None).await;
    assert_eq!(restarted.get(MEET).await, json!([]));
}

#[tokio::test]
async fn either_schedule_boundary_keeps_a_room_on_the_agenda_before_during_and_after_use() {
    for schedule in [
        json!({"title":"Start only","scheduled_start_ms":1}),
        json!({"title":"End only","scheduled_end_ms":4102444800000_i64}),
    ] {
        let s = TestServer::new().await;
        let m = s.post(MEET, schedule).await;
        let code = m["meeting_code"].as_str().unwrap();
        let path = format!("{MEET}/{code}");
        let idle = s.get(MEET).await;
        assert_eq!(idle[0]["meeting_code"], code);
        assert_eq!(idle[0]["status"], "scheduled");
        assert_eq!(idle[0]["participant_count"], 0);
        let guest = s
            .post(
                &format!("{path}/join-guest"),
                json!({"display_name":"Visitor","passcode":m["passcode"]}),
            )
            .await;
        let mut ws = s.ws(&guest["session_ticket"], true).await;
        event(&mut ws, "welcome").await;
        let live = s.get(MEET).await;
        assert_eq!(live[0]["status"], "live");
        assert_eq!(live[0]["participant_count"], 1);
        s.control(&path, &guest, json!({"action":"end_meeting_for_all"}), 403)
            .await;
        ws.close(None).await.unwrap();
        s.wait_for_preview(&path, Some("scheduled")).await;
        let idle = s.get(MEET).await;
        assert_eq!(idle[0]["meeting_code"], code);
        assert_eq!(idle[0]["status"], "scheduled");
        assert_eq!(idle[0]["participant_count"], 0);
    }
}

#[tokio::test]
async fn instant_dissolves_immediately_after_second_socket_leaves() {
    let s = TestServer::new().await;
    let (path, meeting, host) = s.room().await;
    let code = meeting["meeting_code"].as_str().unwrap();
    assert_eq!(meeting["status"], "scheduled");
    assert_eq!(s.get(MEET).await, json!([]));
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
    let data = json!({"display_name":"Visitor","passcode":meeting["passcode"]});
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
    assert!(agenda[0]["live_started_at_ms"].is_null());
    assert_eq!(agenda[0]["participant_count"], 0);
    assert_eq!(s.get("/healthz").await["active_meetings"], 0);
    let again = s.post(&format!("{path}/join-guest"), data).await;
    let mut peer = s.ws(&again["session_ticket"], true).await;
    assert_eq!(
        event(&mut peer, "welcome").await["meeting"]["status"],
        "live"
    );
    let host = s
        .post(
            &format!("{path}/join"),
            json!({"display_name":"Host","pwd_token":meeting["pwd_token"]}),
        )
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
    let m = s
        .post(
            MEET,
            json!({"title":"PMI","use_pmi":true,"openid_access_token":"@owner:hagency.org"}),
        )
        .await;
    let code = m["meeting_code"].as_str().unwrap();
    let path = format!("{MEET}/{code}");
    let host = s
        .post(
            &format!("{path}/join"),
            json!({"display_name":"Owner","openid_access_token":"@owner:hagency.org"}),
        )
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
            json!({"display_name":"Visitor","passcode":m["passcode"]}),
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

#[tokio::test]
async fn anonymous_creation_limit_and_creator_privileges() {
    let s = TestServer::new().await;
    let quick = json!({"title":"Quick","use_pmi":false});
    let m = s.post(MEET, quick.clone()).await;
    assert_eq!(m["host_display_name"], "Host");
    assert!(m["host_user_id"].is_null());
    let path = format!("{MEET}/{}", m["meeting_code"].as_str().unwrap());
    // Even with the same code and PIN, an old shared v1 invitation cannot claim the host role.
    let legacy_token = hagency_meet_proto::sign_pwd_token(
        KEY.as_bytes(),
        &MeetingCode::parse(m["meeting_code"].as_str().unwrap()).unwrap(),
        m["passcode"].as_str().unwrap(),
    );
    s.status(
        &format!("{path}/join"),
        json!({"display_name":"Host","pwd_token":legacy_token}),
        403,
    )
    .await;
    let credential = json!({"display_name":"Host","pwd_token":m["pwd_token"]});
    s.status(&format!("{path}/join-guest"), credential.clone(), 403)
        .await;
    let guest = s
        .post(
            &format!("{path}/join"),
            json!({"display_name":"Host","openid_access_token":" ", "passcode":m["passcode"]}),
        )
        .await;
    assert_eq!(guest["self_participant"]["role"], "guest");
    s.control(
        &path,
        &guest,
        json!({"action":"set_locked","locked":true}),
        403,
    )
    .await;
    let host = s.post(&format!("{path}/join"), credential).await;
    assert_eq!(host["self_participant"]["role"], "host");
    s.control(
        &path,
        &host,
        json!({"action":"set_locked","locked":true}),
        200,
    )
    .await;
    for _ in 1..20 {
        s.post(MEET, quick.clone()).await;
    }
    assert_eq!(
        s.status(MEET, quick, 429).await["code"],
        "creation_rate_limited"
    );
    s.room().await;
}

#[tokio::test]
async fn legacy_sqlite_invites_are_sanitized_on_restart() {
    let s = TestServer::new().await;
    let (path, m, _) = s.room().await;
    let db = rusqlite::Connection::open(s.dir.path().join("meet.db")).unwrap();
    db.execute(
        "UPDATE meetings SET data=json_remove(json_set(data,
        '$.info.join_url', ?1, '$.info.deep_link_url', ?2,
        '$.info.passcode','003210','$.info.pwd_token','legacy'), '$.info.recording_active')",
        [
            format!("{}?pwd=legacy", m["join_url"].as_str().unwrap()),
            format!("{}?pwd=legacy", m["deep_link_url"].as_str().unwrap()),
        ],
    )
    .unwrap();
    drop(db);
    let s = s.restart().await;
    let join = s
        .post(
            &format!("{path}/join-guest"),
            json!({"display_name":"Visitor","passcode":"003210"}),
        )
        .await;
    let mut ws = s.ws(&join["session_ticket"], false).await;
    let welcome = event(&mut ws, "welcome").await;
    for v in [&s.get(MEET).await[0], &join["meeting"], &welcome["meeting"]] {
        assert_eq!(v["join_url"], m["join_url"]);
        assert_eq!(v["deep_link_url"], m["deep_link_url"]);
        assert!(v.get("passcode").is_none() && v.get("pwd_token").is_none());
    }
}

impl TestServer {
    async fn guest_socket(&self, path: &str, name: &str) -> (Ws, Value) {
        let join = self
            .post(
                &format!("{path}/join-guest"),
                json!({"display_name":name,"passcode":"003210"}),
            )
            .await;
        let mut ws = self.ws(&join["session_ticket"], false).await;
        let welcome = event(&mut ws, "welcome").await;
        (ws, welcome)
    }
}

#[tokio::test]
async fn late_joiner_sees_original_live_start_and_current_server_clock() {
    let s = TestServer::new().await;
    let (path, m, host) = s.room().await;
    assert!(m["live_started_at_ms"].is_null());
    let mut a = s.ws(&host["session_ticket"], false).await;
    let first = event(&mut a, "welcome").await;
    let start = first["meeting"]["live_started_at_ms"].as_i64().unwrap();
    let now = first["meeting"]["server_now_ms"].as_i64().unwrap();
    assert!(now >= start && start >= m["server_now_ms"].as_i64().unwrap());
    tokio::time::sleep(Duration::from_secs(5)).await;
    let (_b, second) = s.guest_socket(&path, "Late").await;
    for snapshot in [
        &second["meeting"],
        &s.get(&format!("{path}/preview")).await,
        &s.get(MEET).await[0],
    ] {
        assert_eq!(snapshot["live_started_at_ms"], start);
        assert!(snapshot["server_now_ms"].as_i64().unwrap() >= now + 5000);
        assert_eq!(snapshot["participant_count"], 2);
        assert_eq!(snapshot["recording_active"], false);
    }
}

async fn share(ws: &mut Ws, sharing: bool) {
    send(ws,json!({"type":"update_media_state","audio_muted":true,"video_muted":true,"screen_sharing":sharing})).await;
}

async fn assert_screen(ws: &mut Ws, id: &Value, sharing: bool) {
    let update = event(ws, "peer_media_updated").await;
    assert_eq!(update["peer_id"], *id);
    assert_eq!(update["screen_sharing"], sharing);
}

async fn request_handoff(from: &mut Ws, to: &mut Ws) -> Value {
    send(from, json!({"type":"request_screen_share"})).await;
    event(to, "screen_share_requested").await
}

async fn respond(ws: &mut Ws, request: &Value, approved: bool) {
    send(ws,json!({"type":"respond_screen_share_request","request_id":request["request_id"],"approved":approved})).await;
}

async fn assert_grant(ws: &mut Ws, request: &Value) {
    let granted = event(ws, "screen_share_request_result").await;
    assert_eq!(granted["request_id"], request["request_id"]);
    assert_eq!(granted["approved"], true);
    assert!(granted["reason"].is_null());
}

#[tokio::test]
async fn share_is_exclusive_and_only_the_sharer_can_decide() {
    let s = TestServer::new().await;
    let (path, _, _) = s.room().await;
    let (mut a, alice) = s.guest_socket(&path, "Alice").await;
    let (mut b, bob) = s.guest_socket(&path, "Bob").await;
    let a_id = &alice["self_peer_id"];
    let b_id = &bob["self_peer_id"];
    send(&mut a, json!({"type":"request_screen_share"})).await;
    assert_eq!(
        event(&mut a, "screen_share_request_result").await["approved"],
        true
    );
    share(&mut a, true).await;
    assert_screen(&mut a, a_id, true).await;
    assert_screen(&mut b, a_id, true).await;
    share(&mut b, true).await;
    assert_eq!(
        event(&mut b, "error").await["code"],
        "screen_share_occupied"
    );
    assert_screen(&mut b, b_id, false).await;

    let request = request_handoff(&mut b, &mut a).await;
    assert_eq!(request["requester_name"], "Bob");
    assert_eq!(request["requester_peer_id"], *b_id);
    respond(&mut b, &request, true).await;
    assert_eq!(
        event(&mut b, "error").await["code"],
        "invalid_takeover_request"
    );
    respond(&mut a, &request, false).await;
    let denial = event(&mut b, "screen_share_request_result").await;
    assert_eq!(denial["request_id"], request["request_id"]);
    assert_eq!(denial["approved"], false);
    assert_eq!(denial["reason"], "declined");

    let next = request_handoff(&mut b, &mut a).await;
    respond(&mut a, &request, true).await;
    assert_eq!(
        event(&mut a, "error").await["code"],
        "invalid_takeover_request"
    );
    respond(&mut a, &next, true).await;
    assert_screen(&mut a, a_id, false).await;
    assert_screen(&mut b, a_id, false).await;
    assert_grant(&mut b, &next).await;
    // Even if the old sharer sends a stale "sharing" update, Bob owns the handoff.
    share(&mut a, true).await;
    assert_eq!(
        event(&mut a, "error").await["code"],
        "screen_share_occupied"
    );
    assert_screen(&mut a, a_id, false).await;
    share(&mut b, true).await;
    assert_screen(&mut a, b_id, true).await;
    assert_screen(&mut b, b_id, true).await;
    let (_observer, welcome) = s.guest_socket(&path, "Observer").await;
    let sharers: Vec<_> = welcome["participants"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["screen_sharing"] == true)
        .map(|p| &p["peer_id"])
        .collect();
    assert_eq!(sharers, vec![b_id]);
}

#[tokio::test]
async fn pending_share_request_survives_sharer_stop_disconnect_or_revocation() {
    let s = TestServer::new().await;
    let (path, _, host) = s.room().await;
    let mut owner = s.ws(&host["session_ticket"], true).await;
    let id = event(&mut owner, "welcome").await["self_peer_id"].clone();
    let (mut a, alice) = s.guest_socket(&path, "Alice").await;
    share(&mut a, true).await;
    assert_screen(&mut a, &alice["self_peer_id"], true).await;
    let (mut b, _) = s.guest_socket(&path, "Bob").await;
    let pending = request_handoff(&mut b, &mut a).await;
    b.close(None).await.unwrap();
    event(&mut a, "peer_left").await;
    respond(&mut a, &pending, true).await;
    assert_eq!(
        event(&mut a, "error").await["code"],
        "invalid_takeover_request"
    );

    let next = request_handoff(&mut owner, &mut a).await;
    share(&mut a, false).await;
    assert_grant(&mut owner, &next).await;
    share(&mut owner, true).await;
    assert_screen(&mut owner, &id, true).await;
    let next = request_handoff(&mut a, &mut owner).await;
    owner.close(None).await.unwrap();
    assert_grant(&mut a, &next).await;
    share(&mut a, true).await;
    assert_screen(&mut a, &alice["self_peer_id"], true).await;

    let host = s
        .post(
            &format!("{path}/join"),
            json!({"display_name":"Host","openid_access_token":"@host:hagency.org"}),
        )
        .await;
    let mut owner = s.ws(&host["session_ticket"], true).await;
    event(&mut owner, "welcome").await;
    let next = request_handoff(&mut owner, &mut a).await;
    s.control(
        &path,
        &host,
        json!({"action":"set_guest_screen_share","allowed":false}),
        200,
    )
    .await;
    assert_screen(&mut a, &alice["self_peer_id"], false).await;
    assert_grant(&mut owner, &next).await;
    send(&mut a, json!({"type":"request_screen_share"})).await;
    let denied = event(&mut a, "screen_share_request_result").await;
    assert_eq!(denied["approved"], false);
    assert_eq!(denied["reason"], "guest_screen_share_disabled");
}

async fn record(ws: &mut Ws, recording: bool) -> Value {
    send(
        ws,
        json!({"type":"set_recording_state","recording":recording}),
    )
    .await;
    event(ws, "recording_state_changed").await
}

#[tokio::test]
async fn recording_snapshots_broadcast_and_disconnect_cleanup() {
    let s = TestServer::new().await;
    let (path, _, host) = s.room().await;
    let mut observer = s.ws(&host["session_ticket"], false).await;
    event(&mut observer, "welcome").await;
    let (mut a, alice) = s.guest_socket(&path, "Alice").await;
    let started = record(&mut a, true).await;
    assert_eq!(started["recording_active"], true);
    assert_eq!(started["by_peer_id"], alice["self_peer_id"]);
    assert_eq!(started["by_name"], "Alice");
    assert_eq!(
        event(&mut observer, "recording_state_changed").await,
        started
    );
    assert_eq!(
        s.get(&format!("{path}/preview")).await["recording_active"],
        true
    );
    let (mut b, bob) = s.guest_socket(&path, "Bob").await;
    assert_eq!(bob["meeting"]["recording_active"], true);
    assert_eq!(bob["meeting"]["recording_by_name"], "Alice");
    for state in [true, false, true, true] {
        let updated = record(&mut b, state).await;
        assert_eq!(updated["recording_active"], true);
        assert_eq!(updated["by_peer_id"], bob["self_peer_id"]);
        assert_eq!(updated["by_name"], "Bob");
        assert_eq!(
            event(&mut observer, "recording_state_changed").await,
            updated
        );
        assert_eq!(
            s.get(MEET).await[0]["recording_by_name"],
            if state { "Bob" } else { "Alice" }
        );
    }
    b.close(None).await.unwrap();
    assert_eq!(
        event(&mut observer, "recording_state_changed").await,
        started
    );
    a.close(None).await.unwrap();
    let ended = event(&mut observer, "recording_state_changed").await;
    assert_eq!(ended["recording_active"], false);
    assert!(ended["by_peer_id"].is_null() && ended["by_name"].is_null());
    assert_eq!(
        s.get(&format!("{path}/preview")).await["recording_active"],
        false
    );
    assert!(s.get(MEET).await[0]["recording_by_name"].is_null());
}

async fn claim(ws: &mut Ws, pin: &str) -> Value {
    send(ws, json!({"type":"claim_host","host_passcode":pin})).await;
    event(ws, "host_claim_result").await
}

fn denied(reason: &str) -> Value {
    json!({"type":"host_claim_result","approved":false,"reason":reason})
}

#[tokio::test]
async fn host_passcode_is_validated_and_only_its_digest_is_stored() {
    let s = TestServer::new().await;
    let generated = s.post(MEET, json!({"title":"Generated"})).await;
    assert!(hagency_meet_proto::validate_passcode(
        generated["host_passcode"].as_str().unwrap()
    ));
    assert_eq!(generated["has_host_passcode"], true);
    for invalid in ["", "12345", "1234567", "12345x", "１２３４５６"] {
        let error = s
            .status(
                MEET,
                json!({"title":"Invalid","host_passcode":invalid}),
                400,
            )
            .await;
        assert_eq!(error["code"], "invalid_host_passcode");
    }
    let meeting = s
        .post(
            MEET,
            json!({"title":"Secret","passcode":"003210","host_passcode":" 004357 "}),
        )
        .await;
    assert_eq!(meeting["host_passcode"], "004357");
    let code = meeting["meeting_code"].as_str().unwrap();
    let path = format!("{MEET}/{code}");
    let db = rusqlite::Connection::open(s.dir.path().join("meet.db")).unwrap();
    let raw: String = db
        .query_row("SELECT data FROM meetings WHERE code=?", [code], |r| {
            r.get(0)
        })
        .unwrap();
    let row: Value = serde_json::from_str(&raw).unwrap();
    assert!(row["info"].get("host_passcode").is_none());
    assert!(!row["host_pass_digest"].as_str().unwrap().is_empty());
    assert_ne!(row["host_pass_digest"], "004357");
    // The persisted flag is advisory. Loading derives it from the verifier.
    db.execute(
        "UPDATE meetings SET data=json_set(data,'$.info.has_host_passcode',json('false')) WHERE code=?",
        [code],
    ).unwrap();
    drop(db);
    let s = s.restart().await;
    let join = s
        .post(
            &format!("{path}/join"),
            json!({"display_name":"Owner","pwd_token":meeting["pwd_token"]}),
        )
        .await;
    let mut owner = s.ws(&join["session_ticket"], false).await;
    let welcome = event(&mut owner, "welcome").await;
    let guest = s
        .post(
            &format!("{path}/join-guest"),
            json!({"display_name":"Guest","passcode":"003210"}),
        )
        .await;
    let list = s.get(MEET).await;
    let preview = s.get(&format!("{path}/preview")).await;
    for info in list.as_array().unwrap().iter().chain([
        &preview,
        &join["meeting"],
        &guest["meeting"],
        &welcome["meeting"],
    ]) {
        assert_eq!(info["has_host_passcode"], true);
        assert!(info.get("host_passcode").is_none());
        assert!(info.get("host_pass_digest").is_none());
    }
    let mut ws = s.ws(&guest["session_ticket"], false).await;
    event(&mut ws, "welcome").await;
    assert_eq!(
        claim(&mut ws, "003210").await,
        denied("invalid_host_passcode")
    );
    assert_eq!(
        claim(&mut ws, " 004357 ").await,
        json!({"type":"host_claim_result","approved":true,"host_passcode":"004357"})
    );
}

#[tokio::test]
async fn legacy_rooms_without_host_verifier_reject_claims_privately() {
    let s = TestServer::new().await;
    let (path, old, _) = s.room().await;
    let (empty, blank, _) = s.room().await;
    let db = rusqlite::Connection::open(s.dir.path().join("meet.db")).unwrap();
    db.execute(
        "UPDATE meetings SET data=json_remove(data,'$.host_pass_digest','$.info.has_host_passcode') WHERE code=?",
        [old["meeting_code"].as_str().unwrap()],
    ).unwrap();
    db.execute(
        "UPDATE meetings SET data=json_set(data,'$.host_pass_digest','','$.info.host_passcode','004357') WHERE code=?",
        [blank["meeting_code"].as_str().unwrap()],
    ).unwrap();
    drop(db);
    let s = s.restart().await;
    for room in [path, empty] {
        let (mut ws, welcome) = s.guest_socket(&room, "Visitor").await;
        assert_eq!(welcome["meeting"]["has_host_passcode"], false);
        assert!(welcome["meeting"].get("host_passcode").is_none());
        assert_eq!(
            claim(&mut ws, "004357").await,
            denied("host_passcode_not_configured")
        );
    }
}

fn allow_unmute(id: &Value, allowed: bool) -> Value {
    json!({"action":"set_peer_unmute_allowed","peer_id":id,"allow_self_unmute":allowed})
}

async fn assert_mic(ws: &mut Ws, id: &Value, muted: bool, blocked: bool) -> Value {
    let state = event(ws, "peer_media_updated").await;
    assert_eq!(state["peer_id"], *id);
    assert_eq!(state["audio_muted"], muted);
    assert_eq!(state["unmute_blocked"], blocked);
    state
}

async fn assert_role(ws: &mut Ws, id: &Value, role: &str) {
    assert_eq!(
        event(ws, "peer_role_updated").await,
        json!({"type":"peer_role_updated","peer_id":id,"role":role})
    );
}

#[tokio::test]
async fn hard_mute_reconciles_the_mic_without_dropping_camera_and_share_changes() {
    let s = TestServer::new().await;
    let (path, _, host) = s.room().await;
    let mut owner = s.ws(&host["session_ticket"], true).await;
    let owner_id = event(&mut owner, "welcome").await["self_peer_id"].clone();
    let (mut guest, welcome) = s.guest_socket(&path, "Visitor").await;
    let id = &welcome["self_peer_id"];
    let mic = json!({"type":"update_media_state","audio_muted":false,"video_muted":true,"screen_sharing":false});
    send(&mut guest, mic.clone()).await;
    for ws in [&mut owner, &mut guest] {
        assert_mic(ws, id, false, false).await;
    }
    let block = allow_unmute(id, false);
    s.control(&path, &host, block.clone(), 200).await;
    for ws in [&mut owner, &mut guest] {
        assert_mic(ws, id, true, true).await;
        let applied = event(ws, "host_control_applied").await;
        assert_eq!(applied["by_peer_id"], owner_id);
        assert_eq!(applied["command"], block);
    }
    send(&mut guest, mic.clone()).await;
    assert_mic(&mut guest, id, true, true).await;
    let combined = json!({"type":"update_media_state","audio_muted":false,"video_muted":false,"screen_sharing":true});
    send(&mut guest, combined).await;
    for ws in [&mut owner, &mut guest] {
        let state = assert_mic(ws, id, true, true).await;
        assert_eq!(state["video_muted"], false);
        assert_eq!(state["screen_sharing"], true);
    }
    let (_late, roster) = s.guest_socket(&path, "Late").await;
    let target = roster["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["peer_id"] == *id)
        .unwrap();
    assert_eq!(target["unmute_blocked"], true);
    assert_eq!(target["audio_muted"], true);
    s.control(&path, &host, allow_unmute(id, true), 200).await;
    assert_mic(&mut guest, id, true, false).await;
    send(&mut guest, mic).await;
    assert_mic(&mut guest, id, false, false).await;
    s.control(&path, &host, block, 200).await;
    assert_mic(&mut guest, id, true, true).await;
    s.control(
        &path,
        &host,
        json!({"action":"request_unmute","peer_id":id}),
        200,
    )
    .await;
    assert_mic(&mut guest, id, true, false).await;
}

#[tokio::test]
async fn cohost_can_hard_mute_only_lower_roles_and_demotion_restores_room_policy() {
    let s = TestServer::new().await;
    let (path, _, host) = s.room().await;
    let host_id = &host["self_participant"]["peer_id"];
    s.control(
        &path,
        &host,
        json!({"action":"mute_all","allow_self_unmute":false}),
        200,
    )
    .await;
    let mut members = Vec::new();
    for name in ["Alice", "Bob", "Carol"] {
        let member=s.post(&format!("{path}/join"),json!({"display_name":name,"openid_access_token":format!("@{name}:hagency.org"),"passcode":"003210"})).await;
        assert_eq!(member["self_participant"]["unmute_blocked"], true);
        members.push(member);
    }
    let mut alice = s.ws(&members[0]["session_ticket"], false).await;
    event(&mut alice, "welcome").await;
    let alice_id = &members[0]["self_participant"]["peer_id"];
    let bob_id = &members[1]["self_participant"]["peer_id"];
    let carol_id = &members[2]["self_participant"]["peer_id"];
    let set_role = |id: &Value, enabled: bool| json!({"action":"set_co_host","peer_id":id,"is_cohost":enabled});
    s.control(&path, &members[0], allow_unmute(carol_id, false), 403)
        .await;
    for id in [alice_id, bob_id] {
        s.control(&path, &host, set_role(id, true), 200).await;
        assert_role(&mut alice, id, "co_host").await;
        assert_mic(&mut alice, id, true, false).await;
    }
    for id in [host_id, alice_id, bob_id] {
        s.control(&path, &members[0], allow_unmute(id, false), 403)
            .await;
    }
    s.control(&path, &host, allow_unmute(host_id, false), 403)
        .await;
    let (mut guest, welcome) = s.guest_socket(&path, "Guest").await;
    let guest_id = &welcome["self_peer_id"];
    for id in [carol_id, guest_id] {
        for allowed in [true, false] {
            s.control(&path, &members[0], allow_unmute(id, allowed), 200)
                .await;
            assert_mic(&mut alice, id, true, !allowed).await;
            assert_mic(&mut guest, id, true, !allowed).await;
        }
    }
    s.control(&path, &host, set_role(alice_id, false), 200)
        .await;
    assert_role(&mut alice, alice_id, "member").await;
    assert_mic(&mut alice, alice_id, true, true).await;
    s.control(&path, &members[0], allow_unmute(guest_id, true), 403)
        .await;
}

#[tokio::test]
async fn host_claim_throttles_each_identity_across_tickets_without_closing_the_socket() {
    let s = TestServer::new().await;
    let (path, m, host) = s.room().await;
    let mut owner = s.ws(&host["session_ticket"], false).await;
    event(&mut owner, "welcome").await;
    let (mut guest, _) = s.guest_socket(&path, "Visitor").await;
    let correct = m["host_passcode"].as_str().unwrap();
    let wrong = if correct == "000000" {
        "999999"
    } else {
        "000000"
    };
    for _ in 0..4 {
        assert_eq!(
            claim(&mut guest, wrong).await,
            denied("invalid_host_passcode")
        );
    }
    assert_eq!(claim(&mut guest, wrong).await, denied("too_many_attempts"));
    assert_eq!(
        claim(&mut guest, correct).await,
        denied("too_many_attempts")
    );
    send(&mut guest, json!({"type":"ping","ts_ms":7})).await;
    assert_eq!(event(&mut guest, "pong").await["ts_ms"], 7);
    guest.close(None).await.unwrap();
    event(&mut owner, "peer_left").await;
    let (mut retry, _) = s.guest_socket(&path, "Visitor").await;
    assert_eq!(
        claim(&mut retry, correct).await,
        denied("too_many_attempts")
    );
    // An independent claimant on the same LAN can still claim. The event helper
    // rejects any private result that appears on the observer socket.
    let (mut other, welcome) = s.guest_socket(&path, "Other").await;
    assert_eq!(claim(&mut other, correct).await["approved"], true);
    assert_role(&mut owner, &host["self_participant"]["peer_id"], "co_host").await;
    assert_role(&mut owner, &welcome["self_peer_id"], "host").await;
}

#[tokio::test]
async fn successful_claim_transfers_control_privately_and_lifts_unmute_block() {
    let s = TestServer::new().await;
    let (path, m, host) = s.room().await;
    let mut owner = s.ws(&host["session_ticket"], false).await;
    let old_id = event(&mut owner, "welcome").await["self_peer_id"].clone();
    let (mut guest, welcome) = s.guest_socket(&path, "Successor").await;
    let id = &welcome["self_peer_id"];
    let (mut observer, roster) = s.guest_socket(&path, "Observer").await;
    let observer_id = &roster["self_peer_id"];
    s.control(&path, &host, allow_unmute(id, false), 200).await;
    for ws in [&mut owner, &mut guest, &mut observer] {
        assert_mic(ws, id, true, true).await;
        event(ws, "host_control_applied").await;
    }
    let pin = m["host_passcode"].as_str().unwrap();
    let result = claim(&mut guest, pin).await;
    assert_eq!(
        result,
        json!({"type":"host_claim_result","approved":true,"host_passcode":pin})
    );
    for ws in [&mut owner, &mut observer] {
        assert_role(ws, &old_id, "co_host").await;
    }
    for ws in [&mut owner, &mut guest, &mut observer] {
        assert_role(ws, id, "host").await;
        assert_mic(ws, id, true, false).await;
    }
    let lock = json!({"action":"set_locked","locked":true});
    send(&mut guest, json!({"type":"host_control","command":lock})).await;
    for ws in [&mut owner, &mut guest, &mut observer] {
        let applied = event(ws, "host_control_applied").await;
        assert_eq!(applied["command"], lock);
        assert_eq!(applied["by_peer_id"], *id);
    }
    let preview = s.get(&format!("{path}/preview")).await;
    assert_eq!(preview["host_display_name"], "Successor");
    assert_eq!(preview["locked"], true);
    assert!(preview.get("host_passcode").is_none());
    s.control(&path, &host, allow_unmute(id, false), 403).await;
    send(
        &mut guest,
        json!({"type":"host_control","command":allow_unmute(observer_id,false)}),
    )
    .await;
    assert_mic(&mut observer, observer_id, true, true).await;
    // Only the new host can target a co-host.
    send(
        &mut guest,
        json!({"type":"host_control","command":allow_unmute(&old_id,false)}),
    )
    .await;
    assert_mic(&mut owner, observer_id, true, true).await;
    assert_mic(&mut owner, &old_id, true, true).await;
}

#[tokio::test]
async fn admission_uses_the_mute_policy_at_the_time_of_admission() {
    let s = TestServer::new().await;
    let (path, _, host) = s.room().await;
    s.control(
        &path,
        &host,
        json!({"action":"set_waiting_room","enabled":true}),
        200,
    )
    .await;
    let queued = s
        .post(
            &format!("{path}/join-guest"),
            json!({"display_name":"Visitor","passcode":"003210"}),
        )
        .await;
    let mut lobby = s.ws(&queued["wait_ticket"], true).await;
    s.control(
        &path,
        &host,
        json!({"action":"mute_all","allow_self_unmute":false}),
        200,
    )
    .await;
    s.control(&path, &host, json!({"action":"admit_all_waiting"}), 200)
        .await;
    let decision = event(&mut lobby, "waiting_room_decision").await;
    let mut ws = s.ws(&decision["session_ticket"], false).await;
    let welcome = event(&mut ws, "welcome").await;
    assert_eq!(welcome["participants"][0]["unmute_blocked"], true);
    s.control(
        &path,
        &host,
        json!({"action":"mute_all","allow_self_unmute":true}),
        200,
    )
    .await;
    assert_mic(&mut ws, &welcome["self_peer_id"], true, false).await;
}

#[tokio::test]
async fn guest_cohost_returns_to_guest_and_room_mute_policy_on_demotion() {
    let s = TestServer::new().await;
    let (path, _, host) = s.room().await;
    s.control(
        &path,
        &host,
        json!({"action":"mute_all","allow_self_unmute":false}),
        200,
    )
    .await;
    let join = s
        .post(
            &format!("{path}/join-guest"),
            json!({"display_name":"LAN","passcode":"003210"}),
        )
        .await;
    let participant = &join["self_participant"];
    assert!(participant["user_id"].is_null());
    assert_eq!(participant["role"], "guest");
    assert_eq!(participant["unmute_blocked"], true);
    let id = &participant["peer_id"];
    let mut guest = s.ws(&join["session_ticket"], false).await;
    event(&mut guest, "welcome").await;
    let (mut other, welcome) = s.guest_socket(&path, "Other").await;
    let other_id = &welcome["self_peer_id"];
    let cohost = |peer: &Value, enabled: bool| json!({"action":"set_co_host","peer_id":peer,"is_cohost":enabled});
    s.control(&path, &host, cohost(id, true), 200).await;
    for ws in [&mut guest, &mut other] {
        assert_role(ws, id, "co_host").await;
        assert_mic(ws, id, true, false).await;
    }
    s.control(&path, &join, allow_unmute(other_id, true), 200)
        .await;
    let denied = s
        .status(
            &format!("{path}/control"),
            json!({"session_ticket":join["session_ticket"],"command":cohost(other_id,true)}),
            403,
        )
        .await;
    assert_eq!(denied["code"], "host_required");
    s.control(&path, &host, cohost(id, false), 200).await;
    for ws in [&mut guest, &mut other] {
        assert_role(ws, id, "guest").await;
        assert_mic(ws, id, true, true).await;
    }
    s.control(&path, &join, allow_unmute(other_id, false), 403)
        .await;
}

fn resume(ticket: &Value, name: &str) -> Value {
    json!({"display_name":name,"resume_ticket":ticket})
}

#[tokio::test]
async fn browser_refresh_skips_lock_and_lobby_but_never_restores_a_guest_cohost() {
    let s = TestServer::new().await;
    let (path, m, host) = s.room().await;
    let mut owner = s.ws(&host["session_ticket"], false).await;
    event(&mut owner, "welcome").await;
    let guest = s
        .post(
            &format!("{path}/join-guest"),
            json!({"display_name":"Browser","passcode":"003210"}),
        )
        .await;
    let ticket = &guest["session_ticket"];
    let old_id = &guest["self_participant"]["peer_id"];
    let claims = hagency_meet_proto::verify_session_ticket(
        KEY.as_bytes(),
        ticket.as_str().unwrap(),
        m["server_now_ms"].as_i64().unwrap(),
    )
    .unwrap();
    assert_eq!(claims.peer_id, *old_id);
    assert_eq!(claims.meeting_code, m["meeting_code"]);
    let mut socket = s.ws(ticket, false).await;
    event(&mut socket, "welcome").await;
    for promote in [true, false] {
        s.control(
            &path,
            &host,
            json!({"action":"set_co_host","peer_id":old_id,"is_cohost":promote}),
            200,
        )
        .await;
        assert_role(
            &mut socket,
            old_id,
            if promote { "co_host" } else { "guest" },
        )
        .await;
    }
    s.control(
        &path,
        &host,
        json!({"action":"set_waiting_room","enabled":true}),
        200,
    )
    .await;
    s.control(
        &path,
        &host,
        json!({"action":"set_locked","locked":true}),
        200,
    )
    .await;
    socket.close(None).await.unwrap();
    event(&mut owner, "peer_left").await;

    let url = format!("{path}/guest-join");
    s.status(
        &url,
        json!({"display_name":"Other","passcode":"003210"}),
        403,
    )
    .await;
    let padded = json!(format!(" {} ", ticket.as_str().unwrap()));
    let refreshed = s.post(&url, resume(&padded, "  ")).await;
    assert_eq!(refreshed["state"], "joined");
    assert_ne!(refreshed["session_ticket"], *ticket);
    assert_ne!(refreshed["self_participant"]["peer_id"], *old_id);
    assert_eq!(refreshed["self_participant"]["display_name"], "Browser");
    assert_eq!(refreshed["self_participant"]["role"], "guest");
    s.control(
        &path,
        &refreshed,
        json!({"action":"set_locked","locked":false}),
        403,
    )
    .await;
    let mut fresh = s.ws(&refreshed["session_ticket"], true).await;
    assert_eq!(
        event(&mut fresh, "welcome").await["self_peer_id"],
        refreshed["self_participant"]["peer_id"]
    );
    let owner_refresh = s
        .post(&url, resume(&host["session_ticket"], "Verified owner"))
        .await;
    assert_eq!(
        owner_refresh["self_participant"]["user_id"],
        "@host:hagency.org"
    );
    assert_eq!(owner_refresh["self_participant"]["role"], "host");
    let renamed = s
        .post(&url, resume(&refreshed["session_ticket"], " New name "))
        .await;
    assert_eq!(renamed["self_participant"]["display_name"], "New name");
    s.control(
        &path,
        &host,
        json!({
            "action":"kick_peer","peer_id":renamed["self_participant"]["peer_id"],"ban_rejoin":true
        }),
        200,
    )
    .await;
    for banned in [
        ticket,
        &refreshed["session_ticket"],
        &renamed["session_ticket"],
    ] {
        assert_eq!(
            s.status(&url, resume(banned, "Another name"), 403).await["code"],
            "banned"
        );
    }
}

#[tokio::test]
async fn resume_rejects_expired_tampered_wrong_room_and_ended_tickets_with_pin_fallback() {
    let s = TestServer::new().await;
    let (path, _, host) = s.room().await;
    let (other, _, _) = s.room().await;
    let url = format!("{path}/join-guest");
    let guest = s
        .post(&url, json!({"display_name":"Browser","passcode":"003210"}))
        .await;
    let ticket = guest["session_ticket"].as_str().unwrap();
    let mut claims = hagency_meet_proto::verify_session_ticket(KEY.as_bytes(), ticket, 0).unwrap();
    claims.exp_ms = 1;
    let expired = hagency_meet_proto::sign_session_ticket(KEY.as_bytes(), &claims);
    for invalid in [expired, format!("{ticket}x"), "not-a-ticket".into()] {
        assert_eq!(
            s.status(&url, resume(&json!(invalid), "Visitor"), 403)
                .await["code"],
            "invalid_passcode"
        );
    }
    let request = resume(&guest["session_ticket"], "Visitor");
    assert_eq!(
        s.status(&format!("{other}/guest-join"), request.clone(), 403)
            .await["code"],
        "invalid_passcode"
    );
    let fallback = s
        .post(
            &url,
            json!({"display_name":"Normal","resume_ticket":"bad","passcode":"003210"}),
        )
        .await;
    assert_eq!(fallback["state"], "joined");
    s.control(&path, &host, json!({"action":"end_meeting_for_all"}), 200)
        .await;
    s.status(&url, request, 404).await;
}

#[tokio::test]
async fn waiting_ticket_cannot_resume_but_admitted_ticket_survives_scheduled_restart() {
    let s = TestServer::new().await;
    let (path, _, host) = s.room_with_end(Some(4102444800000)).await;
    s.control(
        &path,
        &host,
        json!({"action":"set_waiting_room","enabled":true}),
        200,
    )
    .await;
    let url = format!("{path}/join-guest");
    let waiting = s
        .post(&url, json!({"display_name":"Visitor","passcode":"003210"}))
        .await;
    let wait = &waiting["wait_ticket"];
    let raw = wait.as_str().unwrap();
    assert!(hagency_meet_proto::verify_wait_ticket(KEY.as_bytes(), raw, 0).is_ok());
    assert!(hagency_meet_proto::verify_session_ticket(KEY.as_bytes(), raw, 0).is_err());
    s.status(&url, resume(wait, "Visitor"), 403).await;
    let mut lobby = s.ws(wait, true).await;
    s.control(
        &path,
        &host,
        json!({"action":"admit_waiting","wait_id":waiting["wait_id"]}),
        200,
    )
    .await;
    let decision = event(&mut lobby, "waiting_room_decision").await;
    assert_eq!(decision["admitted"], true);
    s.status(&url, resume(wait, "Visitor"), 403).await;
    s.control(
        &path,
        &host,
        json!({"action":"set_locked","locked":true}),
        200,
    )
    .await;
    let s = s.restart().await;
    let refreshed = s
        .post(&url, resume(&decision["session_ticket"], &"x".repeat(257)))
        .await;
    assert_eq!(refreshed["state"], "joined");
    assert_eq!(refreshed["self_participant"]["display_name"], "Visitor");
    assert_ne!(refreshed["self_participant"]["peer_id"], waiting["wait_id"]);
    let mut ws = s.ws(&refreshed["session_ticket"], false).await;
    event(&mut ws, "welcome").await;
}

#[tokio::test]
async fn previous_pmi_instance_cannot_resume_after_owner_reuses_the_code() {
    let s = TestServer::new().await;
    let create =
        json!({"title":"Personal","openid_access_token":"@owner:hagency.org","use_pmi":true});
    let first = s.post(MEET, create.clone()).await;
    let path = format!("{MEET}/{}", first["meeting_code"].as_str().unwrap());
    let owner = s
        .post(
            &format!("{path}/join"),
            json!({"display_name":"Owner","openid_access_token":"@owner:hagency.org"}),
        )
        .await;
    let url = format!("{path}/join-guest");
    let guest = s
        .post(
            &url,
            json!({"display_name":"Visitor","passcode":first["passcode"]}),
        )
        .await;
    s.control(&path, &owner, json!({"action":"end_meeting_for_all"}), 200)
        .await;
    let next = s.post(MEET, create).await;
    assert_eq!(next["meeting_code"], first["meeting_code"]);
    assert_ne!(next["meeting_id"], first["meeting_id"]);
    for old in [owner, guest] {
        s.status(&url, resume(&old["session_ticket"], "Visitor"), 403)
            .await;
    }
}

#[tokio::test]
async fn personal_agents_are_sanitized_broadcast_only_on_change_and_visible_to_late_joiners() {
    let s = TestServer::new().await;
    let (path, _, host) = s.room().await;
    let mut owner = s.ws(&host["session_ticket"], false).await;
    event(&mut owner, "welcome").await;
    let (mut guest, welcome) = s.guest_socket(&path, "Browser").await;
    let id = &welcome["self_peer_id"];
    let joined = event(&mut owner, "peer_joined").await;
    assert_eq!(joined["participant"]["peer_id"], *id);
    assert_eq!(joined["participant"]["personal_agent_count"], 0);
    assert!(joined["participant"].get("personal_agents").is_none());
    let update = |agents: Value| json!({"type":"update_personal_agents","agents":agents});
    let names = json!([
        "Notes",
        "助手",
        "界".repeat(32),
        "Four",
        "Five",
        "Six",
        "Seven",
        "Eight"
    ]);
    send(
        &mut guest,
        update(json!([
            "  Notes  ",
            "NOTES",
            "  ",
            "助\n手",
            "界".repeat(50),
            "Four",
            "Five",
            "Six",
            "Seven",
            "Eight",
            "Nine"
        ])),
    )
    .await;
    let expected = json!({"type":"peer_agents_updated","peer_id":id,"personal_agent_count":8,"personal_agents":names});
    for ws in [&mut owner, &mut guest] {
        assert_eq!(event(ws, "peer_agents_updated").await, expected);
    }
    let (mut late, roster) = s.guest_socket(&path, "Late").await;
    let participants = roster["participants"].as_array().unwrap();
    assert_eq!(participants.len(), 3);
    for peer in participants {
        if peer["peer_id"] == *id {
            assert_eq!(peer["personal_agent_count"], 8);
            assert_eq!(peer["personal_agents"], names);
        } else {
            assert_eq!(peer["personal_agent_count"], 0);
        }
    }
    // An equivalent update must not precede the clear on any socket.
    send(&mut guest, update(names)).await;
    send(&mut guest, update(json!([]))).await;
    for ws in [&mut owner, &mut guest, &mut late] {
        assert_eq!(
            event(ws, "peer_agents_updated").await,
            json!({
                "type":"peer_agents_updated","peer_id":id,"personal_agent_count":0,"personal_agents":[]
            })
        );
    }
}

#[tokio::test]
async fn anonymous_creator_ticket_proves_admission_but_cannot_restore_host_privileges() {
    let s = TestServer::new().await;
    let m = s.post(MEET, json!({"title":"Anonymous"})).await;
    let path = format!("{MEET}/{}", m["meeting_code"].as_str().unwrap());
    let creator = s
        .post(
            &format!("{path}/join"),
            json!({"display_name":"Creator","pwd_token":m["pwd_token"]}),
        )
        .await;
    assert_eq!(creator["self_participant"]["role"], "host");
    let url = format!("{path}/guest-join");
    let next = s
        .post(
            &url,
            json!({"display_name":"Other","passcode":m["passcode"]}),
        )
        .await;
    let mut ws = s.ws(&next["session_ticket"], false).await;
    event(&mut ws, "welcome").await;
    assert_eq!(
        claim(&mut ws, m["host_passcode"].as_str().unwrap()).await["approved"],
        true
    );
    let resumed = s
        .post(&url, resume(&creator["session_ticket"], "Creator"))
        .await;
    assert_eq!(resumed["self_participant"]["role"], "guest");
    assert!(resumed["self_participant"]["user_id"].is_null());
    s.control(
        &path,
        &resumed,
        json!({"action":"set_locked","locked":true}),
        403,
    )
    .await;
}

mod wasm_dist {
    use super::*;
    use reqwest::header::{
        CACHE_CONTROL, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, REFERRER_POLICY, VARY,
    };
    use std::fs;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const INDEX: &str =
        r#"<!doctype html><script type="module" src="/wasm/boot.js?v=123"></script>"#;
    const IMMUTABLE: &str = "public, max-age=31536000, immutable";

    async fn server() -> TestServer {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("dist");
        fs::create_dir_all(root.join("nested")).unwrap();
        for (name, data) in [
            ("index.html", INDEX),
            ("app.wasm", "plain"),
            ("app.wasm.gz", "gzip"),
            ("app.wasm.br", "br"),
            (".env", "private"),
            ("nested/boot.js", "export {}"),
        ] {
            fs::write(root.join(name), data).unwrap();
        }
        fs::write(dir.path().join("secret"), "secret").unwrap();
        TestServer::configured(dir, None, move |cfg, _| {
            cfg.meet_web_dist_dir = Some(root.join("nested/.."))
        })
        .await
    }

    #[tokio::test]
    async fn deep_links_and_api_stay_uncached() {
        let s = server().await;
        for path in [
            "/",
            "/j/844128025",
            "/room/",
            "/api/v1/regions",
            "/healthz",
            "/api/v1/meetings",
        ] {
            let res = s
                .http
                .get(format!("{}{path}", s.base))
                .send()
                .await
                .unwrap();
            assert_eq!(res.status(), 200);
            assert_eq!(res.headers()[CACHE_CONTROL], "no-store");
            assert_eq!(res.headers()[REFERRER_POLICY], "no-referrer");
            if !path.starts_with("/api/") && path != "/healthz" {
                assert_eq!(res.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
                assert_eq!(res.text().await.unwrap(), INDEX);
            }
        }
        let fallback = TestServer::new().await;
        let res = fallback
            .http
            .get(format!("{}/wasm/index.html", fallback.base))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 404);
        assert_eq!(res.headers()[VARY], "Accept-Encoding");
    }

    #[tokio::test]
    async fn encoding_priority_exclusions_and_head() {
        let s = server().await;
        let url = format!("{}/wasm/app.wasm?v=abc123", s.base);
        for (accept, encoding, body) in [
            ("gzip, br", Some("br"), "br"),
            ("gzip", Some("gzip"), "gzip"),
            ("br;q=0, gzip", Some("gzip"), "gzip"),
            ("*, BR; Q=0.0", Some("gzip"), "gzip"),
            ("gzip;q=0, br;q=0.000", None, "plain"),
            ("identity", None, "plain"),
        ] {
            for method in [reqwest::Method::GET, reqwest::Method::HEAD] {
                let res = s
                    .http
                    .request(method.clone(), &url)
                    .header("accept-encoding", accept)
                    .send()
                    .await
                    .unwrap();
                assert_eq!(res.status(), 200);
                let h = res.headers();
                assert_eq!(h[CONTENT_TYPE], "application/wasm");
                assert_eq!(h[CACHE_CONTROL], IMMUTABLE);
                assert_eq!(h[VARY], "Accept-Encoding");
                assert_eq!(
                    h.get(CONTENT_ENCODING).map(|v| v.to_str().unwrap()),
                    encoding
                );
                assert_eq!(h[CONTENT_LENGTH], body.len().to_string());
                assert_eq!(
                    res.bytes().await.unwrap().as_ref(),
                    if method == reqwest::Method::HEAD {
                        b"" as &[u8]
                    } else {
                        body.as_bytes()
                    }
                );
            }
        }
    }

    #[tokio::test]
    async fn asset_mime_and_cache_policy() {
        let s = server().await;
        let js = "application/javascript; charset=utf-8";
        for (file, mime, immutable) in [
            ("nested/boot.js", js, false),
            ("boot.012345abcdef.mjs", js, true),
            ("theme.css", "text/css; charset=utf-8", false),
            ("cjk.ttf", "font/ttf", true),
            ("bold.otf", "font/otf", true),
            ("icons.woff2", "font/woff2", true),
            ("vector.svg", "image/svg+xml", false),
            ("icon.png", "image/png", false),
            ("data.json", "application/json; charset=utf-8", false),
            ("page.html", "text/html; charset=utf-8", false),
            ("data.bin", "application/octet-stream", false),
        ] {
            fs::write(s.dir.path().join("dist").join(file), "asset").unwrap();
            let res = s
                .http
                .get(format!("{}/wasm/{file}?rev=abc", s.base))
                .send()
                .await
                .unwrap();
            assert_eq!(res.status(), 200);
            assert_eq!(res.headers()[CONTENT_TYPE], mime);
            assert_eq!(
                res.headers()[CACHE_CONTROL],
                if immutable {
                    IMMUTABLE
                } else {
                    "public, max-age=300"
                }
            );
            assert_eq!(res.headers()["x-content-type-options"], "nosniff");
            assert_eq!(res.text().await.unwrap(), "asset");
        }
    }

    // A normal URL client removes dot segments before sending the request.
    async fn raw_not_found(s: &TestServer, path: &str) {
        let mut stream = TcpStream::connect(s.base.trim_start_matches("http://"))
            .await
            .unwrap();
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nAccept-Encoding: br, gzip\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        assert!(response.starts_with("HTTP/1.1 404"), "{path}: {response}");
    }

    #[tokio::test]
    async fn rejects_traversal_and_hidden_paths() {
        let s = server().await;
        for path in [
            "/wasm/",
            "/wasm//index.html",
            "/wasm/../index.html",
            "/wasm/%2e%2e/secret",
            "/wasm/..%2Fsecret",
            "/wasm/%2Findex.html",
            "/wasm/.env",
            "/wasm/%2eenv",
            "/wasm/nested/./boot.js",
            "/wasm/nested",
        ] {
            raw_not_found(&s, path).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rejects_escaping_symlinks_including_precompressed_and_shell() {
        use std::os::unix::fs::symlink;
        let s = server().await;
        let dist = s.dir.path().join("dist");
        for path in ["escape", "app.wasm.br", "index.html"] {
            let link = dist.join(path);
            if link.exists() {
                fs::remove_file(&link).unwrap();
            }
            symlink("../secret", link).unwrap();
            raw_not_found(&s, &format!("/wasm/{path}")).await;
        }
        raw_not_found(&s, "/wasm/app.wasm").await;
        raw_not_found(&s, "/").await;
        symlink(".env", dist.join("public")).unwrap();
        raw_not_found(&s, "/wasm/public").await;
        symlink("..", dist.join("outside")).unwrap();
        raw_not_found(&s, "/wasm/outside/secret").await;
    }

    #[tokio::test]
    async fn missing_or_non_file_index_fails_at_startup() {
        let dir = tempfile::tempdir().unwrap();
        for is_dir in [false, true] {
            if is_dir {
                fs::create_dir(dir.path().join("index.html")).unwrap();
            }
            let cfg = Config::parse_from([
                "meet",
                "--meet-hmac-secret",
                KEY,
                "--meet-web-dist-dir",
                dir.path().to_str().unwrap(),
            ]);
            let message = router(cfg).await.unwrap_err().to_string();
            assert!(
                message.contains("MEET_WEB_DIST_DIR") && message.contains("index.html"),
                "{message}"
            );
        }
    }
}
