//! Pure-Rust WebRTC SFU router (`str0m` Sans-I/O), Single-Port UDP Mux (`7882/udp`),
//! ICE-TCP listener (`7881/tcp`), and lightweight STUN/TURN (`3478/udp`).

use std::net::IpAddr;

#[derive(Clone, Debug)]
pub struct SfuConfig {
    pub udp_mux_port: u16,
    pub ice_tcp_port: u16,
    pub stun_turn_port: u16,
    pub advertised_ips: Vec<IpAddr>,
    pub turn_secret: String,
}

impl Default for SfuConfig {
    fn default() -> Self {
        Self {
            udp_mux_port: 7882,
            ice_tcp_port: 7881,
            stun_turn_port: 3478,
            advertised_ips: vec![IpAddr::from([127, 0, 0, 1])],
            turn_secret: "dev-turn-secret".to_string(),
        }
    }
}
