use crate::{ApiError, App, Result};
use axum::http::{HeaderMap, StatusCode};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, Mac};
use rand::Rng;
use serde::Deserialize;
use sha2::Sha256;
use std::{
    collections::HashMap,
    net::IpAddr,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

pub(crate) fn random_id() -> String {
    URL_SAFE_NO_PAD.encode(rand::rngs::OsRng.gen::<[u8; 32]>())
}

pub(crate) fn sign(secret: &str, data: &[u8]) -> String {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(data);
    URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}

pub(crate) fn matches_digest(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

pub(crate) fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("authorization")?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

impl App {
    pub(crate) fn client_ip(&self, ip: IpAddr, headers: &HeaderMap) -> IpAddr {
        if Some(ip) == self.config.trusted_proxy_ip {
            if let Some(real) = headers
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse().ok())
            {
                return real;
            }
        }
        ip
    }
    pub(crate) async fn verify_membership(&self, room: &str, user: &str) -> Result<()> {
        let Some(token) = &self.config.membership_token else {
            return Ok(());
        };
        let mut url = self.config.matrix_homeserver_url.clone();
        url.path_segments_mut()
            .map_err(|_| ApiError::INTERNAL)?
            .pop_if_empty()
            .extend([
                "_matrix",
                "client",
                "v3",
                "rooms",
                room,
                "state",
                "m.room.member",
                user,
            ]);
        let denied = ApiError::forbidden("room_membership_required");
        let response = self
            .http
            .get(url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| ApiError(StatusCode::BAD_GATEWAY, "homeserver_unavailable"))?;
        if response.status() != StatusCode::OK {
            return Err(denied);
        }
        #[derive(Deserialize)]
        struct Membership {
            membership: String,
        }
        if response
            .json::<Membership>()
            .await
            .map_err(|_| denied)?
            .membership
            != "join"
        {
            return Err(denied);
        }
        Ok(())
    }

    pub(crate) async fn optional_user(
        &self,
        token: Option<&str>,
        headers: &HeaderMap,
    ) -> Result<Option<String>> {
        let token = token
            .filter(|s| !s.trim().is_empty())
            .or_else(|| bearer(headers).filter(|s| !s.trim().is_empty()));
        match token {
            Some(_) => self.verify(token).await.map(Some),
            None => Ok(None),
        }
    }

    pub(crate) async fn verify(&self, token: Option<&str>) -> Result<String> {
        let invalid = ApiError::OPENID;
        if self.config.allow_dev_openid_bypass {
            return Ok(token.unwrap_or("@dev:hagency.org").to_owned());
        }
        let token = token
            .filter(|s| !s.is_empty() && s.len() <= 4096)
            .ok_or(invalid)?;
        // Never construct a destination from matrix_server_name supplied by clients.
        let url = format!(
            "{}/_matrix/federation/v1/openid/userinfo",
            self.config
                .matrix_homeserver_url
                .as_str()
                .trim_end_matches('/')
        );
        let resp = self
            .http
            .get(url)
            .query(&[("access_token", token)])
            .send()
            .await
            .map_err(|_| ApiError(StatusCode::BAD_GATEWAY, "homeserver_unavailable"))?;
        if resp.status() != StatusCode::OK {
            return Err(invalid);
        }
        #[derive(Deserialize)]
        struct UserInfo {
            sub: String,
        }
        let user = resp.json::<UserInfo>().await.map_err(|_| invalid)?.sub;
        let (local, domain) = user.split_once(':').ok_or(invalid)?;
        if !local.starts_with('@') || local.len() < 2 || domain != self.config.matrix_server_name {
            return Err(invalid);
        }
        Ok(user)
    }
}

const WINDOW: Duration = Duration::from_secs(600);
const LIMIT: u8 = 5;
const LOCKED: ApiError = ApiError(StatusCode::TOO_MANY_REQUESTS, "passcode_rate_limited");

// A correct guest PIN must never reset the host credential lockout.
#[derive(Clone, Hash, PartialEq, Eq)]
pub(crate) enum AttemptKey {
    Join(IpAddr, String),
    HostClaim {
        identity: String,
        meeting_id: String,
    },
}

#[derive(Default)]
pub(crate) struct Attempts(HashMap<AttemptKey, (u8, Instant)>);

impl Attempts {
    pub(crate) fn prune(&mut self) {
        self.0.retain(|_, (_, last)| last.elapsed() < WINDOW);
    }
    pub(crate) fn check(&mut self, key: AttemptKey, correct: bool) -> Result<()> {
        let (left, last) = self.0.entry(key.clone()).or_insert((LIMIT, Instant::now()));
        if last.elapsed() >= WINDOW {
            *left = LIMIT;
        }
        if *left == 0 {
            return Err(LOCKED);
        }
        if correct {
            self.0.remove(&key);
            return Ok(());
        }
        *last = Instant::now();
        *left -= 1;
        Err(if *left == 0 {
            LOCKED
        } else {
            ApiError(StatusCode::FORBIDDEN, "invalid_passcode")
        })
    }
}

// MSC4143 discovery + SFU credential exchange. The media transport is Hagency's.
pub(crate) fn rtc_jwt(secret: &str, user: &str, device: &str, room: &str, ticket: &str) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let now = crate::now_ms() / 1000;
    let claims = serde_json::json!({"iss":"hagency-meet","sub":format!("{user}:{device}"),
        "iat":now,"exp":now+300,"jti":ticket,"video":{"room":room,"roomJoin":true}});
    let body = format!("{header}.{}", URL_SAFE_NO_PAD.encode(claims.to_string()));
    format!("{body}.{}", sign(secret, body.as_bytes()))
}

pub(crate) fn resolve_ticket(secret: &str, ticket: String) -> Result<String> {
    if ticket.matches('.').count() != 2 {
        return Ok(ticket);
    }
    let (body, sig) = ticket.rsplit_once('.').ok_or(ApiError::TICKET)?;
    if !matches_digest(&sign(secret, body.as_bytes()), sig) {
        return Err(ApiError::TICKET);
    }
    let (_, payload) = body.split_once('.').ok_or(ApiError::TICKET)?;
    let bytes = URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|_| ApiError::TICKET)?;
    #[derive(Deserialize)]
    struct Claims {
        exp: i64,
        jti: String,
    }
    let claims: Claims = serde_json::from_slice(&bytes).map_err(|_| ApiError::TICKET)?;
    if claims.exp <= crate::now_ms() / 1000 {
        return Err(ApiError::TICKET);
    }
    Ok(claims.jti)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn valid_attempt_resets_failures_and_lock_expires_after_ten_minutes() {
        let mut a = Attempts::default();
        let key = AttemptKey::Join(IpAddr::from([127, 0, 0, 1]), "a".into());
        for _ in 0..4 {
            assert_eq!(
                a.check(key.clone(), false).unwrap_err().0,
                StatusCode::FORBIDDEN
            )
        }
        a.check(key.clone(), true).unwrap();
        for _ in 0..4 {
            assert_eq!(
                a.check(key.clone(), false).unwrap_err().0,
                StatusCode::FORBIDDEN
            )
        }
        assert_eq!(
            a.check(key.clone(), false).unwrap_err().0,
            StatusCode::TOO_MANY_REQUESTS
        );
        let entry = a.0.get_mut(&key).unwrap();
        entry.1 -= WINDOW;
        a.check(key, true).unwrap();
    }
}
