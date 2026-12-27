use crate::{
    hub::{Hub, Room},
    store::Store,
    ApiError, Config, Result,
};
use hagency_meet_proto::{
    GuestJoinPolicy, HostControlCommand as Command, ParticipantRole as Role,
    ServerSignalMsg as Event,
};
use std::time::Instant;

impl Hub {
    pub fn control(&mut self, cfg: &Config, code: &str, ticket: &str, cmd: Command) -> Result<()> {
        let room = self.rooms.get_mut(code).ok_or(ApiError::MISSING)?;
        let actor = room
            .sessions
            .get(ticket)
            .filter(|p| p.valid())
            .ok_or(ApiError::TICKET)?;
        // A pending REST ticket must not be able to end another person's solo call.
        let solo_end = matches!(cmd, Command::EndMeetingForAll)
            && actor.tx.is_some()
            && room.is_instant()
            && room.active_count() == 1;
        if !actor.moderator() && !solo_end {
            return Err(ApiError::forbidden("moderator_required"));
        }
        let host = actor.summary.role == Role::Host;
        let by_peer_id = actor.summary.peer_id.clone();
        let moderator = actor.moderator();
        if matches!(cmd, Command::EndMeetingForAll) {
            let reason = if moderator {
                "host_ended"
            } else {
                "last_participant_left"
            };
            room.end(&self.db, reason)?;
            self.rooms.remove(code);
            return Ok(());
        }
        self.apply_control(cfg, code, cmd, by_peer_id, host, false)
    }

    // The issuing node authenticates the actor (including REST-only sessions).
    // The target node checks the current role again before changing a local peer.
    pub(crate) fn apply_control(
        &mut self,
        cfg: &Config,
        code: &str,
        cmd: Command,
        by_peer_id: String,
        host: bool,
        inbound: bool,
    ) -> Result<()> {
        let room = self.rooms.get_mut(code).ok_or(ApiError::MISSING)?;
        let applied = Event::HostControlApplied {
            command: cmd.clone(),
            by_peer_id: by_peer_id.clone(),
        };
        match cmd {
            Command::EndMeetingForAll => return Err(ApiError::bad("unexpected_end")),
            Command::SetLocked { .. }
            | Command::SetWaitingRoom { .. }
            | Command::SetGuestScreenShare { .. }
                if inbound =>
            {
                // Versioned room state arrives before its notification.
                if !room.record.info.guest_screen_share_allowed {
                    room.revoke_guest_sharing();
                }
            }
            Command::SetLocked { locked } => room.change(&self.db, |info| info.locked = locked)?,
            Command::SetWaitingRoom { enabled } => room.change(&self.db, |info| {
                info.guest_join_policy = if enabled {
                    GuestJoinPolicy::WaitingRoom
                } else {
                    GuestJoinPolicy::PasscodeDirect
                }
            })?,
            Command::SetGuestScreenShare { allowed } => {
                room.change(&self.db, |info| info.guest_screen_share_allowed = allowed)?;
                if !allowed {
                    room.revoke_guest_sharing();
                }
            }
            Command::MuteAll { allow_self_unmute } => {
                if !inbound {
                    room.change_record(&self.db, |record| {
                        record.allow_self_unmute = allow_self_unmute
                    })?;
                }
                room.update_matching(|peer| {
                    if peer.moderator() {
                        return false;
                    }
                    peer.summary.audio_muted = true;
                    peer.set_unmute_allowed(allow_self_unmute);
                    true
                });
            }
            Command::AdmitAllWaiting => {
                room.decide(cfg, &self.db, None, true)?;
                room.remote_waiting.clear();
            }
            Command::AdmitWaiting { ref wait_id } | Command::RejectWaiting { ref wait_id } => {
                if room.remote_waiting.remove(wait_id).is_none() {
                    room.decide(
                        cfg,
                        &self.db,
                        Some(wait_id),
                        matches!(cmd, Command::AdmitWaiting { .. }),
                    )?;
                }
            }
            Command::MutePeer { ref peer_id }
            | Command::RequestUnmute { ref peer_id }
            | Command::SetPeerUnmuteAllowed { ref peer_id, .. }
            | Command::KickPeer { ref peer_id, .. }
            | Command::SetCoHost { ref peer_id, .. } => {
                if let Some(remote) = room.remote_peers.get(peer_id) {
                    if inbound {
                        room.local(applied);
                        return Ok(());
                    }
                    if remote.summary.role == Role::Host
                        || (!host && remote.summary.role == Role::CoHost)
                        || by_peer_id == *peer_id
                    {
                        return Err(ApiError::forbidden("protected_peer"));
                    }
                    if !host && matches!(cmd, Command::SetCoHost { .. }) {
                        return Err(ApiError::forbidden("host_required"));
                    }
                    if matches!(
                        cmd,
                        Command::KickPeer {
                            ban_rejoin: true,
                            ..
                        }
                    ) {
                        self.db
                            .ban(&room.record.info.meeting_id, &remote.identity)?;
                        room.publish_ban(&remote.identity);
                    }
                    room.notify_control(applied, host, false);
                    return Ok(());
                }
                if inbound
                    && !room
                        .sessions
                        .values()
                        .any(|p| &p.summary.peer_id == peer_id)
                {
                    room.local(applied);
                    return Ok(());
                }
                let (target, p) = room
                    .sessions
                    .iter_mut()
                    .find(|(_, p)| &p.summary.peer_id == peer_id && p.valid())
                    .ok_or(ApiError::bad("unknown_peer"))?;
                if p.summary.role == Role::Host
                    || (!host && p.moderator())
                    || by_peer_id == *peer_id
                {
                    return Err(ApiError::forbidden("protected_peer"));
                }
                let mut role_event = None;
                match cmd {
                    Command::MutePeer { .. } => p.summary.audio_muted = true,
                    // Permission to unmute never turns on a participant's microphone.
                    Command::RequestUnmute { .. } => p.set_unmute_allowed(true),
                    Command::SetPeerUnmuteAllowed {
                        allow_self_unmute, ..
                    } => {
                        p.set_unmute_allowed(allow_self_unmute);
                    }
                    Command::SetCoHost { is_cohost, .. } => {
                        if !host {
                            return Err(ApiError::forbidden("host_required"));
                        }
                        let role = if is_cohost {
                            Role::CoHost
                        } else if p.summary.user_id.is_some() {
                            Role::Member
                        } else {
                            Role::Guest
                        };
                        role_event = Some(p.set_role(role, room.record.allow_self_unmute));
                    }
                    Command::KickPeer { ban_rejoin, .. } => {
                        let key = target.clone();
                        let identity = p.identity.clone();
                        if ban_rejoin {
                            self.db.ban(&room.record.info.meeting_id, &identity)?;
                            if !inbound {
                                room.publish_ban(&identity);
                            }
                            for w in room
                                .waiting
                                .values_mut()
                                .filter(|w| w.peer.as_ref().is_some_and(|p| p.identity == identity))
                            {
                                w.peer = None;
                                w.decision.send_replace(Some(Event::WaitingRoomDecision {
                                    admitted: false,
                                    session_ticket: None,
                                }));
                            }
                        }
                        let tickets: Vec<_> = room
                            .sessions
                            .iter()
                            .filter(|(k, p)| **k == key || (ban_rejoin && p.identity == identity))
                            .map(|(k, _)| k.clone())
                            .collect();
                        room.notify_control(applied, host, inbound);
                        for t in tickets {
                            self.disconnect(code, &t, "kicked")?;
                        }
                        return Ok(());
                    }
                    _ => unreachable!(),
                }
                let update = p.update();
                if let Some(event) = role_event {
                    room.broadcast(event);
                }
                room.broadcast(update);
            }
        }
        room.notify_control(applied, host, inbound);
        Ok(())
    }
}

impl Room {
    fn update_matching(&mut self, f: impl Fn(&mut crate::hub::Peer) -> bool) {
        let updates: Vec<_> = self
            .sessions
            .values_mut()
            .filter_map(|p| (f(p) && p.tx.is_some()).then(|| p.update()))
            .collect();
        for event in updates {
            self.broadcast(event)
        }
    }
    fn decide(&mut self, cfg: &Config, db: &Store, id: Option<&str>, admitted: bool) -> Result<()> {
        let mut found = false;
        for w in self.waiting.values_mut().filter(|w| w.valid()) {
            let Some(peer) = w
                .peer
                .as_ref()
                .filter(|p| id.is_none_or(|id| id == p.summary.peer_id))
            else {
                continue;
            };
            let session_ticket = admitted
                .then(|| peer.admit(cfg, db, &self.record))
                .transpose()?;
            let mut p = w.peer.take().expect("checked above");
            found = true;
            w.created = Instant::now();
            if let Some(ticket) = &session_ticket {
                p.created = w.created;
                p.set_unmute_allowed(self.record.allow_self_unmute);
                self.sessions.insert(ticket.clone(), p);
            }
            // A decision can race the browser opening its waiting WebSocket.
            w.decision.send_replace(Some(Event::WaitingRoomDecision {
                admitted,
                session_ticket,
            }));
        }
        if !found && id.is_some() {
            return Err(ApiError::bad("unknown_wait_id"));
        }
        Ok(())
    }
}
