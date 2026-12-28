use crate::auth::sign;
use crate::cascade::MediaCascadeBridge;
use clap::Parser;
use hagency_meet_proto::{RegionDirectoryResponse, RegionEdgeInfo};
use hagency_meet_sfu::SfuConfig;
use reqwest::Url;
use std::{
    io::{self, Error},
    sync::Arc,
};
use std::{
    net::{IpAddr, SocketAddr},
    path::PathBuf,
};

#[derive(Parser)]
#[command(version, about = "Hagency Meet signaling and meeting control")]
pub struct Config {
    #[cfg(feature = "sfu")]
    #[arg(skip)]
    pub(crate) engine: Option<hagency_meet_sfu::SfuEngine>,
    #[arg(skip)]
    pub(crate) cascade_bridge: Option<Arc<dyn MediaCascadeBridge>>,
    #[arg(long, env = "MEET_NODE_ID", default_value = "default")]
    pub meet_node_id: String,
    #[arg(long, env = "MEET_NODE_LABEL", default_value = "Default")]
    pub meet_node_label: String,
    #[arg(long, env = "MEET_REGION_EDGES")]
    pub meet_region_edges: Option<String>,
    #[arg(long, env = "MEET_PEER_CASCADE_URLS")]
    pub meet_peer_cascade_urls: Option<String>,
    #[arg(long, env, default_value = "0.0.0.0:8090")]
    pub listen_addr: SocketAddr,
    #[arg(long, env, default_value = "https://meeting.hagency.org")]
    pub meet_public_base_url: Url,
    #[arg(long, env)]
    pub meet_ws_public_url: Option<Url>,
    #[arg(long, env, default_value = "/Volumes/HagencyData/hagency-meet/meet.db")]
    pub database_path: PathBuf,
    /// Static Makepad distribution produced by scripts/build-wasm-web.sh.
    #[arg(long, env = "MEET_WEB_DIST_DIR")]
    pub meet_web_dist_dir: Option<PathBuf>,
    #[arg(long, env, default_value = "https://client.hagency.org")]
    pub matrix_homeserver_url: Url,
    /// Expected Matrix ID domain, which can differ from the HTTP host.
    #[arg(long, env, default_value = "hagency.org")]
    pub matrix_server_name: String,
    #[arg(long, env, hide_env_values = true)]
    pub meet_hmac_secret: Option<String>,
    #[arg(long, env)]
    pub meet_hmac_secret_file: Option<PathBuf>,
    #[arg(long, env, default_value_t = 7882)]
    pub udp_mux_port: u16,
    #[arg(long, env, default_value_t = 7881)]
    pub ice_tcp_port: u16,
    #[arg(long, env, default_value_t = 3478)]
    pub stun_turn_port: u16,
    #[arg(
        long,
        env,
        value_delimiter = ',',
        default_value = "192.168.2.188,100.111.75.16"
    )]
    pub ice_candidate_ips: Vec<IpAddr>,
    #[arg(long, env, default_value_t = false)]
    pub allow_dev_openid_bypass: bool,
    /// Fail fast if the production service was built without the SFU engine.
    #[arg(long, env, default_value_t = false)]
    pub require_sfu: bool,
    /// Optional service account used to verify Matrix room membership.
    #[arg(long, env)]
    pub matrix_rtc_membership_token_file: Option<PathBuf>,
    #[arg(skip)]
    pub(crate) membership_token: Option<String>,
    /// Only this direct TCP peer may supply X-Real-IP.
    #[arg(long, env)]
    pub trusted_proxy_ip: Option<IpAddr>,
}

impl Config {
    pub(crate) fn init(&mut self) -> std::io::Result<()> {
        if let Some(dir) = &self.meet_web_dist_dir {
            let root = dir.canonicalize().map_err(|err| {
                Error::new(
                    err.kind(),
                    format!("MEET_WEB_DIST_DIR {}: {err}", dir.display()),
                )
            })?;
            let index = root.join("index.html");
            let resolved = index.canonicalize().map_err(|err| {
                Error::new(
                    err.kind(),
                    format!("MEET_WEB_DIST_DIR requires {}: {err}", index.display()),
                )
            })?;
            if !resolved.starts_with(&root) || !resolved.is_file() {
                return Err(Error::other(
                    "MEET_WEB_DIST_DIR requires a regular index.html inside the distribution",
                ));
            }
            self.meet_web_dist_dir = Some(root);
        }
        self.regions()?;
        self.cascade_urls()?;
        if self.require_sfu && !cfg!(feature = "sfu") {
            return Err(Error::other(
                "REQUIRE_SFU needs a build with --features sfu",
            ));
        }
        if let Some(path) = &self.matrix_rtc_membership_token_file {
            let token = std::fs::read_to_string(path)?;
            if token.trim().is_empty() {
                return Err(Error::other("Empty Matrix membership token"));
            }
            self.membership_token = Some(token.trim().to_owned());
        }
        if let Some(path) = &self.meet_hmac_secret_file {
            self.meet_hmac_secret = Some(std::fs::read_to_string(path)?.trim().to_owned());
        }
        if self.secret().len() < 32 {
            return Err(Error::other(
                "Set MEET_HMAC_SECRET or MEET_HMAC_SECRET_FILE (at least 32 bytes)",
            ));
        }
        for url in [&self.meet_public_base_url, &self.matrix_homeserver_url] {
            if !matches!(url.scheme(), "http" | "https")
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err(Error::other(
                    "Expected HTTP(S) base URL without query or fragment",
                ));
            }
        }
        if self
            .meet_ws_public_url
            .as_ref()
            .is_some_and(|v| !matches!(v.scheme(), "wss" | "ws"))
        {
            return Err(Error::other("Expected ws(s) public URL"));
        }
        if self.allow_dev_openid_bypass {
            tracing::warn!("DEVELOPMENT ONLY: accepting unverified identities");
        }
        Ok(())
    }
    pub(crate) fn secret(&self) -> &str {
        self.meet_hmac_secret.as_deref().unwrap_or_default()
    }
    pub(crate) fn join_url(&self, code: &str) -> String {
        format!(
            "{}/j/{code}",
            self.meet_public_base_url.as_str().trim_end_matches('/')
        )
    }
    pub(crate) fn ws_url(&self) -> String {
        if let Some(url) = &self.meet_ws_public_url {
            return url.to_string();
        }
        let base = self.meet_public_base_url.as_str().trim_end_matches('/');
        format!("{}/api/v1/ws", base.replacen("http", "ws", 1))
    }
    pub fn sfu_config(&self) -> SfuConfig {
        SfuConfig {
            udp_mux_port: self.udp_mux_port,
            ice_tcp_port: self.ice_tcp_port,
            stun_turn_port: self.stun_turn_port,
            advertised_ips: self.ice_candidate_ips.clone(),
            turn_secret: sign(self.secret(), b"turn"),
        }
    }
}

pub(crate) fn node_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}
fn endpoint(url: &Url, schemes: &[&str]) -> io::Result<()> {
    if !schemes.contains(&url.scheme())
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(Error::other("invalid regional endpoint"));
    }
    Ok(())
}
impl Config {
    pub fn set_cascade_bridge(&mut self, bridge: Arc<dyn MediaCascadeBridge>) {
        self.cascade_bridge = Some(bridge);
    }
    pub(crate) fn regions(&self) -> io::Result<RegionDirectoryResponse> {
        if !node_id(&self.meet_node_id) || self.meet_node_label.trim().is_empty() {
            return Err(Error::other("invalid node id or label"));
        }
        endpoint(&self.meet_public_base_url, &["http", "https"])?;
        let canonical_base_url = self
            .meet_public_base_url
            .as_str()
            .trim_end_matches('/')
            .to_owned();
        let mut edges = Vec::<RegionEdgeInfo>::new();
        if let Some(entries) = self
            .meet_region_edges
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            for item in entries.split(',') {
                let fields: Vec<_> = item.split('|').map(str::trim).collect();
                let [id, label, raw] = fields.as_slice() else {
                    return Err(Error::other("expected id|label|api_base_url"));
                };
                if !node_id(id) || label.is_empty() || edges.iter().any(|e| e.id == *id) {
                    return Err(Error::other("invalid or duplicate region"));
                }
                let url = Url::parse(raw).map_err(Error::other)?;
                endpoint(&url, &["http", "https"])?;
                edges.push(RegionEdgeInfo {
                    id: id.to_string(),
                    label: label.to_string(),
                    api_base_url: url.as_str().trim_end_matches('/').into(),
                });
            }
        } else {
            edges.push(RegionEdgeInfo {
                id: self.meet_node_id.clone(),
                label: self.meet_node_label.clone(),
                api_base_url: canonical_base_url.clone(),
            });
        }
        Ok(RegionDirectoryResponse {
            canonical_base_url,
            current_node_id: self.meet_node_id.clone(),
            current_node_label: self.meet_node_label.clone(),
            edges,
        })
    }
    pub(crate) fn cascade_urls(&self) -> io::Result<Vec<Url>> {
        self.meet_peer_cascade_urls
            .as_deref()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| {
                let url = Url::parse(raw).map_err(Error::other)?;
                endpoint(&url, &["ws", "wss"])?;
                Ok(url)
            })
            .collect()
    }
}
