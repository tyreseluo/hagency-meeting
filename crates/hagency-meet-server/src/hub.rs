use crate::{
    auth::{random_id, sign, Attempts},
    media::Media,
    now_ms,
    store::{Store, Stored},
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
    pub sessions: HashMap<String, Peer>,
    pub waiting: HashMap<String, Waiter>,
    pub media: Media,
    pub allow_self_unmute: bool,
}

pub(crate) struct Hub {
    pub db: Store,
    pub rooms: HashMap<String, Room>,
    attempts: Attempts,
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
        };
        hub.sweep()?;
        Ok(hub)
    }
    pub fn sweep(&mut self) -> Result<()> {
        self.attempts.prune();
        let now = now_ms();
        for room in self.rooms.values_mut() {
            let info = &room.record.info;
            if info.scheduled_end_ms.is_some_and(|ts| ts <= now) {
                room.end(&self.db, "scheduled_end")?;
            } else if info.status == MeetingStatus::Scheduled
                && info.scheduled_start_ms.is_some_and(|ts| ts <= now)
            {
                room.record.info.status = MeetingStatus::Live;
                self.db.update(&room.record)?;
            }
            room.waiting.retain(|_, w| w.valid());
            room.sessions.retain(|_, s| s.valid());
        }
        self.rooms
            .retain(|_, room| room.record.info.status != MeetingStatus::Ended);
        Ok(())
    }

    pub fn create(
        &mut self,
        cfg: &Config,
        user: String,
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
        let role = match &join.user {
            Some(user) if Some(user) == info.host_user_id.as_ref() => Role::Host,
            Some(_) => Role::Member,
            None => Role::Guest,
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
                let valid = room
                    .record
                    .accepts(cfg, join.pass.as_deref(), join.token.as_deref());
                self.attempts.check(join.ip, code, valid)?;
            }
        }
        if info.scheduled_end_ms.is_some_and(|t| t <= now_ms()) {
            return Err(ApiError::conflict("meeting_ended"));
        }
        let identity = match &join.user {
            Some(user) => sign(cfg.secret(), format!("user:{user}").as_bytes()),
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
        if info.status == MeetingStatus::Scheduled {
            room.record.info.status = MeetingStatus::Live;
            self.db.update(&room.record)?;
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
            sessions: HashMap::new(),
            waiting: HashMap::new(),
            media: Media::default(),
            allow_self_unmute: true,
        }
    }
    pub fn ticket(&self) -> String {
        format!("{}.{}", self.record.info.meeting_code, random_id())
    }
    pub fn info(&self) -> MeetingInfo {
        let mut info = self.record.info.clone();
        info.participant_count = self.sessions.values().filter(|p| p.tx.is_some()).count();
        info
    }
    pub fn broadcast(&self, msg: Event) {
        for p in self.sessions.values().filter(|p| p.tx.is_some()) {
            p.send(msg.clone())
        }
    }
    pub fn end(&mut self, db: &Store, reason: &str) -> Result<()> {
        let prev = self.record.info.status;
        self.record.info.status = MeetingStatus::Ended;
        if let Err(e) = db.update(&self.record) {
            self.record.info.status = prev;
            return Err(e);
        }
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
    pub fn disconnect(&mut self, ticket: &str, reason: &str) {
        if let Some(peer) = self.sessions.remove(ticket) {
            self.media.leave(&peer.summary.peer_id);
            if peer.tx.is_some() {
                let msg = Event::PeerLeft {
                    peer_id: peer.summary.peer_id.clone(),
                    reason: reason.into(),
                };
                peer.send(msg.clone());
                self.broadcast(msg);
            }
        }
    }
}
