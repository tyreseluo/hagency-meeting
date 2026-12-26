use crate::{
    auth::{random_id, sign, Attempts},
    media::Media,
    now_ms,
    sharing::PendingTakeover,
    store::{sanitize, Store, Stored},
    ApiError, Config, Result,
};
use hagency_meet_proto::{
    CreateMeetingRequest, GuestJoinPolicy, JoinMeetingOutcome, MeetingInfo, MeetingStatus,
    ParticipantRole as Role, ParticipantSummary, ServerSignalMsg as Event,
};
use std::{
    collections::HashMap,
    net::IpAddr,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};

pub(crate) const SESSION_TTL: Duration = Duration::from_secs(300);
const CREATE_WINDOW: Duration = Duration::from_secs(600);
const CREATE_LIMIT: usize = 20;
const WAIT_TTL: Duration = Duration::from_secs(1800);

pub(crate) struct Peer {
    pub summary: ParticipantSummary,
    pub identity: String,
    pub tx: Option<mpsc::Sender<Event>>,
    pub created: Instant,
    pub can_unmute: bool,
}
impl Peer {
    pub fn moderator(&self) -> bool {
        matches!(self.summary.role, Role::Host | Role::CoHost)
    }
    pub fn valid(&self) -> bool {
        self.tx.is_some() || self.created.elapsed() < SESSION_TTL
    }
    pub fn update(&self) -> Event {
        let s = &self.summary;
        Event::PeerMediaUpdated {
            peer_id: s.peer_id.clone(),
            audio_muted: s.audio_muted,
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
    pub record: Stored,
    pub had_active_participant: bool,
    pub created_instant: Instant,
    pub sessions: HashMap<String, Peer>,
    pub waiting: HashMap<String, Waiter>,
    pub media: Media,
    pub allow_self_unmute: bool,
    pub pending_takeover: Option<PendingTakeover>,
    pub takeover_grant: Option<(String, Instant)>,
    pub recorders: Vec<(String, String)>,
}

pub(crate) struct Hub {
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
    pub matrix_rtc: bool,
}

impl Hub {
    pub fn new(cfg: &Config) -> Result<Self> {
        let db = Store::open(&cfg.database_path)?;
        let rooms = db
            .load()?
            .into_iter()
            .map(|r| (r.info.meeting_code.clone(), Room::new(r)))
            .collect();
        let mut hub = Self {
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
        for room in self.rooms.values_mut() {
            room.expire_sharing();
            room.waiting.retain(|_, w| w.valid());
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
        self.rooms
            .insert(info.meeting_code.clone(), Room::new(record));
        Ok(info)
    }

    pub fn join(&mut self, cfg: &Config, code: &str, join: Join) -> Result<JoinMeetingOutcome> {
        let room = self.rooms.get_mut(code).ok_or(ApiError::MISSING)?;
        if room.record.rtc != join.matrix_rtc {
            return Err(ApiError::MISSING);
        }
        let info = &room.record.info;
        let name = join.name.trim();
        if name.is_empty() || name.len() > 256 {
            return Err(ApiError::bad("invalid_display_name"));
        }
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
        if role != Role::Host {
            if info.locked {
                return Err(ApiError::forbidden("meeting_locked"));
            }
            if info.status == MeetingStatus::Scheduled
                && info.scheduled_start_ms.is_some_and(|t| t > now_ms())
            {
                return Err(ApiError::conflict("meeting_not_started"));
            }
            if !join.matrix_rtc {
                // Legacy invite tokens are never sufficient for guest admission.
                let valid = room.record.accepts_pass(cfg, join.pass.as_deref())
                    || (role == Role::Member
                        && room.record.accepts_token(cfg, join.token.as_deref()));
                self.attempts.check(join.ip, code, valid)?;
            }
        }
        if info.scheduled_end_ms.is_some_and(|t| t <= now_ms()) {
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
        if room.sessions.len() + room.waiting.len() >= 1024 {
            return Err(ApiError::conflict("meeting_full"));
        }
        let summary = ParticipantSummary {
            peer_id: random_id(),
            user_id: join.user,
            display_name: name.to_owned(),
            avatar_url: None,
            role,
            audio_muted: true,
            video_muted: true,
            screen_sharing: false,
            hand_raised: false,
            speaking_level: 0.0,
        };
        let peer = Peer {
            summary: summary.clone(),
            identity,
            tx: None,
            created: Instant::now(),
            can_unmute: room.allow_self_unmute || role == Role::Host,
        };
        if role == Role::Guest && room.record.info.guest_join_policy == GuestJoinPolicy::WaitingRoom
        {
            let wait_id = summary.peer_id;
            let wait_ticket = room.ticket();
            let arrival = Event::WaitingGuestArrived {
                wait_id: wait_id.clone(),
                display_name: name.to_owned(),
                joined_at_ms: now_ms(),
            };
            for host in room.sessions.values().filter(|p| p.moderator()) {
                host.send(arrival.clone());
            }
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
        let session_ticket = room.ticket();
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
    fn new(record: Stored) -> Self {
        Self {
            record,
            had_active_participant: false,
            created_instant: Instant::now(),
            sessions: HashMap::new(),
            waiting: HashMap::new(),
            media: Media::default(),
            allow_self_unmute: true,
            pending_takeover: None,
            takeover_grant: None,
            recorders: Vec::new(),
        }
    }
    pub(crate) fn change(&mut self, db: &Store, f: impl FnOnce(&mut MeetingInfo)) -> Result<()> {
        let old = self.record.info.clone();
        f(&mut self.record.info);
        if let Err(e) = db.update(&self.record) {
            self.record.info = old;
            return Err(e);
        }
        Ok(())
    }

    pub fn active_count(&self) -> usize {
        self.sessions.values().filter(|p| p.tx.is_some()).count()
    }
    pub fn is_pmi(&self) -> bool {
        self.record.info.meeting_code.starts_with('9')
    }
    pub fn is_instant(&self, now: i64) -> bool {
        !self.is_pmi()
            && self
                .record
                .info
                .scheduled_end_ms
                .is_none_or(|end| end <= now)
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
        if self.active_count() > 0 {
            return Ok(());
        }
        if self.is_instant(now) {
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
            self.change(db, |info| {
                info.status = MeetingStatus::Scheduled;
                info.live_started_at_ms = None;
                if pmi {
                    info.locked = false;
                }
            })?;
            self.media = Media::default();
            if pmi {
                self.sessions.clear();
                self.waiting.clear();
                self.allow_self_unmute = true;
            }
        }
        Ok(())
    }

    pub fn ticket(&self) -> String {
        format!("{}.{}", self.record.info.meeting_code, random_id())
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
        for p in self.sessions.values().filter(|p| p.tx.is_some()) {
            p.send(msg.clone())
        }
    }
    pub fn end(&mut self, db: &Store, reason: &str) -> Result<()> {
        self.change(db, |info| info.status = MeetingStatus::Ended)?;
        self.broadcast(Event::MeetingEnded {
            reason: reason.into(),
        });
        for w in self.waiting.values() {
            w.decision.send_replace(Some(Event::WaitingRoomDecision {
                admitted: false,
                session_ticket: None,
            }));
        }
        self.sessions.clear();
        Ok(())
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
