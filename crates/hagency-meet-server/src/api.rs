use crate::{auth::bearer, hub::Join, ws, ApiError, App, Result};
use axum::{
    extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State},
    http::{header, HeaderMap, HeaderValue},
    routing::{get, post},
    Json, Router,
};
use hagency_meet_proto::{
    CreateMeetingRequest, HostControlCommand, JoinGuestRequest, JoinMeetingOutcome,
    JoinMeetingRequest, MeetingCode, MeetingInfo, MeetingStatus,
};
use hagency_meet_web::{APP_JS, STYLES_CSS};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use tower_http::{cors::CorsLayer, set_header::SetResponseHeaderLayer};

mod web_dist;

pub(crate) fn routes() -> Router<App> {
    let page = get(web_dist::shell);
    Router::new()
        .route("/", page.clone())
        .route("/j/{code}", page.clone())
        .route("/room/", page)
        .route(
            "/assets/styles.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    STYLES_CSS,
                )
            }),
        )
        .route(
            "/assets/app.js",
            get(|| async {
                (
                    [(
                        header::CONTENT_TYPE,
                        "application/javascript; charset=utf-8",
                    )],
                    APP_JS,
                )
            }),
        )
        .route("/healthz", get(health))
        .route(
            "/api/v1/regions",
            get(|State(app): State<App>| async move {
                Json(app.config.regions().expect("validated at startup"))
            }),
        )
        .route("/api/v1/meetings", get(list).post(create))
        .route("/api/v1/meetings/{code}/preview", get(preview))
        .route("/api/v1/meetings/{code}/join", post(join))
        .route("/api/v1/meetings/{code}/join-guest", post(guest))
        .route("/api/v1/meetings/{code}/guest-join", post(guest))
        .route("/api/v1/meetings/{code}/control", post(control))
        .route("/api/v1/ws", get(ws::upgrade))
        .route("/matrix-rtc/sfu/get", post(matrix_rtc))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .route("/api/v1/cascade", get(crate::cascade::upgrade))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
        // Assets set their own cache policy. Keep the shell and API uncached.
        .route(
            "/wasm/{*path}",
            get(web_dist::asset).layer(SetResponseHeaderLayer::overriding(
                header::VARY,
                HeaderValue::from_static("Accept-Encoding"),
            )),
        )
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ))
        .layer(CorsLayer::permissive())
}

fn normalize(raw: &str) -> Result<String> {
    let code = MeetingCode::parse(raw).map_err(|_| ApiError::bad("invalid_code"))?;
    if raw != code.digits() && raw != code.formatted() && raw != code.formatted().replace('-', " ")
    {
        return Err(ApiError::bad("invalid_code"));
    }
    Ok(code.digits().to_owned())
}

async fn health(State(app): State<App>) -> Result<Json<Value>> {
    let active = app
        .run(|hub, _| Ok(hub.rooms.values().filter(|r| r.active_count() > 0).count()))
        .await?;
    Ok(Json(
        json!({"ok":true,"service":"hagency-meet-server","active_meetings":active}),
    ))
}
async fn create(
    State(app): State<App>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<CreateMeetingRequest>,
) -> Result<Json<MeetingInfo>> {
    let user = app
        .optional_user(req.openid_access_token.as_deref(), &headers)
        .await?;
    let ip = app.client_ip(addr.ip(), &headers);
    app.run(move |hub, cfg| {
        match user {
            Some(user) => hub.create(cfg, Some(user), req, false),
            None => hub.create_anonymous(cfg, ip, req),
        }
        .map(Json)
    })
    .await
}
async fn list(State(app): State<App>) -> Result<Json<Vec<MeetingInfo>>> {
    app.run(|hub, _| {
        hub.sweep()?;
        let mut rooms: Vec<_> = hub
            .rooms
            .values()
            .filter(|r| {
                !r.record.rtc
                    && r.record.info.status != MeetingStatus::Ended
                    && (r.active_count() > 0 || (!r.is_pmi() && r.has_schedule()))
            })
            .map(|r| {
                let mut info = r.info();
                info.host_user_id = None;
                info.matrix_room_id = None;
                info
            })
            .collect();
        rooms.sort_by_key(|m| m.scheduled_start_ms);
        Ok(Json(rooms))
    })
    .await
}
async fn preview(State(app): State<App>, Path(raw): Path<String>) -> Result<Json<Value>> {
    let code = normalize(&raw)?;
    app.fetch_room(&code).await?;
    app.run(move|hub,_|{
        let m=hub.rooms.get(&code).ok_or(ApiError::MISSING)?.info();
        Ok(Json(json!({
            "meeting_code":m.meeting_code,"formatted_code":m.formatted_code,"title":m.title,
            "host_display_name":m.host_display_name,"status":m.status,"has_passcode":m.has_passcode,
            "guest_join_policy":m.guest_join_policy,"locked":m.locked,"participant_count":m.participant_count,
            "live_started_at_ms":m.live_started_at_ms,"server_now_ms":m.server_now_ms,
            "recording_active":m.recording_active,"has_host_passcode":m.has_host_passcode,
        })))
    }).await
}

#[derive(Deserialize)]
struct Invite {
    pwd: Option<String>,
}

async fn join(
    State(app): State<App>,
    Path(raw): Path<String>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(invite): Query<Invite>,
    Json(req): Json<JoinMeetingRequest>,
) -> Result<Json<JoinMeetingOutcome>> {
    let code = normalize(&raw)?;
    app.fetch_room(&code).await?;
    let user = app
        .optional_user(req.openid_access_token.as_deref(), &headers)
        .await?;
    let args = Join {
        user,
        name: req.display_name,
        ip: app.client_ip(addr.ip(), &headers),
        pass: req.passcode,
        token: req.pwd_token.or(invite.pwd),
        resume_ticket: None,
        matrix_rtc: false,
    };
    app.run(move |hub, cfg| hub.join(cfg, &code, args).map(Json))
        .await
}

async fn guest(
    State(app): State<App>,
    Path(raw): Path<String>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<JoinGuestRequest>,
) -> Result<Json<JoinMeetingOutcome>> {
    let code = normalize(&raw)?;
    app.fetch_room(&code).await?;
    let args = Join {
        user: None,
        name: req.display_name,
        ip: app.client_ip(addr.ip(), &headers),
        pass: req.passcode,
        token: None,
        resume_ticket: req.resume_ticket,
        matrix_rtc: false,
    };
    app.run(move |hub, cfg| hub.join(cfg, &code, args).map(Json))
        .await
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Control {
    Wrapped {
        session_ticket: Option<String>,
        command: HostControlCommand,
    },
    Direct(HostControlCommand),
}
async fn control(
    State(app): State<App>,
    Path(raw): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Control>,
) -> Result<Json<Value>> {
    let code = normalize(&raw)?;
    let (ticket, cmd) = match body {
        Control::Direct(cmd) => (None, cmd),
        Control::Wrapped {
            session_ticket,
            command,
        } => (session_ticket, command),
    };
    let ticket = ticket
        .or_else(|| bearer(&headers).map(str::to_owned))
        .ok_or(ApiError::TICKET)?;
    app.run(move |hub, cfg| hub.control(cfg, &code, &ticket, cmd))
        .await?;
    Ok(Json(json!({"ok":true})))
}

#[derive(Deserialize)]
struct MatrixToken {
    access_token: String,
}
#[derive(Deserialize)]
struct MatrixCall {
    #[serde(alias = "room_id", alias = "matrix_room_id")]
    room: String,
    openid_token: Option<MatrixToken>,
    openid_access_token: Option<String>,
    device_id: Option<String>,
}

async fn matrix_rtc(
    State(app): State<App>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<MatrixCall>,
) -> Result<Json<Value>> {
    if !req.room.starts_with('!') || req.room.len() > 255 || req.room.len() < 2 {
        return Err(ApiError::bad("invalid_room"));
    }
    let token = req
        .openid_token
        .map(|t| t.access_token)
        .or(req.openid_access_token);
    let user = app
        .verify(token.as_deref().or_else(|| bearer(&headers)))
        .await?;
    app.verify_membership(&req.room, &user).await?;
    let ip = app.client_ip(addr.ip(), &headers);
    app.run(move |hub, cfg| {
        // A user-supplied matrix_room_id on a passcode meeting must never provide
        // a side door through the authenticated MatrixRTC endpoint.
        let existing = hub
            .rooms
            .values()
            .find(|r| r.record.rtc && r.record.info.matrix_room_id.as_ref() == Some(&req.room));
        let code = if let Some(room) = existing {
            room.record.info.meeting_code.clone()
        } else {
            let create = CreateMeetingRequest {
                title: "Matrix call".into(),
                use_pmi: false,
                passcode: None,
                host_passcode: None,
                guest_join_policy: Default::default(),
                scheduled_start_ms: None,
                scheduled_end_ms: None,
                matrix_room_id: Some(req.room.clone()),
                openid_access_token: None,
                host_display_name: Some(user.clone()),
            };
            hub.create(cfg, Some(user.clone()), create, true)?
                .meeting_code
        };
        let joined = hub.join(
            cfg,
            &code,
            Join {
                user: Some(user.clone()),
                name: user.clone(),
                ip,
                pass: None,
                token: None,
                resume_ticket: None,
                matrix_rtc: true,
            },
        )?;
        let JoinMeetingOutcome::Joined {
            session_ticket,
            ws_url,
            ..
        } = &joined
        else {
            return Err(ApiError::INTERNAL);
        };
        let mut body = serde_json::to_value(&joined)?;
        body["url"] = json!(ws_url);
        body["jwt"] = json!(crate::auth::rtc_jwt(
            cfg.secret(),
            &user,
            req.device_id.as_deref().unwrap_or(""),
            &req.room,
            session_ticket
        ));
        Ok(Json(body))
    })
    .await
}
