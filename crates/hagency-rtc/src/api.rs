use hagency_meet_proto::{
    CreateMeetingRequest, GuestJoinPolicy, HostControlCommand, JoinGuestRequest,
    JoinMeetingOutcome, JoinMeetingRequest, MeetingCode, MeetingInfo, MeetingStatus,
};
use reqwest::{Client, RequestBuilder, Url};
use serde::{de::DeserializeOwned, Deserialize};
use std::time::Duration;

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

#[derive(Clone)]
pub struct MeetApiClient {
    http: Client,
    meetings: String,
}
impl MeetApiClient {
    pub fn from_env() -> Result<Self, String> {
        Self::new(
            &std::env::var("HAGENCY_MEET_URL")
                .unwrap_or_else(|_| "https://meet.hagency.org".into()),
        )
    }
    pub fn new(base: &str) -> Result<Self, String> {
        let url = Url::parse(base).map_err(|e| e.to_string())?;
        if !matches!(url.scheme(), "http" | "https")
            || url.query().is_some()
            || url.fragment().is_some()
            || url.password().is_some()
            || !url.username().is_empty()
        {
            return Err("expected an HTTP(S) base URL".into());
        }
        let http = Client::builder()
            .use_preconfigured_tls(tls()?)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            http,
            meetings: format!("{}/api/v1/meetings", url.as_str().trim_end_matches('/')),
        })
    }
    fn endpoint(&self, raw: &str, action: &str) -> Result<String, String> {
        if !raw
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b' ' | b'-'))
        {
            return Err("invalid meeting code".into());
        }
        let code = MeetingCode::parse(raw).map_err(|e| e.to_string())?;
        Ok(format!("{}/{}/{}", self.meetings, code.digits(), action))
    }
    pub async fn create_meeting(
        &self,
        request: &CreateMeetingRequest,
    ) -> Result<MeetingInfo, String> {
        json(self.http.post(&self.meetings).json(request)).await
    }
    pub async fn list_meetings(&self) -> Result<Vec<MeetingInfo>, String> {
        json(self.http.get(&self.meetings)).await
    }
    pub async fn preview_meeting(&self, code: &str) -> Result<MeetingPreview, String> {
        json(self.http.get(self.endpoint(code, "preview")?)).await
    }
    pub async fn join_as_matrix_user(
        &self,
        code: &str,
        request: &JoinMeetingRequest,
    ) -> Result<JoinMeetingOutcome, String> {
        json(self.http.post(self.endpoint(code, "join")?).json(request)).await
    }
    pub async fn join_as_guest(
        &self,
        code: &str,
        request: &JoinGuestRequest,
    ) -> Result<JoinMeetingOutcome, String> {
        json(
            self.http
                .post(self.endpoint(code, "join-guest")?)
                .json(request),
        )
        .await
    }
    pub async fn send_host_control(
        &self,
        code: &str,
        ticket: &str,
        command: &HostControlCommand,
    ) -> Result<(), String> {
        json::<serde_json::Value>(
            self.http
                .post(self.endpoint(code, "control")?)
                .bearer_auth(ticket)
                .json(command),
        )
        .await
        .map(|_| ())
    }
}
async fn json<T: DeserializeOwned>(request: RequestBuilder) -> Result<T, String> {
    let response = request
        .send()
        .await
        .map_err(|e| e.without_url().to_string())?;
    let status = response.status();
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
    response
        .json()
        .await
        .map_err(|e| e.without_url().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    #[test]
    fn origin_and_code() {
        let client = MeetApiClient::new("http://192.168.2.188:8090/").unwrap();
        let code = MeetingCode::from_prefix8("12345678").unwrap();
        assert_eq!(
            client.endpoint(&code.formatted(), "join").unwrap(),
            format!(
                "http://192.168.2.188:8090/api/v1/meetings/{}/join",
                code.digits()
            )
        );
        assert!(client.endpoint(&format!("../{code}"), "join").is_err());
        assert!(MeetApiClient::new("file:///etc").is_err());
    }
    #[tokio::test]
    async fn get_meetings() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api =
            MeetApiClient::new(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut b = [0; 1024];
            let n = socket.read(&mut b).await.unwrap();
            assert!(b[..n].starts_with(b"GET /api/v1/meetings HTTP/1.1"));
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n[]")
                .await
                .unwrap();
        });
        assert!(api.list_meetings().await.unwrap().is_empty());
        server.await.unwrap();
    }
}
