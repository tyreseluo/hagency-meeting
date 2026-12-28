//! Shard-local cascade control. A remote publisher has a Router key but no
//! transport, signaling channel, or entry in the outbound subscriber set.
use super::*;

impl Senders {
    pub(super) fn announce(&self, code: &str, t: &mut Publication, active: bool) {
        if active && t.info.kind != Kind::Audio {
            t.requests
                .insert(t.info.rid(Layer::High), KeyframeDemand::Pli);
        }
        let _ = self
            .control
            .try_send(CascadeControlEvent::LocalTrackPublished {
                meeting_code: code.into(),
                peer_id: t.publisher.clone(),
                track_id: t.info.mid.to_string(),
                kind: t.info.kind,
                is_screen_audio: t.info.is_screen_audio,
                codec: t.codec,
            });
    }

    pub(super) fn unpublish(&self, code: &str, t: &Publication) {
        let _ = self
            .control
            .try_send(CascadeControlEvent::LocalTrackUnpublished {
                meeting_code: code.into(),
                peer_id: t.publisher.clone(),
                track_id: t.info.mid.to_string(),
            });
    }

    pub(super) fn remote_keyframe(&self, code: &str, id: &str, mid: Mid, demand: KeyframeDemand) {
        let _ = self
            .control
            .try_send(CascadeControlEvent::RemoteKeyframeNeeded {
                meeting_code: code.into(),
                peer_id: id.into(),
                track_id: mid.to_string(),
                demand,
            });
    }
}

impl State {
    pub(crate) fn inject(
        &mut self,
        s: &mut Shard,
        wire: RoomKey,
        mid: Mid,
        packet: CascadeRtpPacket,
    ) -> io::Result<()> {
        let room = self
            .rooms
            .get(&wire)
            .filter(|r| r.code == packet.meeting_code)
            .ok_or(io::ErrorKind::NotFound)?;
        let key = *room
            .remote_peers
            .get(&packet.peer_id)
            .ok_or(io::ErrorKind::NotFound)?;
        let src = (key, mid);
        let t = room.tracks.get(&src).ok_or(io::ErrorKind::NotFound)?;
        if t.info.kind != packet.kind || t.codec != packet.codec {
            return Err(invalid("cascade packet does not match registered track"));
        }
        self.forward(
            s,
            wire,
            src,
            Inbound {
                mid,
                rid: None,
                codec: packet.codec,
                header: packet.header,
                payload: packet.payload,
                recovered: false,
                arrival: Instant::now(),
            },
            false,
        );
        Ok(())
    }
}

impl Room {
    pub(super) fn publish(
        &mut self,
        r: &mut Router,
        key: PeerKey,
        id: &str,
        info: TrackInfo,
        codec: CodecKind,
    ) -> io::Result<()> {
        let track = r
            .publish_public(key, &info.mid, media_kind(info.kind), codec, info.layers())
            .map_err(routing)?;
        let mut publication = Publication {
            publisher: id.into(),
            stream: if info.kind == Kind::ScreenShare || info.is_screen_audio {
                format!("{id}-screen")
            } else {
                id.into()
            },
            info,
            track,
            reader: r.reader(track).expect("published track"),
            codec,
            demand: None,
            requests: HashMap::new(),
            waiting: false,
            early: VecDeque::new(),
            levels: Default::default(),
        };
        if self.members.contains_key(&key) {
            self.tx
                .announce(&self.code, &mut publication, self.cascade_active);
        }
        self.tracks.insert((key, publication.info.mid), publication);
        Ok(())
    }

    pub(super) fn tap(&self, src: Source, input: &Inbound) {
        let t = &self.tracks[&src];
        let tx = if t.info.kind == Kind::Audio {
            &self.tx.audio
        } else {
            if t.info.quality(input.rid) != t.info.layers().iter().max().copied() {
                return;
            }
            &self.tx.video
        };
        if let Ok(slot) = tx.try_reserve() {
            slot.send(CascadeRtpPacket {
                meeting_code: self.code.clone(),
                peer_id: t.publisher.clone(),
                track_id: src.1.to_string(),
                kind: t.info.kind,
                codec: t.codec,
                header: input.header,
                payload: input.payload.clone(),
            });
        }
    }

    pub(super) fn keyframe(
        &self,
        s: &mut Shard,
        src: Source,
        rid: Option<Rid>,
        kind: KeyframeDemand,
    ) {
        if self.members.contains_key(&src.0) {
            let _ = s.with_peer(src.0, |p| p.request_keyframe(src.1, rid, kind));
        } else {
            self.tx
                .remote_keyframe(&self.code, &self.tracks[&src].publisher, src.1, kind);
        }
    }

    pub(super) fn cascade(
        &mut self,
        r: &mut Router,
        s: &mut Shard,
        id: &str,
        op: Operation,
    ) -> io::Result<()> {
        match op {
            Operation::Activate(active) => {
                self.cascade_active = active;
                if active {
                    for (&(key, _), t) in &mut self.tracks {
                        if self.members.contains_key(&key) {
                            self.tx.announce(&self.code, t, true);
                        }
                    }
                }
            }
            Operation::Upsert(mid, kind, codec, is_screen_audio) => {
                if self.key(id).is_some() {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                let key = match self.remote_peers.get(id) {
                    Some(&key) => key,
                    None => {
                        let key = r
                            .add_peer(
                                self.local,
                                &format!("cascade:{id}"),
                                None,
                                EntityKind::Human,
                            )
                            .map_err(routing)?;
                        self.remote_peers.insert(id.into(), key);
                        key
                    }
                };
                if let Some(old) = self.tracks.get(&(key, mid)) {
                    if old.info.kind == kind
                        && old.codec == codec
                        && old.info.is_screen_audio == is_screen_audio
                    {
                        return Ok(());
                    }
                    self.retire_if(r, s, key, |info| info.mid == mid);
                }
                let info = TrackInfo {
                    mid,
                    kind,
                    is_screen_audio,
                    codecs: vec![codec],
                    rids: Vec::new(),
                };
                if let Err(err) = self.publish(r, key, id, info, codec) {
                    if !self.tracks.keys().any(|src| src.0 == key) {
                        self.remove_remote(r, s, id)?;
                    }
                    return Err(err);
                }
            }
            Operation::RemoveTrack(mid) => {
                if let Some(&key) = self.remote_peers.get(id) {
                    self.retire_if(r, s, key, |info| info.mid == mid);
                    if !self.tracks.keys().any(|src| src.0 == key) {
                        self.remove_remote(r, s, id)?;
                    }
                }
            }
            Operation::RemovePeer => self.remove_remote(r, s, id)?,
            Operation::Keyframe(mid, kind) => {
                let key = self.key(id).ok_or(io::ErrorKind::NotFound)?;
                let t = self
                    .tracks
                    .get_mut(&(key, mid))
                    .ok_or(io::ErrorKind::NotFound)?;
                if t.info.kind == Kind::Audio {
                    return Err(invalid("audio has no keyframes"));
                }
                let rid = t.info.rid(Layer::High);
                if !self.members[&key].connected
                    || !s.with_peer(key, |p| p.request_keyframe(mid, rid, kind))?
                {
                    t.requests.insert(rid, kind);
                }
            }
            Operation::Clear => {
                self.cascade_active = false;
                for id in self.remote_peers.keys().cloned().collect::<Vec<_>>() {
                    self.remove_remote(r, s, &id)?;
                }
            }
        }
        Ok(())
    }

    fn remove_remote(&mut self, r: &mut Router, s: &mut Shard, id: &str) -> io::Result<()> {
        if let Some(key) = self.remote_peers.remove(id) {
            self.retire_if(r, s, key, |_| true);
            for m in self.members.values_mut() {
                m.choices.0.retain(|(k, _), _| *k != key);
            }
            r.remove_peer(key, &mut Vec::new()).map_err(routing)?;
        }
        Ok(())
    }
}
