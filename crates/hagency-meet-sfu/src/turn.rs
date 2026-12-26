use crate::SfuConfig;
use fluxrtc_transport::turn::{self, TurnConfig};
use hagency_meet_proto::IceServerConfig;

/// TURN REST credentials for the actual control port and every advertised IP.
pub fn generate_turn_credentials(
    config: &SfuConfig,
    peer_id: &str,
    ttl_secs: u64,
) -> IceServerConfig {
    let ice = turn::generate_turn_credentials(
        &TurnConfig {
            advertised_ips: config.advertised_ips.clone(),
            udp_mux_port: config.udp_mux_port,
            stun_turn_port: config.stun_turn_port,
            turn_secret: config.turn_secret.clone(),
        },
        peer_id,
        ttl_secs,
    );
    IceServerConfig {
        urls: ice.urls,
        username: ice.username,
        credential: ice.credential,
    }
}
