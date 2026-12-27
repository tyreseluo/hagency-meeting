use super::*;
use crate::{hub::Room, now_ms, store::sanitize};
use hagency_meet_proto::{MeetingStatus, ParticipantRole as Role};
use std::time::Instant;

pub(crate) struct RemotePeer {
    pub origin_node: String,
    pub summary: ParticipantSummary,
    pub identity: String,
}

impl Room {
    pub fn advance_revision(&mut self) {
        let next = now_ms().max(self.record.revision.0.saturating_add(1));
        self.record.revision = (next, self.mesh.node.clone());
    }
    fn state(&self, bans: Vec<String>) -> State {
        let mut record = self.record.clone();
        record.info.recording_active = !self.recorders.is_empty();
        record.info.recording_by_name = self.recorders.last().map(|r| r.1.clone());
        State { record, bans }
    }
    pub fn publish_state(&self) {
        if self.record.info.status != MeetingStatus::Ended && self.mesh.events.receiver_count() > 0
        {
            self.mesh.emit(None, Wire::RoomUpsert(self.state(vec![])));
        }
    }
    fn ids(&self) -> (String, String) {
        let i = &self.record.info;
        (i.meeting_code.clone(), i.meeting_id.clone())
    }
    pub fn publish_ban(&self, identity: &str) {
        let (code, id) = self.ids();
        self.mesh.emit(
            None,
            Wire::Ban {
                code,
                id,
                identity: identity.into(),
            },
        );
    }
    pub fn publish_end(&self, reason: &str) {
        let (code, id) = self.ids();
        self.mesh.emit(
            None,
            Wire::Ended {
                code,
                id,
                reason: reason.into(),
            },
        );
    }
    pub fn notify_control(&self, event: Event, host: bool, inbound: bool) {
        if !inbound {
            if let Event::HostControlApplied {
                command,
                by_peer_id,
            } = &event
            {
                let (code, id) = self.ids();
                self.mesh.emit(
                    None,
                    Wire::Control {
                        code,
                        id,
                        host,
                        command: command.clone(),
                        by_peer_id: by_peer_id.clone(),
                    },
                );
            }
        }
        self.local(event);
    }
    pub fn route_share(&self, target: &str, event: Event) {
        if let Some(p) = self.remote_peers.get(target) {
            let (code, id) = self.ids();
            self.mesh.emit(
                Some(p.origin_node.clone()),
                Wire::Share {
                    code,
                    id,
                    target: target.into(),
                    event: Box::new(event),
                },
            );
        }
    }
    fn signal_frame(&self, event: Event, identity: Option<String>) -> Wire {
        let (code, id) = self.ids();
        let recorders = if matches!(event, Event::RecordingStateChanged { .. }) {
            self.recorders
                .iter()
                .filter(|(id, _)| !self.remote_peers.contains_key(id))
                .map(|(id, _)| id.clone())
                .collect()
        } else {
            vec![]
        };
        Wire::Signal {
            code,
            id,
            event: Box::new(event),
            identity,
            recorders,
        }
    }
    pub fn replicate(&self, event: &Event) {
        if self.mesh.events.receiver_count() == 0 {
            return;
        }
        let identity = match event {
            Event::PeerJoined { participant } => self
                .sessions
                .values()
                .find(|p| p.summary.peer_id == participant.peer_id)
                .map(|p| p.identity.clone()),
            Event::PeerLeft { .. }
            | Event::PeerMediaUpdated { .. }
            | Event::PeerRoleUpdated { .. }
            | Event::PeerAgentsUpdated { .. }
            | Event::WaitingGuestArrived { .. }
            | Event::ChatBroadcast { .. }
            | Event::RecordingStateChanged { .. } => None,
            // Never serialize private replies, tickets, credentials or client SDP.
            _ => return,
        };
        self.mesh
            .emit(None, self.signal_frame(event.clone(), identity));
    }
    fn recording_event(&self) -> Event {
        Event::RecordingStateChanged {
            recording_active: !self.recorders.is_empty(),
            by_peer_id: self.recorders.last().map(|r| r.0.clone()),
            by_name: self.recorders.last().map(|r| r.1.clone()),
        }
    }
    fn owns(&self, node: &str, id: &str) -> bool {
        self.remote_peers
            .get(id)
            .is_some_and(|p| p.origin_node == node)
    }
    fn add_remote(&mut self, node: &str, summary: ParticipantSummary, identity: String) {
        let id = summary.peer_id.clone();
        if self.remote_peers.contains_key(&id)
            || self.sessions.values().any(|p| p.summary.peer_id == id)
        {
            return;
        }
        let code = &self.record.info.meeting_code;
        self.mesh
            .links
            .lock()
            .unwrap()
            .peers
            .entry(code.clone())
            .or_default()
            .insert(id.clone(), node.into());
        if !self.remote_peers.values().any(|p| p.origin_node == node) {
            self.mesh.op(Op::Active(code.clone(), true))
        }
        self.reconnecting = None;
        self.had_active_participant = true;
        if summary.screen_sharing {
            self.preempt_local();
        }
        self.remote_peers.insert(
            id,
            RemotePeer {
                origin_node: node.into(),
                summary: summary.clone(),
                identity,
            },
        );
        self.local(Event::PeerJoined {
            participant: summary,
        });
    }
    fn drop_remote(&mut self, id: &str, reason: &str) {
        let Some(_) = self.remote_peers.remove(id) else {
            return;
        };
        let code = self.record.info.meeting_code.clone();
        {
            let mut links = self.mesh.links.lock().unwrap();
            if let Some(peers) = links.peers.get_mut(&code) {
                peers.remove(id);
            }
            if self.remote_peers.is_empty() {
                links.peers.remove(&code);
            }
        }
        self.mesh.op(Op::Remove(code.clone(), id.into()));
        if self.remote_peers.is_empty() {
            self.mesh.op(Op::Active(code, false))
        }
        self.disconnect_sharing(id);
        self.local(Event::PeerLeft {
            peer_id: id.into(),
            reason: reason.into(),
        });
        if let Some(index) = self.recorders.iter().position(|(peer, _)| peer == id) {
            self.recorders.remove(index);
            self.local(self.recording_event());
        }
    }
    pub fn clear_remote(&mut self) {
        for id in self.remote_peers.keys().cloned().collect::<Vec<_>>() {
            self.drop_remote(&id, "ended")
        }
    }
    fn receive_signal(
        &mut self,
        node: &str,
        event: Event,
        identity: Option<String>,
        recorders: Vec<String>,
    ) {
        match &event {
            Event::WaitingGuestArrived { wait_id, .. } => {
                self.remote_waiting
                    .insert(wait_id.clone(), (node.to_owned(), event.clone()));
                for p in self.sessions.values().filter(|p| p.moderator()) {
                    p.send(event.clone());
                }
                return;
            }
            Event::PeerJoined { participant } => {
                if let Some(identity) = identity {
                    self.add_remote(node, participant.clone(), identity);
                }
                return;
            }
            Event::PeerLeft { peer_id, reason } if self.owns(node, peer_id) => {
                return self.drop_remote(peer_id, reason)
            }
            Event::PeerMediaUpdated {
                peer_id,
                audio_muted,
                video_muted,
                screen_sharing,
                hand_raised,
                unmute_blocked,
                speaking_level,
            } if self.owns(node, peer_id) => {
                if *screen_sharing {
                    self.preempt_local();
                }
                let p = &mut self.remote_peers.get_mut(peer_id).unwrap().summary;
                p.audio_muted = *audio_muted;
                p.video_muted = *video_muted;
                p.screen_sharing = *screen_sharing;
                p.hand_raised = *hand_raised;
                p.unmute_blocked = *unmute_blocked;
                p.speaking_level = *speaking_level;
            }
            Event::PeerAgentsUpdated {
                peer_id,
                personal_agent_count,
                personal_agents,
            } if self.owns(node, peer_id) => {
                let p = &mut self.remote_peers.get_mut(peer_id).unwrap().summary;
                p.personal_agent_count = *personal_agent_count;
                p.personal_agents.clone_from(personal_agents);
            }
            Event::PeerRoleUpdated { peer_id, role } if self.owns(node, peer_id) => {
                self.remote_peers.get_mut(peer_id).unwrap().summary.role = *role;
                if *role == Role::Host {
                    let changes: Vec<_> = self
                        .sessions
                        .values_mut()
                        .filter(|p| p.summary.role == Role::Host)
                        .map(|p| p.set_role(Role::CoHost, true))
                        .collect();
                    for e in changes {
                        self.broadcast(e);
                    }
                }
            }
            Event::ChatBroadcast { sender_peer_id, .. } if self.owns(node, sender_peer_id) => {}
            Event::RecordingStateChanged { .. } => {
                self.recorders.retain(|(id, _)| {
                    !self
                        .remote_peers
                        .get(id)
                        .is_some_and(|p| p.origin_node == node)
                });
                for id in recorders {
                    if let Some(p) = self.remote_peers.get(&id).filter(|p| p.origin_node == node) {
                        self.recorders.push((id, p.summary.display_name.clone()));
                    }
                }
                return self.local(self.recording_event());
            }
            _ => return,
        }
        self.local(event);
    }
}

impl Hub {
    // One frame per participant keeps a large roster below the WS frame cap.
    // Snapshot and event subscription are taken under the same hub lock.
    pub(super) fn snapshot(&self) -> Result<Vec<Wire>> {
        let mut frames = vec![];
        for (code, id) in self.db.ended()? {
            frames.push(Wire::Ended {
                code,
                id,
                reason: "ended".into(),
            });
        }
        for r in self
            .rooms
            .values()
            .filter(|r| r.record.info.status != MeetingStatus::Ended)
        {
            frames.push(Wire::Snapshot(
                r.state(self.db.bans(&r.record.info.meeting_id)?),
            ));
            for p in r.sessions.values().filter(|p| p.tx.is_some()) {
                frames.push(r.signal_frame(
                    Event::PeerJoined {
                        participant: p.summary.clone(),
                    },
                    Some(p.identity.clone()),
                ));
            }
            for w in r.waiting.values().filter(|w| w.valid() && w.peer.is_some()) {
                frames.push(r.signal_frame(w.arrival.clone(), None));
            }
            if !r.recorders.is_empty() {
                frames.push(r.signal_frame(r.recording_event(), None));
            }
        }
        Ok(frames)
    }
    pub(super) fn remove_origin(&mut self, node: &str) {
        for room in self.rooms.values_mut() {
            room.remote_waiting.retain(|_, (origin, _)| origin != node);
            let ids: Vec<_> = room
                .remote_peers
                .iter()
                .filter(|(_, p)| p.origin_node == node)
                .map(|(id, _)| id.clone())
                .collect();
            if !ids.is_empty() {
                room.reconnecting = Some(Instant::now());
            }
            for id in ids {
                room.drop_remote(&id, "cascade_disconnected");
            }
        }
    }
    pub(super) fn clear_origin(&mut self, node: &str) {
        self.remove_origin(node);
        self.mesh.op(Op::Clear);
        for room in self.rooms.values().filter(|r| !r.remote_peers.is_empty()) {
            self.mesh
                .op(Op::Active(room.record.info.meeting_code.clone(), true));
        }
    }
    fn merge(&mut self, state: State, cfg: &Config) -> Result<()> {
        let State { mut record, bans } = state;
        let code = record.info.meeting_code.clone();
        let id = record.info.meeting_id.clone();
        if record.info.status == MeetingStatus::Ended {
            return Ok(());
        }
        let old = self.rooms.get(&code);
        if old.is_some_and(|r| r.record.info.meeting_id != id) {
            return Ok(());
        }
        if old.is_none_or(|r| r.record.revision < record.revision) {
            sanitize(&mut record.info);
            record.info.join_url = cfg.join_url(&code);
            if !self.db.upsert_replicated(&record)? {
                return Ok(());
            }
            if let Some(room) = self.rooms.get_mut(&code) {
                if record.info.status == MeetingStatus::Live
                    && room.record.info.status != MeetingStatus::Live
                    && room.active_count() == 0
                {
                    room.reconnecting = Some(Instant::now());
                }
                room.record = record;
            } else {
                let mut room = Room::new(record, self.mesh.clone());
                if room.had_active_participant {
                    room.reconnecting = Some(Instant::now());
                }
                self.rooms.insert(code.clone(), room);
            }
        }
        for identity in bans {
            self.db.ban(&id, &identity)?;
        }
        let mut pending = self.mesh.pending.lock().unwrap();
        for (_, (_, tx)) in pending.extract_if(|_, (c, _)| c == &code) {
            let _ = tx.send(());
        }
        Ok(())
    }
    pub(super) fn receive(&mut self, cfg: &Config, node: &str, msg: Wire) -> Result<()> {
        match msg {
            Wire::RoomUpsert(s) | Wire::Snapshot(s) => self.merge(s, cfg)?,
            Wire::FetchRoomRequest { req_id, code } => {
                if let Some(room) = self.rooms.get(&code) {
                    let state = room.state(self.db.bans(&room.record.info.meeting_id)?);
                    self.mesh
                        .emit(Some(node.into()), Wire::FetchRoomResponse { req_id, state });
                }
            }
            Wire::FetchRoomResponse { req_id, state } => {
                let expected = self
                    .mesh
                    .pending
                    .lock()
                    .unwrap()
                    .get(&req_id)
                    .is_some_and(|(code, _)| code == &state.record.info.meeting_code);
                if expected {
                    self.merge(state, cfg)?;
                }
            }
            Wire::Ended { code, id, reason } => {
                if let Some(r) = self
                    .rooms
                    .get_mut(&code)
                    .filter(|r| r.record.info.meeting_id == id)
                {
                    r.record.info.status = MeetingStatus::Ended;
                    self.db.update(&r.record)?;
                    r.finish(&reason);
                    self.rooms.remove(&code);
                }
            }
            Wire::Signal {
                code,
                id,
                event,
                identity,
                recorders,
            } => {
                if let Some(room) = self
                    .rooms
                    .get_mut(&code)
                    .filter(|r| r.record.info.meeting_id == id)
                {
                    room.receive_signal(node, *event, identity, recorders);
                }
            }
            Wire::Control {
                code,
                id,
                command,
                by_peer_id,
                host,
            } => {
                if self
                    .rooms
                    .get(&code)
                    .is_some_and(|r| r.record.info.meeting_id == id)
                {
                    if let Err(e) = self.apply_control(cfg, &code, command, by_peer_id, host, true)
                    {
                        tracing::debug!("stale cross-region control: {e}");
                    }
                }
            }
            Wire::Ban { code, id, identity } => {
                if self
                    .rooms
                    .get(&code)
                    .is_some_and(|r| r.record.info.meeting_id == id)
                {
                    self.db.ban(&id, &identity)?;
                }
            }
            Wire::Share {
                code,
                id,
                target,
                event,
            } => {
                if let Some(r) = self
                    .rooms
                    .get_mut(&code)
                    .filter(|r| r.record.info.meeting_id == id)
                {
                    r.receive_share(node, target, *event);
                }
            }
            Wire::Media(event) => {
                use CascadeControlEvent::*;
                let allowed = match &event {
                    LocalTrackPublished(CascadeTrackMeta {
                        meeting_code,
                        peer_id,
                        ..
                    })
                    | LocalTrackUnpublished {
                        meeting_code,
                        peer_id,
                        ..
                    } => self
                        .rooms
                        .get(meeting_code)
                        .is_some_and(|r| r.owns(node, peer_id)),
                    RemoteKeyframeNeeded {
                        meeting_code,
                        peer_id,
                        ..
                    } => self.rooms.get(meeting_code).is_some_and(|r| {
                        r.remote_peers.values().any(|p| p.origin_node == node)
                            && r.sessions
                                .values()
                                .any(|p| p.tx.is_some() && p.summary.peer_id == *peer_id)
                    }),
                };
                if allowed {
                    self.mesh.op(Op::Control(event));
                }
            }
        }
        Ok(())
    }
}
