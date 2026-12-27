use futures_util::future::join_all;
use hagency_meet_proto::{
    CreateMeetingRequest, GuestJoinPolicy, HostControlCommand, JoinGuestRequest,
    JoinMeetingOutcome, JoinMeetingRequest, MeetingCode, MeetingInfo, MeetingStatus,
};
use reqwest::{Client, RequestBuilder, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::OnceCell;

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct MeetingPreview {
    pub meeting_code: String,
    pub formatted_code: String,
    pub title: String,
    pub host_display_name: String,
    pub status: MeetingStatus,
    pub has_passcode: bool,
    pub guest_join_policy: GuestJoinPolicy,
    pub locked: bool,
    pub participant_count: usize,
}

pub(crate) fn tls() -> Result<rustls::ClientConfig, String> {
    #[cfg(not(target_env = "ohos"))]
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    #[cfg(target_env = "ohos")]
    let provider = rind_rustls::default_provider();
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    Ok(rustls::ClientConfig::builder_with_provider(provider.into())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionEdgeEndpoint {
    pub id: String,
    pub label: String,
    pub api_base_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedMeetRegion {
    /// Public entry for links. Edge addresses are for routing only.
    pub canonical_base_url: String,
    pub node_id: Option<String>,
    pub node_label: Option<String>,
    pub active_api_base_url: String,
    pub rtt_ms: Option<u64>,
    pub fallback_api_bases: Vec<String>,
}

impl ResolvedMeetRegion {
    fn single(entry: String) -> Self {
        Self {
            canonical_base_url: entry.clone(),
            node_id: None,
            node_label: None,
            active_api_base_url: entry,
            rtt_ms: None,
            fallback_api_bases: Vec::new(),
        }
    }
}

#[derive(Deserialize)]
struct RegionDirectory {
    canonical_base_url: Option<String>,
    edges: Vec<RegionEdgeEndpoint>,
}

fn clean_base(base: &str) -> Result<String, String> {
    let url = Url::parse(base).map_err(|e| e.to_string())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.query().is_some()
        || url.fragment().is_some()
        || url.password().is_some()
        || !url.username().is_empty()
    {
        return Err("expected an HTTP(S) base URL".into());
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn http_client(use_proxy: bool) -> Result<Client, String> {
    let mut builder = Client::builder()
        .use_preconfigured_tls(tls()?)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20));
    if !use_proxy {
        builder = builder.no_proxy();
    }
    builder.build().map_err(|e| e.without_url().to_string())
}

async fn probe_edges(
    http: &Client,
    entry: String,
    directory: RegionDirectory,
) -> ResolvedMeetRegion {
    let candidate = |raw: &str| {
        clean_base(raw)
            .ok()
            .filter(|base| !entry.starts_with("https://") || base.starts_with("https://"))
    };
    let mut seen = HashSet::new();
    let probes = directory.edges.into_iter().filter_map(|mut edge| {
        edge.api_base_url = candidate(&edge.api_base_url)?;
        if !seen.insert(edge.api_base_url.clone()) {
            return None;
        }
        Some(async move {
            let start = Instant::now();
            let response = http
                .get(format!("{}/healthz", edge.api_base_url))
                .timeout(Duration::from_millis(2500))
                .send()
                .await
                .ok()?;
            (response.status() == StatusCode::OK).then(|| (start.elapsed(), edge))
        })
    });
    let mut healthy: Vec<_> = join_all(probes).await.into_iter().flatten().collect();
    healthy.sort_by_key(|(elapsed, _)| *elapsed);
    let mut ranked = healthy.into_iter();
    let Some((elapsed, active)) = ranked.next() else {
        return ResolvedMeetRegion::single(entry);
    };
    let canonical_base_url = directory
        .canonical_base_url
        .as_deref()
        .and_then(candidate)
        .unwrap_or_else(|| entry.clone());
    let mut fallback_api_bases: Vec<_> = ranked.map(|(_, edge)| edge.api_base_url).collect();
    if active.api_base_url != entry && !fallback_api_bases.contains(&entry) {
        fallback_api_bases.push(entry);
    }
    ResolvedMeetRegion {
        canonical_base_url,
        node_id: Some(active.id),
        node_label: Some(active.label),
        active_api_base_url: active.api_base_url,
        rtt_ms: Some(elapsed.as_millis() as u64),
        fallback_api_bases,
    }
}

#[derive(Clone)]
pub struct MeetApiClient {
    http: Client,
    primary: String,
    fallbacks: Vec<String>,
    discovery: Option<Arc<OnceCell<ResolvedMeetRegion>>>,
}

impl MeetApiClient {
    /// Defer discovery until the first request, sharing one result across clones.
    pub fn from_env() -> Result<Self, String> {
        let entry = std::env::var("HAGENCY_MEET_URL")
            .unwrap_or_else(|_| "https://meeting.hagency.org".into());
        Self::discovering(&entry)
    }

    fn discovering(entry: &str) -> Result<Self, String> {
        let mut client = Self::new(entry)?;
        client.discovery = Some(Arc::new(OnceCell::new()));
        Ok(client)
    }

    /// Probe directly even when meeting API traffic uses an explicit proxy opt-in.
    pub async fn resolve_region(entry_base: &str) -> Result<ResolvedMeetRegion, String> {
        let entry = clean_base(entry_base)?;
        let http = http_client(false)?;
        let response = http
            .get(format!("{entry}/api/v1/regions"))
            .timeout(Duration::from_secs(3))
            .send()
            .await;
        let directory = match response {
            Ok(response) if response.status().is_success() => response.json().await.ok(),
            _ => None,
        };
        Ok(match directory {
            Some(directory) => probe_edges(&http, entry, directory).await,
            None => ResolvedMeetRegion::single(entry),
        })
    }

    /// Connect to one explicit origin without discovering additional edges.
    pub fn new(base: &str) -> Result<Self, String> {
        Self::with_fallbacks(base, &[])
    }

    pub fn from_resolved(region: &ResolvedMeetRegion) -> Result<Self, String> {
        Self::with_fallbacks(&region.active_api_base_url, &region.fallback_api_bases)
    }

    /// Use trusted API bases in order. A fallback can receive the same
    /// credentials as the primary, including host and guest tickets.
    pub fn with_fallbacks(primary_base: &str, fallbacks: &[String]) -> Result<Self, String> {
        let primary = clean_base(primary_base)?;
        let mut unique = Vec::new();
        for raw in fallbacks {
            let base = clean_base(raw)?;
            if base != primary && !unique.contains(&base) {
                unique.push(base);
            }
        }
        Ok(Self {
            http: http_client(std::env::var_os("HAGENCY_MEET_USE_ENV_PROXY").is_some())?,
            primary,
            fallbacks: unique,
            discovery: None,
        })
    }

    fn meeting_path(raw: &str, action: &str) -> Result<String, String> {
        if !raw
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b' ' | b'-'))
        {
            return Err("invalid meeting code".into());
        }
        let code = MeetingCode::parse(raw).map_err(|e| e.to_string())?;
        Ok(format!("/{}/{}", code.digits(), action))
    }

    // Only a code-specific 404 may mean that the meeting lives on another edge.
    async fn request<T: DeserializeOwned>(
        &self,
        meeting: Option<(&str, &str)>,
        build: impl Fn(&Client, String) -> RequestBuilder,
    ) -> Result<T, String> {
        let path = match meeting {
            Some((code, action)) => Self::meeting_path(code, action)?,
            None => String::new(),
        };
        let (primary, fallbacks) = if let Some(cache) = &self.discovery {
            let region = cache
                .get_or_try_init(|| Self::resolve_region(&self.primary))
                .await?;
            (&region.active_api_base_url, &region.fallback_api_bases)
        } else {
            (&self.primary, &self.fallbacks)
        };
        for (i, base) in std::iter::once(primary).chain(fallbacks).enumerate() {
            let more = i < fallbacks.len();
            let request = build(&self.http, format!("{base}/api/v1/meetings{path}"));
            let response = match request.send().await {
                Ok(response) => response,
                Err(e) if more && !e.is_builder() => continue,
                Err(e) => return Err(e.without_url().to_string()),
            };
            let status = response.status();
            if more
                && (status.is_server_error()
                    || (meeting.is_some() && status == StatusCode::NOT_FOUND))
            {
                continue;
            }
            if !status.is_success() {
                let error = response
                    .json::<serde_json::Value>()
                    .await
                    .unwrap_or_default();
                return Err(format!(
                    "HTTP {status} {}",
                    error["code"].as_str().unwrap_or("request failed")
                ));
            }
            // Only interrupted reads are retryable. A complete but malformed
            // successful payload must not replay a create or join elsewhere.
            match response.bytes().await {
                Err(_) if more => continue,
                Err(e) => return Err(e.without_url().to_string()),
                Ok(body) => {
                    return serde_json::from_slice(&body)
                        .map_err(|_| "error decoding response body".into())
                }
            }
        }
        unreachable!("the primary route always exists")
    }

    pub async fn create_meeting(
        &self,
        request: &CreateMeetingRequest,
    ) -> Result<MeetingInfo, String> {
        self.request(None, |http, url| http.post(url).json(request))
            .await
    }

    pub async fn list_meetings(&self) -> Result<Vec<MeetingInfo>, String> {
        self.request(None, |http, url| http.get(url)).await
    }

    pub async fn preview_meeting(&self, code: &str) -> Result<MeetingPreview, String> {
        self.request(Some((code, "preview")), |http, url| http.get(url))
            .await
    }

    pub async fn preview(&self, code: &str) -> Result<MeetingPreview, String> {
        self.preview_meeting(code).await
    }

    pub async fn join_as_matrix_user(
        &self,
        code: &str,
        request: &JoinMeetingRequest,
    ) -> Result<JoinMeetingOutcome, String> {
        self.request(Some((code, "join")), |http, url| {
            http.post(url).json(request)
        })
        .await
    }

    pub async fn join_as_guest(
        &self,
        code: &str,
        request: &JoinGuestRequest,
    ) -> Result<JoinMeetingOutcome, String> {
        self.request(Some((code, "join-guest")), |http, url| {
            http.post(url).json(request)
        })
        .await
    }

    pub async fn guest_join(
        &self,
        code: &str,
        request: &JoinGuestRequest,
    ) -> Result<JoinMeetingOutcome, String> {
        self.request(Some((code, "guest-join")), |http, url| {
            http.post(url).json(request)
        })
        .await
    }

    pub async fn send_host_control(
        &self,
        code: &str,
        ticket: &str,
        command: &HostControlCommand,
    ) -> Result<(), String> {
        self.request::<serde_json::Value>(Some((code, "control")), |http, url| {
            http.post(url).bearer_auth(ticket).json(command)
        })
        .await
        .map(|_| ())
    }

    pub async fn host_control(
        &self,
        code: &str,
        ticket: &str,
        command: &HostControlCommand,
    ) -> Result<(), String> {
        self.send_host_control(code, ticket, command).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::sync::Mutex;
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
        sync::Barrier,
        task::JoinHandle,
    };

    struct Mock {
        url: String,
        requests: Arc<Mutex<Vec<String>>>,
        task: JoinHandle<()>,
    }

    impl Drop for Mock {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    impl Mock {
        async fn serve(replies: Vec<(u16, Value)>) -> Self {
            Self::start(replies, None, Duration::ZERO).await
        }

        async fn start(
            replies: Vec<(u16, Value)>,
            barrier: Option<Arc<Barrier>>,
            delay: Duration,
        ) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let requests = Arc::new(Mutex::new(Vec::new()));
            let log = requests.clone();
            let task = tokio::spawn(async move {
                let mut replies = replies.into_iter();
                loop {
                    let (socket, _) = listener.accept().await.unwrap();
                    let mut reader = BufReader::new(socket);
                    let mut request = String::new();
                    let mut length = 0;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap() == 0 {
                            return;
                        }
                        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                            length = n.trim().parse().unwrap();
                        }
                        request.push_str(&line);
                        if line == "\r\n" {
                            break;
                        }
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).await.unwrap();
                    request.push_str(std::str::from_utf8(&body).unwrap());
                    log.lock().unwrap().push(request);
                    let (status, body) = replies.next().unwrap_or((418, Value::Null));
                    // Status zero simulates a transport failure before headers.
                    if status == 0 {
                        continue;
                    }
                    if let Some(barrier) = &barrier {
                        barrier.wait().await;
                    }
                    if !delay.is_zero() {
                        tokio::time::sleep(delay).await;
                    }
                    let body = body.to_string();
                    let response = format!(
                        "HTTP/1.1 {status} Mock\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = reader.get_mut().write_all(response.as_bytes()).await;
                }
            });
            Self {
                url,
                requests,
                task,
            }
        }

        fn calls(&self) -> Vec<String> {
            self.requests.lock().unwrap().clone()
        }
    }

    fn code() -> MeetingCode {
        MeetingCode::from_prefix8("12345678").unwrap()
    }

    fn edge(id: &str, url: &str) -> Value {
        json!({"id":id, "label":format!("Region {id}"), "api_base_url":url})
    }

    #[test]
    fn origin_and_code() {
        let client = MeetApiClient::new("http://192.168.2.188:8090///").unwrap();
        assert_eq!(client.primary, "http://192.168.2.188:8090");
        assert_eq!(
            MeetApiClient::meeting_path(&code().formatted(), "join").unwrap(),
            format!("/{}/join", code().digits())
        );
        assert!(MeetApiClient::meeting_path(&format!("../{}", code()), "join").is_err());
        for bad in [
            "file:///etc",
            "https://a:b@host",
            "http://u@host",
            "https://host?q",
            "https://host/#abc",
        ] {
            assert!(MeetApiClient::new(bad).is_err());
            assert!(MeetApiClient::with_fallbacks("https://host", &[bad.into()]).is_err());
        }
    }

    #[tokio::test]
    async fn concurrent_probes_rank_healthy_unique_edges() {
        // Neither edge responds until both probes have arrived.
        let barrier = Arc::new(Barrier::new(2));
        let slow = Mock::start(
            vec![(200, json!({}))],
            Some(barrier.clone()),
            Duration::from_millis(60),
        )
        .await;
        let fast = Mock::start(vec![(200, json!({}))], Some(barrier), Duration::ZERO).await;
        let offline = Mock::serve(vec![(503, Value::Null)]).await;
        let directory = json!({
            "canonical_base_url":"https://meeting.hagency.org/",
            "current_node_id":"us-west", "current_node_label":"北美美西",
            "edges":[edge("us-west", &slow.url), edge("cn-chengdu", &fast.url),
                     edge("duplicate", &format!("{}/", fast.url)), edge("down",&offline.url),
                     edge("invalid", &format!("{}?q",fast.url))]
        });
        let entry = Mock::serve(vec![(200, directory)]).await;
        let region = MeetApiClient::resolve_region(&format!("{}/", entry.url))
            .await
            .unwrap();
        assert_eq!(region.node_id.as_deref(), Some("cn-chengdu"));
        assert_eq!(region.node_label.as_deref(), Some("Region cn-chengdu"));
        assert_eq!(region.canonical_base_url, "https://meeting.hagency.org");
        assert_eq!(region.active_api_base_url, fast.url);
        assert!(region.rtt_ms.is_some());
        assert_eq!(
            region.fallback_api_bases,
            [slow.url.clone(), entry.url.clone()]
        );
        assert!(entry.calls()[0].starts_with("GET /api/v1/regions HTTP/1.1"));
        for server in [&fast, &slow, &offline] {
            assert_eq!(server.calls().len(), 1);
            assert!(server.calls()[0].starts_with("GET /healthz HTTP/1.1"));
        }
    }

    #[tokio::test]
    async fn secure_entry_never_probes_a_downgrade() {
        let insecure = Mock::serve(vec![(200, Value::Null)]).await;
        let directory = serde_json::from_value(json!({
            "canonical_base_url":insecure.url,
            "edges":[edge("downgrade", &insecure.url)]
        }))
        .unwrap();
        let entry = "https://meeting.hagency.org".to_string();
        let region = probe_edges(&http_client(false).unwrap(), entry.clone(), directory).await;
        assert_eq!(region, ResolvedMeetRegion::single(entry));
        assert!(insecure.calls().is_empty());
    }

    #[tokio::test]
    async fn missing_directory_and_unhealthy_edges_keep_the_entry() {
        let edge_server = Mock::serve(vec![(204, Value::Null)]).await;
        let directory = json!({"canonical_base_url":"https://other.test", "edges":[edge("bad", &edge_server.url)]});
        let entry = Mock::serve(vec![
            (404, Value::Null),
            (200, directory),
            (200, json!("invalid")),
            (0, Value::Null),
        ])
        .await;
        for _ in 0..4 {
            assert_eq!(
                MeetApiClient::resolve_region(&entry.url).await.unwrap(),
                ResolvedMeetRegion::single(entry.url.clone())
            );
        }
        assert_eq!(edge_server.calls().len(), 1);
        assert!(MeetApiClient::resolve_region("https://bad:secret@host")
            .await
            .is_err());
    }

    #[tokio::test]
    async fn entry_as_winning_edge_is_not_its_own_fallback() {
        let entry = Mock::serve(vec![(200, json!({}))]).await;
        let directory = serde_json::from_value(json!({
            "canonical_base_url":"https://user:secret@host",
            "edges":[edge("local", &format!("{}/",entry.url)),edge("duplicate",&entry.url)]
        }))
        .unwrap();
        let region = probe_edges(&http_client(false).unwrap(), entry.url.clone(), directory).await;
        assert_eq!(region.node_id.as_deref(), Some("local"));
        assert_eq!(region.canonical_base_url, entry.url);
        assert_eq!(region.active_api_base_url, entry.url);
        assert!(region.fallback_api_bases.is_empty());
        assert_eq!(entry.calls().len(), 1);
    }

    #[tokio::test]
    async fn automatic_discovery_runs_once_for_shared_clients() {
        let edge_server =
            Mock::serve(vec![(200, json!({})), (200, json!([])), (200, json!([]))]).await;
        let entry = Mock::serve(vec![(
            200,
            json!({"edges":[edge("local",&edge_server.url)]}),
        )])
        .await;
        let client = MeetApiClient::discovering(&entry.url).unwrap();
        let clone = client.clone();
        let concurrent = tokio::spawn(async move { clone.list_meetings().await });
        assert!(client.list_meetings().await.unwrap().is_empty());
        assert!(concurrent.await.unwrap().unwrap().is_empty());
        assert_eq!(entry.calls().len(), 1);
        assert_eq!(edge_server.calls().len(), 3);
        assert!(edge_server.calls()[1].starts_with("GET /api/v1/meetings HTTP/1.1"));
    }

    fn meeting() -> Value {
        json!({
            "meeting_id":"id","meeting_code":code().digits(),"formatted_code":code().formatted(),
            "title":"Regional meeting","host_display_name":"Host","status":"live",
            "has_passcode":true,"guest_join_policy":"passcode_direct","locked":false,
            "participant_count":3,"guest_screen_share_allowed":true,
            "join_url":"https://meeting.hagency.org","deep_link_url":"hagency://meet"
        })
    }

    fn guest() -> JoinGuestRequest {
        JoinGuestRequest {
            display_name: "Guest".into(),
            passcode: Some("123456".into()),
            pwd_token: None,
            resume_ticket: None,
        }
    }

    #[tokio::test]
    async fn code_requests_retry_404_but_stop_on_bad_credentials() {
        let primary = Mock::serve(vec![
            (404, Value::Null),
            (404, Value::Null),
            (403, json!({"code":"invalid_passcode"})),
            (404, Value::Null),
            (404, Value::Null),
            (404, Value::Null),
        ])
        .await;
        let waiting = json!({"state":"waiting","wait_id":"id","wait_ticket":"ticket",
            "ws_url":"wss://example.test/","meeting_title":"Regional meeting"});
        let fallback = Mock::serve(vec![
            (200, meeting()),
            (200, waiting.clone()),
            (200, waiting.clone()),
            (200, waiting),
            (401, json!({"code":"unauthorized"})),
        ])
        .await;
        let unused = Mock::serve(vec![(200, json!({}))]).await;
        let mut region = ResolvedMeetRegion::single(primary.url.clone());
        region.fallback_api_bases = vec![fallback.url.clone(), unused.url.clone()];
        let api = MeetApiClient::from_resolved(&region).unwrap();
        let raw = code().formatted();
        assert_eq!(
            api.preview_meeting(&raw).await.unwrap().participant_count,
            3
        );
        assert!(matches!(
            api.join_as_guest(&raw, &guest()).await.unwrap(),
            JoinMeetingOutcome::Waiting { .. }
        ));
        let err = api.join_as_guest(&raw, &guest()).await.unwrap_err();
        assert!(err.contains("403") && err.contains("invalid_passcode"));
        assert_eq!(fallback.calls().len(), 2);
        api.guest_join(&raw, &guest()).await.unwrap();
        let matrix = serde_json::from_value(json!({"display_name":"Matrix user"})).unwrap();
        api.join_as_matrix_user(&raw, &matrix).await.unwrap();
        let err = api
            .send_host_control(&raw, "session", &HostControlCommand::AdmitAllWaiting)
            .await
            .unwrap_err();
        assert!(err.contains("401"));
        assert!(unused.calls().is_empty());
        let calls = fallback.calls();
        assert_eq!(calls.len(), 5);
        for (request, action) in
            calls
                .iter()
                .zip(["preview", "join-guest", "guest-join", "join", "control"])
        {
            assert!(request.contains(&format!(
                "/api/v1/meetings/{}/{action} HTTP/1.1",
                code().digits()
            )));
        }
        assert!(calls[1].contains(r#""passcode":"123456""#));
        assert!(calls[4]
            .to_ascii_lowercase()
            .contains("authorization: bearer session"));
    }

    #[tokio::test]
    async fn collection_routes_retry_only_transport_and_server_errors() {
        let primary = Mock::serve(vec![
            (0, Value::Null),
            (503, Value::Null),
            (404, Value::Null),
            (404, Value::Null),
            (200, json!({})),
            (200, json!([])),
        ])
        .await;
        let second = Mock::serve(vec![(502, Value::Null), (200, meeting())]).await;
        let third = Mock::serve(vec![(200, json!([]))]).await;
        let api = MeetApiClient::with_fallbacks(
            &primary.url,
            &[
                primary.url.clone(),
                second.url.clone(),
                format!("{}/", second.url),
                third.url.clone(),
            ],
        )
        .unwrap();
        let req = serde_json::from_value(json!({"title":"Regional meeting"})).unwrap();
        assert!(api.list_meetings().await.unwrap().is_empty());
        assert_eq!(
            api.create_meeting(&req).await.unwrap().title,
            "Regional meeting"
        );
        assert!(api.create_meeting(&req).await.unwrap_err().contains("404"));
        assert!(api.list_meetings().await.unwrap_err().contains("404"));
        assert!(api.create_meeting(&req).await.is_err());
        assert!(api.list_meetings().await.unwrap().is_empty());
        assert_eq!(second.calls().len(), 2);
        assert_eq!(third.calls().len(), 1);
    }
}
