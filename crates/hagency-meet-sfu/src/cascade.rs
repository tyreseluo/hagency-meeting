//! Only locally negotiated publications cross the outbound boundary. The
//! embedding server authenticates the link and authorizes room membership.
use crate::{
    invalid, CodecKind, Command, KeyframeDemand, MediaTrackKind, RtpHeaderMeta, SfuEngine,
};
use fluxrtc_transport::str0m::media::Mid;
use std::{io, sync::Arc};
use tokio::sync::mpsc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CascadeControlEvent {
    LocalTrackPublished {
        meeting_code: String,
        peer_id: String,
        track_id: String,
        kind: MediaTrackKind,
        is_screen_audio: bool,
        codec: CodecKind,
    },
    LocalTrackUnpublished {
        meeting_code: String,
        peer_id: String,
        track_id: String,
    },
    RemoteKeyframeNeeded {
        meeting_code: String,
        peer_id: String,
        track_id: String,
        demand: KeyframeDemand,
    },
}

#[derive(Clone, Debug)]
pub struct CascadeRtpPacket {
    pub meeting_code: String,
    pub peer_id: String,
    pub track_id: String,
    pub kind: MediaTrackKind,
    pub codec: CodecKind,
    pub header: RtpHeaderMeta,
    pub payload: Arc<[u8]>,
}

/// Bounded, best-effort queues. Drain all three independently. Reasserting
/// activation replays the local publications after a bridge reconnect.
pub struct CascadeReceivers {
    pub control: mpsc::Receiver<CascadeControlEvent>,
    pub audio: mpsc::Receiver<CascadeRtpPacket>,
    pub video: mpsc::Receiver<CascadeRtpPacket>,
}

#[derive(Clone)]
pub(crate) struct Senders {
    pub control: mpsc::Sender<CascadeControlEvent>,
    pub audio: mpsc::Sender<CascadeRtpPacket>,
    pub video: mpsc::Sender<CascadeRtpPacket>,
}

pub(crate) fn channels() -> (Senders, CascadeReceivers) {
    let (control, c) = mpsc::channel(2048);
    let (audio, a) = mpsc::channel(2048);
    let (video, v) = mpsc::channel(4096);
    (
        Senders {
            control,
            audio,
            video,
        },
        CascadeReceivers {
            control: c,
            audio: a,
            video: v,
        },
    )
}

pub(crate) enum Operation {
    Activate(bool),
    Upsert(Mid, MediaTrackKind, CodecKind, bool),
    RemoveTrack(Mid),
    RemovePeer,
    Keyframe(Mid, KeyframeDemand),
    Clear,
}

fn mid(id: &str) -> io::Result<Mid> {
    // str0m silently truncates and normalizes IDs. Reject aliases.
    let mid = Mid::from(id);
    if id.is_empty() || &*mid != id {
        return Err(invalid("invalid or non-canonical cascade MID"));
    }
    Ok(mid)
}

impl SfuEngine {
    /// Once per engine, including all its clones.
    pub fn take_cascade_receivers(&self) -> Option<CascadeReceivers> {
        self.cascade_rx.lock().expect("cascade receivers").take()
    }

    async fn cascade(&self, code: &str, id: &str, op: Operation) -> io::Result<()> {
        if code.is_empty() || (!matches!(op, Operation::Activate(_)) && id.is_empty()) {
            return Err(invalid("empty peer or meeting ID"));
        }
        self.request(None, id, Command::Cascade(code.into(), op))
            .await
    }

    /// Enable or stop exporting local media. Remote tracks are independent.
    pub async fn set_room_cascade_active(
        &self,
        meeting_code: &str,
        active: bool,
    ) -> io::Result<()> {
        self.cascade(meeting_code, "", Operation::Activate(active))
            .await
    }

    pub async fn upsert_remote_track(
        &self,
        meeting_code: &str,
        peer_id: &str,
        track_id: &str,
        kind: MediaTrackKind,
        codec: CodecKind,
    ) -> io::Result<()> {
        self.upsert_remote_track_with_source(meeting_code, peer_id, track_id, kind, codec, false)
            .await
    }

    /// Register a cascaded source with the same stream grouping as the publisher.
    pub async fn upsert_remote_track_with_source(
        &self,
        meeting_code: &str,
        peer_id: &str,
        track_id: &str,
        kind: MediaTrackKind,
        codec: CodecKind,
        is_screen_audio: bool,
    ) -> io::Result<()> {
        if is_screen_audio && kind != MediaTrackKind::Audio {
            return Err(invalid("screen audio requires an audio track"));
        }
        if (kind == MediaTrackKind::Audio) == matches!(codec, CodecKind::H264 | CodecKind::Vp8) {
            return Err(invalid("cascade media kind and codec disagree"));
        }
        if peer_id.bytes().any(|b| !b.is_ascii_graphic()) {
            return Err(invalid("invalid cascade stream ID"));
        }
        self.cascade(
            meeting_code,
            peer_id,
            Operation::Upsert(mid(track_id)?, kind, codec, is_screen_audio),
        )
        .await
    }

    pub async fn remove_remote_track(
        &self,
        meeting_code: &str,
        peer_id: &str,
        track_id: &str,
    ) -> io::Result<()> {
        self.cascade(
            meeting_code,
            peer_id,
            Operation::RemoveTrack(mid(track_id)?),
        )
        .await
    }

    pub async fn remove_remote_peer(&self, meeting_code: &str, peer_id: &str) -> io::Result<()> {
        self.cascade(meeting_code, peer_id, Operation::RemovePeer)
            .await
    }

    pub async fn clear_all_remote_cascades(&self) -> io::Result<()> {
        self.request(None, "", Command::ClearAll).await
    }

    pub async fn request_local_keyframe(
        &self,
        meeting_code: &str,
        peer_id: &str,
        track_id: &str,
        demand: KeyframeDemand,
    ) -> io::Result<()> {
        self.cascade(
            meeting_code,
            peer_id,
            Operation::Keyframe(mid(track_id)?, demand),
        )
        .await
    }

    /// Inject only into an already registered remote publication. No signaling
    /// queue, local audio tap or outbound cascade queue is involved.
    pub async fn inject_remote_rtp(&self, packet: CascadeRtpPacket) -> io::Result<()> {
        let track = mid(&packet.track_id)?;
        let wire = self
            .path
            .lookup(&packet.meeting_code)
            .ok_or(io::ErrorKind::NotFound)?;
        let owner = self.path.owner(wire).clone();
        self.path
            .mux
            .call(wire, move |s| {
                owner
                    .lock()
                    .expect("media shard")
                    .inject(s, wire, track, packet)
            })
            .await?
    }
}
