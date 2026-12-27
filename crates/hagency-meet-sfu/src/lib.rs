//! Single-port WebRTC SFU. Call [SfuEngine::bind] once, then [SfuEngine::join]
//! after authenticating a WebSocket. Forward the returned messages to that
//! socket **in order**, and pass inbound SDP, ICE and subscription messages to
//! [SfuEngine::handle_signal]. Call [SfuEngine::leave] on disconnect or kick.
//! Each new downstream track has its own offer. Answer each offer before
//! initiating another negotiation. Peer IDs must be unique across meetings. Dropping all engine/room handles
//! closes the listeners.
//!
//! Audio and camera tracks share an MSID equal to the publisher ID. Screen
//! shares use `<peer_id>-screen`. Mark presentation tracks with `a=content:slides`
//! or a screen MSID. Reserve the second video m-line for presentation when
//! neither is available. All publications are subscribed at high quality by
//! default. Use q/h/f RIDs or order arbitrary RIDs from low to high.
//!
//! The embedded TURN service relays UDP only to advertised SFU mux addresses.
//! Advertise a reachable public address as well as LAN/VPN candidates when
//! serving internet guests. FluxRTC requires at least 16 bytes for the TURN
//! secret. Use a distinct long random secret for production.
//! Configure the signaling service to refresh credentials before their expiry.
#![forbid(unsafe_code)]

mod cascade;
mod media;
mod mux;
mod sdp;
mod turn;

pub use cascade::{CascadeControlEvent, CascadeReceivers, CascadeRtpPacket};
pub use fluxrtc_core;
pub use fluxrtc_proto;
pub use fluxrtc_proto::{CodecKind, KeyframeDemand, RtpHeaderMeta};
pub use fluxrtc_transport;

pub use fluxrtc_transport::str0m::format::Codec;
use hagency_meet_proto::{ClientSignalMsg, MediaTrackKind, ServerSignalMsg, VideoQualityLayer};
use std::{io, net::IpAddr, sync::Arc};
use tokio::sync::{broadcast, mpsc, oneshot};
pub use turn::generate_turn_credentials;

#[derive(Clone)]
pub struct SfuConfig {
    pub udp_mux_port: u16,
    pub ice_tcp_port: u16,
    pub stun_turn_port: u16,
    pub advertised_ips: Vec<IpAddr>,
    pub turn_secret: String,
}

impl std::fmt::Debug for SfuConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SfuConfig")
            .field("udp_mux_port", &self.udp_mux_port)
            .field("ice_tcp_port", &self.ice_tcp_port)
            .field("stun_turn_port", &self.stun_turn_port)
            .field("advertised_ips", &self.advertised_ips)
            .finish_non_exhaustive()
    }
}

impl Default for SfuConfig {
    fn default() -> Self {
        Self {
            udp_mux_port: 7882,
            ice_tcp_port: 7881,
            stun_turn_port: 3478,
            advertised_ips: vec![IpAddr::from([127, 0, 0, 1])],
            turn_secret: format!("{:032x}", rand::random::<u128>()),
        }
    }
}

/// Original, still encoded RTP payload, attributed by the authenticated connection.
/// This stream is best effort. Consumers must handle broadcast lag and RTP loss.
#[derive(Clone, Debug)]
pub struct AudioTapEvent {
    pub meeting_code: String,
    pub peer_id: String,
    pub rtp_timestamp: u32,
    pub codec: Codec,
    pub payload_bytes: Arc<[u8]>,
}

/// Aggregate layer demand. A publisher can pause encoders omitted from the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerDemand {
    pub meeting_code: String,
    pub peer_id: String,
    pub track_kind: MediaTrackKind,
    pub layers: Vec<VideoQualityLayer>,
}

#[derive(Clone)]
pub struct SfuEngine {
    config: Arc<SfuConfig>,
    commands: mpsc::Sender<Request>,
    path: mux::MediaPath,
    cascade_rx: Arc<std::sync::Mutex<Option<CascadeReceivers>>>,
    audio: broadcast::Sender<AudioTapEvent>,
    demand: broadcast::Sender<LayerDemand>,
}

/// Scoped signaling entry point. Operations verify room membership.
#[derive(Clone)]
pub struct SfuRoom {
    engine: SfuEngine,
    meeting_code: String,
}

enum Command {
    Cascade(String, cascade::Operation),
    ClearAll,
    Join(String, mpsc::Sender<ServerSignalMsg>),
    Signal(ClientSignalMsg),
    Leave,
}
struct Request {
    room: Option<String>,
    id: String,
    command: Command,
    result: oneshot::Sender<io::Result<()>>,
}
fn invalid(reason: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason.to_string())
}

impl SfuEngine {
    /// Binds UDP, passive ICE-TCP and STUN/TURN. Port 0 selects a free port.
    pub async fn bind(config: SfuConfig) -> io::Result<Self> {
        mux::bind(config).await
    }
    /// Includes the actual bound ports. Use this config for TURN credentials.
    pub fn config(&self) -> &SfuConfig {
        &self.config
    }
    pub fn room(&self, meeting_code: &str) -> SfuRoom {
        SfuRoom {
            engine: self.clone(),
            meeting_code: meeting_code.into(),
        }
    }
    /// Subscribe only after establishing recording consent for the relevant rooms.
    pub fn subscribe_audio(&self) -> broadcast::Receiver<AudioTapEvent> {
        self.audio.subscribe()
    }
    /// Relay these hints to publishers to suspend unused encoders. Filtering
    /// in the SFU itself is immediate and independent of this optional hook.
    pub fn subscribe_layer_demand(&self) -> broadcast::Receiver<LayerDemand> {
        self.demand.subscribe()
    }
    async fn request(&self, room: Option<String>, id: &str, command: Command) -> io::Result<()> {
        let (result, rx) = oneshot::channel();
        let closed = || io::Error::new(io::ErrorKind::BrokenPipe, "SFU stopped");
        self.commands
            .send(Request {
                room,
                id: id.into(),
                command,
                result,
            })
            .await
            .map_err(|_| closed())?;
        rx.await.map_err(|_| closed())?
    }
    pub async fn join(
        &self,
        meeting_code: &str,
        peer_id: &str,
    ) -> io::Result<mpsc::Receiver<ServerSignalMsg>> {
        let (tx, rx) = mpsc::channel(32);
        self.request(None, peer_id, Command::Join(meeting_code.into(), tx))
            .await?;
        Ok(rx)
    }
    pub async fn handle_signal(&self, peer_id: &str, msg: ClientSignalMsg) -> io::Result<()> {
        self.request(None, peer_id, Command::Signal(msg)).await
    }
    pub async fn set_subscription(
        &self,
        subscriber_id: &str,
        publisher_id: &str,
        track_kind: MediaTrackKind,
        layer: VideoQualityLayer,
        enabled: bool,
    ) -> io::Result<()> {
        self.handle_signal(
            subscriber_id,
            ClientSignalMsg::SetSubscription {
                peer_id: publisher_id.into(),
                track_kind,
                layer,
                enabled,
            },
        )
        .await
    }
    pub async fn leave(&self, peer_id: &str) -> io::Result<()> {
        self.request(None, peer_id, Command::Leave).await
    }
}

impl SfuRoom {
    pub async fn join(&self, id: &str) -> io::Result<mpsc::Receiver<ServerSignalMsg>> {
        self.engine.join(&self.meeting_code, id).await
    }
    pub async fn handle_signal(&self, id: &str, msg: ClientSignalMsg) -> io::Result<()> {
        self.engine
            .request(Some(self.meeting_code.clone()), id, Command::Signal(msg))
            .await
    }
    pub async fn leave(&self, id: &str) -> io::Result<()> {
        self.engine
            .request(Some(self.meeting_code.clone()), id, Command::Leave)
            .await
    }
}
