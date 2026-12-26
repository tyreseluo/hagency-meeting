//! Screen ownership and handoffs are serialized with media updates by the hub lock.
use crate::{
    auth::random_id,
    hub::{Peer, Room},
    ApiError, Result,
};
use hagency_meet_proto::{ParticipantRole as Role, ServerSignalMsg as Event};
use std::time::{Duration, Instant};

const HANDOFF_TTL: Duration = Duration::from_secs(45);
const DISABLED: &str = "guest_screen_share_disabled";
const OCCUPIED: &str = "screen_share_occupied";

pub(crate) struct PendingTakeover {
    request_id: String,
    requester_peer_id: String,
    requester_name: String,
    target_peer_id: String,
    created: Instant,
}

impl Room {
    fn active_peer(&self, id: &str) -> Option<&Peer> {
        self.sessions
            .values()
            .find(|p| p.tx.is_some() && p.summary.peer_id == id)
    }

    fn sharer(&self) -> Option<&Peer> {
        self.sessions
            .values()
            .find(|p| p.tx.is_some() && p.summary.screen_sharing)
    }

    // Reserve the slot while the approved peer is in the OS screen picker.
    fn reserved_for_other(&self, id: &str) -> bool {
        self.takeover_grant
            .as_ref()
            .is_some_and(|(owner, _)| owner != id)
    }

    pub fn expire_sharing(&mut self) {
        self.takeover_grant
            .take_if(|(_, at)| at.elapsed() >= HANDOFF_TTL);
        if let Some(pt) = self
            .pending_takeover
            .take_if(|pt| pt.created.elapsed() >= HANDOFF_TTL)
        {
            self.share_result(pt.request_id, pt.requester_peer_id, Some("expired"));
        }
    }

    fn share_result(&mut self, request_id: String, id: String, reason: Option<&str>) {
        if reason.is_none() {
            self.takeover_grant = Some((id.clone(), Instant::now()));
        }
        if let Some(peer) = self.active_peer(&id) {
            peer.send(Event::ScreenShareRequestResult {
                request_id,
                approved: reason.is_none(),
                reason: reason.map(str::to_owned),
            });
        }
    }

    pub fn request_share(&mut self, ticket: &str) {
        self.expire_sharing();
        let p = &self.sessions[ticket].summary;
        let id = p.peer_id.clone();
        let request_id = random_id();
        if p.role == Role::Guest && !self.record.info.guest_screen_share_allowed {
            return self.share_result(request_id, id, Some(DISABLED));
        }
        let Some(target) = self.sharer().filter(|s| s.summary.peer_id != id) else {
            let reason = self.reserved_for_other(&id).then_some(OCCUPIED);
            return self.share_result(request_id, id, reason);
        };
        // Do not silently replace a request whose caller is awaiting an answer.
        if self.pending_takeover.is_some() {
            return self.share_result(request_id, id, Some(OCCUPIED));
        }
        let pending = PendingTakeover {
            request_id,
            requester_peer_id: id,
            requester_name: p.display_name.clone(),
            target_peer_id: target.summary.peer_id.clone(),
            created: Instant::now(),
        };
        target.send(Event::ScreenShareRequested {
            request_id: pending.request_id.clone(),
            requester_peer_id: pending.requester_peer_id.clone(),
            requester_name: pending.requester_name.clone(),
        });
        self.pending_takeover = Some(pending);
    }

    pub fn respond_share(
        &mut self,
        ticket: &str,
        request_id: String,
        approved: bool,
    ) -> Result<()> {
        self.expire_sharing();
        let peer = self.sessions.get_mut(ticket).ok_or(ApiError::TICKET)?;
        let pt = self
            .pending_takeover
            .take_if(|pt| pt.request_id == request_id && pt.target_peer_id == peer.summary.peer_id)
            .ok_or(ApiError::bad("invalid_takeover_request"))?;
        if approved {
            peer.summary.screen_sharing = false;
            let stopped = peer.update();
            self.broadcast(stopped);
        }
        self.share_result(
            request_id,
            pt.requester_peer_id,
            (!approved).then_some("declined"),
        );
        Ok(())
    }

    pub fn update_media(
        &mut self,
        ticket: &str,
        audio_muted: bool,
        video_muted: bool,
        screen_sharing: bool,
    ) -> Result<()> {
        self.expire_sharing();
        let peer = &self.sessions[ticket];
        let blocked = !audio_muted && !peer.can_unmute;
        let p = &peer.summary;
        if screen_sharing {
            if p.role == Role::Guest && !self.record.info.guest_screen_share_allowed {
                if blocked {
                    peer.send(peer.update());
                }
                return Err(ApiError::forbidden(DISABLED));
            }
            if self.reserved_for_other(&p.peer_id)
                || self
                    .sharer()
                    .is_some_and(|s| s.summary.peer_id != p.peer_id)
            {
                peer.send(peer.update());
                return Err(ApiError::conflict(OCCUPIED));
            }
            self.takeover_grant = None;
        }
        // A denied microphone change must not discard a camera or sharing update.
        if blocked && p.video_muted == video_muted && p.screen_sharing == screen_sharing {
            peer.send(peer.update());
            return Ok(());
        }
        let stopped = (p.screen_sharing && !screen_sharing).then(|| p.peer_id.clone());
        let peer = self.sessions.get_mut(ticket).ok_or(ApiError::TICKET)?;
        peer.summary.audio_muted = audio_muted || blocked;
        peer.summary.video_muted = video_muted;
        peer.summary.screen_sharing = screen_sharing;
        let event = peer.update();
        self.broadcast(event);
        if let Some(id) = stopped {
            self.share_stopped(&id);
        }
        Ok(())
    }

    fn share_stopped(&mut self, id: &str) {
        self.takeover_grant.take_if(|(owner, _)| owner == id);
        if let Some(pt) = self.pending_takeover.take_if(|pt| pt.target_peer_id == id) {
            self.share_result(pt.request_id, pt.requester_peer_id, None);
        }
    }

    pub fn disconnect_sharing(&mut self, id: &str) {
        self.expire_sharing();
        self.pending_takeover
            .take_if(|pt| pt.requester_peer_id == id);
        self.share_stopped(id);
    }

    pub fn revoke_guest_sharing(&mut self) {
        self.expire_sharing();
        let is_guest = |id: &str| {
            self.active_peer(id)
                .is_some_and(|p| p.summary.role == Role::Guest)
        };
        let cancel = self
            .pending_takeover
            .as_ref()
            .is_some_and(|pt| is_guest(&pt.requester_peer_id));
        if self
            .takeover_grant
            .as_ref()
            .is_some_and(|(owner, _)| is_guest(owner))
        {
            self.takeover_grant = None;
        }
        if let Some(pt) = self.pending_takeover.take_if(|_| cancel) {
            self.share_result(pt.request_id, pt.requester_peer_id, Some(DISABLED));
        }
        if let Some(peer) = self
            .sessions
            .values_mut()
            .find(|p| p.summary.role == Role::Guest && p.summary.screen_sharing)
        {
            peer.summary.screen_sharing = false;
            let id = peer.summary.peer_id.clone();
            let stopped = peer.update();
            self.broadcast(stopped);
            self.share_stopped(&id);
        }
    }
}
