use crate::{
    auth::{random_id, sign, AttemptKey, Attempts},
    cascade::{Mesh, RemotePeer},
    media::Media,
    now_ms,
    sharing::PendingTakeover,
    store::{sanitize, Store, Stored},
    ApiError, Config, Result,
};
use hagency_meet_proto::{
    sign_session_ticket, sign_wait_ticket, verify_session_ticket, CreateMeetingRequest,
    GuestJoinPolicy, JoinMeetingOutcome, MeetingInfo, MeetingStatus, ParticipantRole as Role,
    ParticipantSummary, ServerSignalMsg as Event, SessionTicketClaims,
};
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};

pub(crate) const SESSION_TTL: Duration = Duration::from_secs(300);
const CREATE_WINDOW: Duration = Duration::from_secs(600);
const CREATE_LIMIT: usize = 20;
const WAIT_TTL: Duration = Duration::from_secs(1800);
// The five-minute WS handshake deadline is independent of a tab's refresh window.
const RESUME_TTL: Duration = Duration::from_secs(24 * 60 * 60);

pub(crate) struct Peer {
    pub summary: ParticipantSummary,
    pub identity: String,
    pub tx: Option<mpsc::Sender<Event>>,
    pub created: Instant,
    pub can_unmute: bool,
}
impl Peer {
    fn claims(&self, info: &MeetingInfo, ttl: Duration) -> SessionTicketClaims {
        let expires = now_ms() + ttl.as_millis() as i64;
        SessionTicketClaims {
            meeting_code: info.meeting_code.clone(),
            peer_id: self.summary.peer_id.clone(),
            user_id: self.summary.user_id.clone(),
            display_name: self.summary.display_name.clone(),
            role: self.summary.role,
            exp_ms: info
                .scheduled_end_ms
                .map_or(expires, |end| end.min(expires)),
        }
    }

    pub fn admit(&self, cfg: &Config, db: &Store, record: &Stored) -> Result<String> {
        let claims = self.claims(&record.info, RESUME_TTL);
        if !record.rtc {
            db.admit(
                &record.info.meeting_id,
                &claims.peer_id,
                &self.identity,
                claims.exp_ms,
            )?;
        }
        Ok(sign_session_ticket(cfg.secret().as_bytes(), &claims))
    }

    pub fn moderator(&self) -> bool {
        matches!(self.summary.role, Role::Host | Role::CoHost)
    }
    pub fn valid(&self) -> bool {
        self.tx.is_some() || self.created.elapsed() < SESSION_TTL
    }
    pub fn set_unmute_allowed(&mut self, allowed: bool) {
        self.can_unmute = allowed;
        self.summary.unmute_blocked = !allowed;
        if !allowed {
            self.summary.audio_muted = true;
        }
    }

    pub fn set_role(&mut self, role: Role, allow_self_unmute: bool) -> Event {
        self.summary.role = role;
        self.set_unmute_allowed(self.moderator() || allow_self_unmute);
        Event::PeerRoleUpdated {
            peer_id: self.summary.peer_id.clone(),
            role,
        }
    }

    pub fn update(&self) -> Event {
        let s = &self.summary;
        Event::PeerMediaUpdated {
            peer_id: s.peer_id.clone(),
            audio_muted: s.audio_muted,
            unmute_blocked: !self.can_unmute,
            video_muted: s.video_muted,
            screen_sharing: s.screen_sharing,
            hand_raised: s.hand_raised,
            speaking_level: s.speaking_level,
        }
    }
    pub fn send(&self, msg: Event) {
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(msg);
        }
    }
}
pub(crate) struct Waiter {
    pub peer: Option<Peer>,
    pub arrival: Event,
    pub decision: watch::Sender<Option<Event>>,
    pub created: Instant,
}
impl Waiter {
    pub fn valid(&self) -> bool {
        self.created.elapsed()
            < if self.peer.is_some() {
                WAIT_TTL
            } else {
                SESSION_TTL
            }
    }
}

pub(crate) struct Room {
    pub mesh: Arc<Mesh>,
    pub remote_peers: HashMap<String, RemotePeer>,
    pub remote_waiting: HashMap<String, (String, Event)>,
    pub reconnecting: Option<Instant>,
    pub record: Stored,
    pub had_active_participant: bool,
    pub created_instant: Instant,
    pub sessions: HashMap<String, Peer>,
    pub waiting: HashMap<String, Waiter>,
    pub media: Media,
    pub pending_takeover: Option<PendingTakeover>,
    pub takeover_grant: Option<(String, Instant)>,
    pub recorders: Vec<(String, String)>,
}

pub(crate) struct Hub {
    pub mesh: Arc<Mesh>,
    pub db: Store,
    pub rooms: HashMap<String, Room>,
    attempts: Attempts,
    creations: HashMap<IpAddr, Vec<Instant>>,
}

pub(crate) struct Join {
    pub user: Option<String>,
    pub name: String,
    pub ip: IpAddr,
    pub pass: Option<String>,
    pub token: Option<String>,
    pub resume_ticket: Option<String>,
    pub matrix_rtc: bool,
}

impl Join {
    fn display_name(&self) -> Option<&str> {
        let name = self.name.trim();
        (!name.is_empty() && name.len() <= 256).then_some(name)
    }

    // A stale ticket falls back to normal guest admission. A banned identity
    // must not be able to escape the ban by supplying a new display name.
    fn resume(
        &mut self,
        cfg: &Config,
        db: &Store,
        info: &MeetingInfo,
        now: i64,
    ) -> Result<Option<String>> {
        let Some(ticket) = self
            .resume_ticket
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        else {
            return Ok(None);
        };
        let Ok(claims) = verify_session_ticket(cfg.secret().as_bytes(), ticket, now) else {
            return Ok(None);
        };
        if claims.meeting_code != info.meeting_code {
            return Ok(None);
        }
        let Some(identity) = db.admission(&info.meeting_id, &claims.peer_id, now)? else {
            return Ok(None);
        };
        if db.banned(&info.meeting_id, &identity)? {
            return Err(ApiError::forbidden("banned"));
        }
        if self.display_name().is_none() {
            self.name = claims.display_name;
        }
        // A ticket proves admission, not a prior moderator grant. Only the
        // meeting's verified Matrix owner keeps host privileges on this route.
        self.user = claims
            .user_id
            .filter(|id| Some(id) == info.host_user_id.as_ref());
        Ok(Some(identity))
    }
}

impl Hub {
    pub fn new(cfg: &Config) -> Result<Self> {
        let db = Store::open(&cfg.database_path)?;
        let mesh = Mesh::new(cfg);
        let regional = cfg.meet_node_id != "default"
            || cfg.meet_peer_cascade_urls.is_some()
            || cfg.meet_region_edges.is_some();
        let rooms = db
            .load()?
            .into_iter()
            .map(|mut r| {
                let code = r.info.meeting_code.clone();
                if regional {
                    r.info.join_url = cfg.join_url(&code);
                }
                let mut room = Room::new(r, mesh.clone());
                // A restarted regional node has no sockets until the first snapshot.
                // Don't end the other region's live call while the dialer reconnects.
                if room.had_active_participant && regional {
                    room.reconnecting = Some(Instant::now());
                }
                (code, room)
            })
            .collect();
        let mut hub = Self {
            mesh,
            db,
            rooms,
            attempts: Attempts::default(),
            creations: HashMap::new(),
        };
        hub.sweep()?;
        Ok(hub)
    }
    pub fn sweep(&mut self) -> Result<()> {
        self.attempts.prune();
        self.creations
            .retain(|_, times| times.last().is_some_and(|t| t.elapsed() < CREATE_WINDOW));
        let now = now_ms();
        self.db.prune_admissions(now)?;
        for room in self.rooms.values_mut() {
            room.expire_sharing();
            room.waiting.retain(|_, w| w.valid());
            room.remote_waiting.retain(|_, (_, event)| {
                matches!(event,Event::WaitingGuestArrived { joined_at_ms, .. }
                    if now.saturating_sub(*joined_at_ms) < WAIT_TTL.as_millis() as i64)
            });
            room.sessions.retain(|_, s| s.valid());
            room.settle(&self.db, now)?;
        }
        self.rooms
            .retain(|_, room| room.record.info.status != MeetingStatus::Ended);
        Ok(())
    }

    // A socket can finish after a kick, explicit end or even PMI reuse.
    pub fn disconnect(&mut self, code: &str, ticket: &str, reason: &str) -> Result<()> {
        let Some(room) = self.rooms.get_mut(code) else {
            return Ok(());
        };
        let Some(peer) = room.sessions.remove(ticket) else {
            return Ok(());
        };
        if peer.tx.is_some() {
            room.disconnect(peer, reason);
            room.settle(&self.db, now_ms())?;
            if room.record.info.status == MeetingStatus::Ended {
                self.rooms.remove(code);
            }
        }
        Ok(())
    }

    pub fn create_anonymous(
        &mut self,
        cfg: &Config,
        ip: IpAddr,
        req: CreateMeetingRequest,
    ) -> Result<MeetingInfo> {
        if req.use_pmi {
            return Err(ApiError::OPENID);
        }
        // The hub lock serializes the check, creation and debit of this rolling window.
        if let Some(times) = self.creations.get_mut(&ip) {
            times.retain(|t| t.elapsed() < CREATE_WINDOW);
            if times.len() >= CREATE_LIMIT {
                return Err(ApiError(
                    axum::http::StatusCode::TOO_MANY_REQUESTS,
                    "creation_rate_limited",
                ));
            }
        }
        let info = self.create(cfg, None, req, false)?;
        self.creations.entry(ip).or_default().push(Instant::now());
        Ok(info)
    }

    pub fn create(
        &mut self,
        cfg: &Config,
        user: Option<String>,
        req: CreateMeetingRequest,
        rtc: bool,
    ) -> Result<MeetingInfo> {
        let (record, info) = self.db.create(cfg, user, req, rtc)?;
        let room = Room::new(record, self.mesh.clone());
        room.publish_state();
        self.rooms.insert(info.meeting_code.clone(), room);
        Ok(info)
    }

    pub fn claim_host(&mut self, cfg: &Config, code: &str, ticket: &str, pass: &str) -> Result<()> {
        let room = self.rooms.get_mut(code).ok_or(ApiError::MISSING)?;
        let caller = room
            .sessions
            .get(ticket)
            .filter(|p| p.tx.is_some())
            .ok_or(ApiError::TICKET)?;
        let pass = pass.trim();
        let rejection = if !room.record.info.has_host_passcode {
            Some("host_passcode_not_configured")
        } else {
            let key = AttemptKey::HostClaim {
                identity: caller.identity.clone(),
                meeting_id: room.record.info.meeting_id.clone(),
            };
            let valid = room.record.accepts_host_pass(cfg, Some(pass));
            match self.attempts.check(key, valid) {
                Ok(()) => None,
                Err(e) if e.0 == axum::http::StatusCode::TOO_MANY_REQUESTS => {
                    Some("too_many_attempts")
                }
                Err(_) => Some("invalid_host_passcode"),
            }
        };
        if let Some(reason) = rejection {
            caller.send(Event::HostClaimResult {
                approved: false,
                host_passcode: None,
                reason: Some(reason.into()),
            });
            return Ok(());
        }

        // Persist first so a failed write cannot leave a partially transferred room.
        let name = caller.summary.display_name.clone();
        room.change(&self.db, |info| info.host_display_name = name)?;
        let demotions: Vec<_> = room
            .sessions
            .iter_mut()
            .filter(|(key, peer)| *key != ticket && peer.summary.role == Role::Host)
            .map(|(_, peer)| peer.set_role(Role::CoHost, room.record.allow_self_unmute))
            .collect();
        for event in demotions {
            room.broadcast(event);
        }
        let caller = room.sessions.get_mut(ticket).expect("validated above");
        let promotion = caller.set_role(Role::Host, room.record.allow_self_unmute);
        caller.send(Event::HostClaimResult {
            approved: true,
            host_passcode: Some(pass.to_owned()),
            reason: None,
        });
        let media = caller.update();
        room.broadcast(promotion);
        room.broadcast(media);
        Ok(())
    }

    pub fn join(&mut self, cfg: &Config, code: &str, mut join: Join) -> Result<JoinMeetingOutcome> {
        let room = self.rooms.get_mut(code).ok_or(ApiError::MISSING)?;
        if room.record.rtc != join.matrix_rtc || room.record.info.status == MeetingStatus::Ended {
            return Err(ApiError::MISSING);
        }
        let info = &room.record.info;
        let now = now_ms();
        let admitted_identity = join.resume(cfg, &self.db, info, now)?;
        let resumed = admitted_identity.is_some();
        let name = join
            .display_name()
            .ok_or(ApiError::bad("invalid_display_name"))?;
        let role = if (join.user.is_some() && join.user == info.host_user_id)
            || (info.host_user_id.is_none()
                && room.record.accepts_token(cfg, join.token.as_deref()))
        {
            Role::Host
        } else if join.user.is_some() {
            Role::Member
        } else {
            Role::Guest
        };
        if !resumed && role != Role::Host {
            if info.locked {
                return Err(ApiError::forbidden("meeting_locked"));
            }
            if info.status == MeetingStatus::Scheduled
                && info.scheduled_start_ms.is_some_and(|t| t > now)
            {
                return Err(ApiError::conflict("meeting_not_started"));
            }
            if !join.matrix_rtc {
                // Legacy invite tokens are never sufficient for guest admission.
                let valid = room.record.accepts_pass(cfg, join.pass.as_deref())
                    || (role == Role::Member
                        && room.record.accepts_token(cfg, join.token.as_deref()));
                self.attempts
                    .check(AttemptKey::Join(join.ip, code.to_owned()), valid)?;
            }
        }
        if info.scheduled_end_ms.is_some_and(|t| t <= now) {
            return Err(ApiError::conflict("meeting_ended"));
        }
        let identity = match &join.user {
            Some(user) => sign(cfg.secret(), format!("user:{user}").as_bytes()),
            None if role == Role::Host => {
                sign(cfg.secret(), format!("host:{}", info.meeting_id).as_bytes())
            }
            None => sign(
                cfg.secret(),
                format!("guest:{}:{}", join.ip, name.to_lowercase()).as_bytes(),
            ),
        };
        if self.db.banned(&info.meeting_id, &identity)? {
            return Err(ApiError::forbidden("banned"));
        }
        let identity = admitted_identity.unwrap_or(identity);
        if room.sessions.len() + room.waiting.len() + room.remote_peers.len() >= 1024 {
            return Err(ApiError::conflict("meeting_full"));
        }
        let can_unmute = room.record.allow_self_unmute || matches!(role, Role::Host | Role::CoHost);
        let summary = ParticipantSummary {
            peer_id: random_id(),
            display_name: name.to_owned(),
            user_id: join.user,
            avatar_url: None,
            role,
            audio_muted: true,
            unmute_blocked: !can_unmute,
            video_muted: true,
            screen_sharing: false,
            hand_raised: false,
            speaking_level: 0.0,
            personal_agent_count: 0,
            personal_agents: Vec::new(),
        };
        let peer = Peer {
            summary: summary.clone(),
            identity,
            tx: None,
            created: Instant::now(),
            can_unmute,
        };
        if !resumed && role == Role::Guest && info.guest_join_policy == GuestJoinPolicy::WaitingRoom
        {
            let wait_id = summary.peer_id;
            let wait_ticket =
                sign_wait_ticket(cfg.secret().as_bytes(), &peer.claims(info, WAIT_TTL));
            let arrival = Event::WaitingGuestArrived {
                wait_id: wait_id.clone(),
                display_name: summary.display_name,
                joined_at_ms: now_ms(),
            };
            for host in room.sessions.values().filter(|p| p.moderator()) {
                host.send(arrival.clone());
            }
            room.replicate(&arrival);
            room.waiting.insert(
                wait_ticket.clone(),
                Waiter {
                    peer: Some(peer),
                    arrival,
                    decision: watch::channel(None).0,
                    created: Instant::now(),
                },
            );
            return Ok(JoinMeetingOutcome::Waiting {
                wait_id,
                wait_ticket,
                ws_url: cfg.ws_url(),
                meeting_title: room.record.info.title.clone(),
            });
        }
        let session_ticket = peer.admit(cfg, &self.db, &room.record)?;
        room.sessions.insert(session_ticket.clone(), peer);
        Ok(JoinMeetingOutcome::Joined {
            session_ticket,
            ws_url: cfg.ws_url(),
            ice_servers: room.media.ice(cfg, &summary.peer_id),
            meeting: room.info(),
            self_participant: summary,
        })
    }
}

impl Room {
    pub(crate) fn new(record: Stored, mesh: Arc<Mesh>) -> Self {
        Self {
            mesh,
            remote_peers: HashMap::new(),
            remote_waiting: HashMap::new(),
            reconnecting: None,
            // Sockets do not survive a restart. Only a never-joined quick room
            // should receive the grace period for its first connection.
            had_active_participant: record.info.live_started_at_ms.is_some()
                || record.info.status == MeetingStatus::Live,
            record,
            created_instant: Instant::now(),
            sessions: HashMap::new(),
            waiting: HashMap::new(),
            media: Media::default(),
            pending_takeover: None,
            takeover_grant: None,
            recorders: Vec::new(),
        }
    }
    pub(crate) fn change(&mut self, db: &Store, f: impl FnOnce(&mut MeetingInfo)) -> Result<()> {
        self.change_record(db, |r| f(&mut r.info))
    }

    pub(crate) fn change_record(&mut self, db: &Store, f: impl FnOnce(&mut Stored)) -> Result<()> {
        let old = self.record.clone();
        self.advance_revision();
        f(&mut self.record);
        if let Err(e) = db.update(&self.record) {
            self.record = old;
            return Err(e);
        }
        self.publish_state();
        Ok(())
    }

    pub fn active_count(&self) -> usize {
        self.local_active_count() + self.remote_peers.len()
    }
    pub fn local_active_count(&self) -> usize {
        self.sessions.values().filter(|p| p.tx.is_some()).count()
    }
    pub fn is_pmi(&self) -> bool {
        self.record.info.meeting_code.starts_with('9')
    }
    pub fn has_schedule(&self) -> bool {
        let info = &self.record.info;
        info.scheduled_start_ms.is_some() || info.scheduled_end_ms.is_some()
    }
    pub fn is_instant(&self) -> bool {
        !self.is_pmi() && !self.has_schedule()
    }

    // Called under the hub lock both on departures and on periodic sweeps.
    // Persist the transition before dropping any pending state.
    fn settle(&mut self, db: &Store, now: i64) -> Result<()> {
        if self
            .record
            .info
            .scheduled_end_ms
            .is_some_and(|end| end <= now)
        {
            return self.end(db, "scheduled_end");
        }
        if self.active_count() > 0
            || self
                .reconnecting
                .is_some_and(|since| since.elapsed() < Duration::from_secs(30))
        {
            return Ok(());
        }
        if self.is_instant() {
            if self.had_active_participant {
                return self.end(db, "last_participant_left");
            }
            if self.created_instant.elapsed() > SESSION_TTL
                && !self.sessions.values().any(Peer::valid)
                && !self.waiting.values().any(|w| w.peer.is_some() && w.valid())
            {
                return self.end(db, "unjoined_expired");
            }
        } else if self.record.info.status == MeetingStatus::Live {
            let pmi = self.is_pmi();
            self.change_record(db, |record| {
                record.info.status = MeetingStatus::Scheduled;
                record.info.live_started_at_ms = None;
                if pmi {
                    record.allow_self_unmute = true;
                    record.info.locked = false;
                }
            })?;
            self.media = Media::default();
            if pmi {
                self.sessions.clear();
                self.waiting.clear();
                self.remote_waiting.clear();
            }
        }
        Ok(())
    }

    pub fn info(&self) -> MeetingInfo {
        let mut info = self.record.info.clone();
        sanitize(&mut info);
        info.server_now_ms = Some(now_ms());
        info.recording_active = !self.recorders.is_empty();
        info.recording_by_name = self.active_recorder_name();
        info.participant_count = self.active_count();
        if info.participant_count == 0 && info.status == MeetingStatus::Live {
            info.status = MeetingStatus::Scheduled;
            info.live_started_at_ms = None;
        }
        info
    }
    fn active_recorder_name(&self) -> Option<String> {
        self.recorders.last().map(|(_, name)| name.clone())
    }

    pub fn set_recording(&mut self, peer_id: String, name: String, recording: bool) {
        self.recorders.retain(|(id, _)| *id != peer_id);
        if recording {
            self.recorders.push((peer_id.clone(), name.clone()));
        }
        self.broadcast(Event::RecordingStateChanged {
            recording_active: !self.recorders.is_empty(),
            by_peer_id: Some(peer_id),
            by_name: Some(name),
        });
    }

    pub fn broadcast(&self, msg: Event) {
        self.replicate(&msg);
        self.local(msg);
    }
    pub fn local(&self, msg: Event) {
        for p in self.sessions.values().filter(|p| p.tx.is_some()) {
            p.send(msg.clone())
        }
    }
    pub fn end(&mut self, db: &Store, reason: &str) -> Result<()> {
        self.change(db, |info| info.status = MeetingStatus::Ended)?;
        self.publish_end(reason);
        self.finish(reason);
        Ok(())
    }
    pub fn finish(&mut self, reason: &str) {
        self.clear_remote();
        self.local(Event::MeetingEnded {
            reason: reason.into(),
        });
        for w in self.waiting.values() {
            w.decision.send_replace(Some(Event::WaitingRoomDecision {
                admitted: false,
                session_ticket: None,
            }));
        }
        self.sessions.clear();
    }
    fn disconnect(&mut self, peer: Peer, reason: &str) {
        self.media.leave(&peer.summary.peer_id);
        let msg = Event::PeerLeft {
            peer_id: peer.summary.peer_id.clone(),
            reason: reason.into(),
        };
        peer.send(msg.clone());
        self.broadcast(msg);
        let id = &peer.summary.peer_id;
        self.disconnect_sharing(id);
        let count = self.recorders.len();
        self.recorders.retain(|(peer_id, _)| peer_id != id);
        if self.recorders.len() != count {
            self.broadcast(Event::RecordingStateChanged {
                recording_active: !self.recorders.is_empty(),
                by_peer_id: self.recorders.last().map(|(id, _)| id.clone()),
                by_name: self.active_recorder_name(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use serde_json::json;

    fn unjoined() -> (Config, Hub, MeetingInfo) {
        let cfg = Config::parse_from([
            "test",
            "--database-path",
            ":memory:",
            "--meet-hmac-secret",
            "test-secret-of-at-least-32-bytes-long",
        ]);
        let mut hub = Hub::new(&cfg).unwrap();
        let request = serde_json::from_value(json!({
            "title":"Lifecycle", "guest_join_policy":"waiting_room"
        }))
        .unwrap();
        let info = hub
            .create(&cfg, Some("@host:hagency.org".into()), request, false)
            .unwrap();
        (cfg, hub, info)
    }

    #[test]
    fn host_verifier_is_bound_to_the_meeting_and_rejects_missing_or_malformed_pins() {
        let (cfg, mut hub, info) = unjoined();
        let record = &mut hub.rooms.get_mut(&info.meeting_code).unwrap().record;
        let pass = info.host_passcode.as_deref().unwrap();
        let id = &info.meeting_id;
        assert_eq!(
            record.host_pass_digest,
            sign(cfg.secret(), format!("host_pass:{id}:{pass}").as_bytes())
        );
        assert!(record.accepts_host_pass(&cfg, Some(pass)));
        assert!(!record.accepts_host_pass(&cfg, None));
        record.info.meeting_id = random_id();
        assert!(!record.accepts_host_pass(&cfg, Some(pass)));
        let invalid = "00000";
        record.host_pass_digest = sign(
            cfg.secret(),
            format!("host_pass:{}:{invalid}", record.info.meeting_id).as_bytes(),
        );
        assert!(!record.accepts_host_pass(&cfg, Some(invalid)));
        record.host_pass_digest.clear();
        assert!(!record.accepts_host_pass(&cfg, Some(pass)));
    }

    #[test]
    fn either_persisted_live_marker_ends_a_reloaded_quick_room() {
        for (status, started) in [
            (MeetingStatus::Live, None),
            (MeetingStatus::Scheduled, Some(now_ms())),
        ] {
            let (_, mut hub, info) = unjoined();
            let room = hub.rooms.get_mut(&info.meeting_code).unwrap();
            room.change(&hub.db, |info| {
                info.status = status;
                info.live_started_at_ms = started;
            })
            .unwrap();
            let record = hub.db.load().unwrap().pop().unwrap();
            *room = Room::new(record, hub.mesh.clone());
            hub.sweep().unwrap();
            assert!(hub.rooms.is_empty());
            assert!(hub.db.load().unwrap().is_empty());
        }
    }

    #[test]
    fn unjoined_quick_room_expires_only_after_pending_admission_and_ticket_expire() {
        let (cfg, mut hub, info) = unjoined();
        let code = &info.meeting_code;
        hub.sweep().unwrap();
        assert!(hub.rooms.contains_key(code));

        let waiting = hub
            .join(
                &cfg,
                code,
                Join {
                    user: None,
                    name: "Waiting".into(),
                    ip: IpAddr::from([127, 0, 0, 1]),
                    pass: info.passcode,
                    token: None,
                    resume_ticket: None,
                    matrix_rtc: false,
                },
            )
            .unwrap();
        let JoinMeetingOutcome::Waiting { wait_ticket, .. } = waiting else {
            panic!("expected waiting")
        };
        hub.rooms.get_mut(code).unwrap().created_instant -= SESSION_TTL + Duration::from_secs(1);
        hub.sweep().unwrap();

        // Replace the waiting request with a fresh, unredeemed session.
        let room = hub.rooms.get_mut(code).unwrap();
        let peer = room.waiting.remove(&wait_ticket).unwrap().peer.unwrap();
        room.sessions.insert("pending".into(), peer);
        hub.sweep().unwrap();
        let room = hub.rooms.get_mut(code).unwrap();
        assert!(!room.had_active_participant);
        room.sessions.get_mut("pending").unwrap().created -= SESSION_TTL;
        hub.sweep().unwrap();
        assert!(!hub.rooms.contains_key(code));
        assert!(hub.db.load().unwrap().is_empty());
    }

    #[test]
    fn creation_limit_is_per_ip_and_rolls_forward() {
        let (cfg, mut hub, _) = unjoined();
        let ip = IpAddr::from([127, 0, 0, 1]);
        let other = IpAddr::from([127, 0, 0, 2]);
        let request = || serde_json::from_value(json!({"title":"Quick"})).unwrap();
        hub.creations.insert(ip, vec![Instant::now(); CREATE_LIMIT]);
        hub.create_anonymous(&cfg, other, request()).unwrap();
        hub.creations.get_mut(&ip).unwrap()[0] -= CREATE_WINDOW;
        hub.create_anonymous(&cfg, ip, request()).unwrap();
        assert_eq!(
            hub.create_anonymous(&cfg, ip, request()).unwrap_err().1,
            "creation_rate_limited"
        );
        hub.creations.get_mut(&other).unwrap()[0] -= CREATE_WINDOW;
        hub.sweep().unwrap();
        assert!(!hub.creations.contains_key(&other));
        assert_eq!(hub.creations[&ip].len(), CREATE_LIMIT);
    }

    #[test]
    fn unused_screen_grant_expires_after_45_seconds() {
        let (_, mut hub, info) = unjoined();
        let room = hub.rooms.get_mut(&info.meeting_code).unwrap();
        room.takeover_grant = Some(("peer".to_owned(), Instant::now()));
        room.expire_sharing();
        assert!(room.takeover_grant.is_some());
        room.takeover_grant.as_mut().unwrap().1 -= Duration::from_secs(45);
        room.expire_sharing();
        assert!(room.takeover_grant.is_none());
    }

    #[test]
    fn scheduled_end_takes_precedence_over_idle_grace() {
        let (_, mut hub, info) = unjoined();
        let room = hub.rooms.get_mut(&info.meeting_code).unwrap();
        room.record.info.scheduled_end_ms = Some(now_ms());
        hub.sweep().unwrap();
        assert!(hub.rooms.is_empty());
        assert!(hub.db.load().unwrap().is_empty());
    }
}
