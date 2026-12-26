//! HMAC tokens are bearer credentials. Use a random server-only key and avoid logging them.
//! Tickets are authenticated, not encrypted. Verify expiry and check room membership on use.

use crate::{validate_passcode, MeetingCode, MeetingProtoError, ParticipantRole};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use subtle::ConstantTimeEq;

fn mac(secret: &[u8], purpose: &[u8]) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC accepts any key size");
    mac.update(purpose);
    mac
}

/// A 96-bit tag encoded as 16 URL-safe characters. Input fields have fixed widths.
pub fn sign_pwd_token(secret: &[u8], meeting_code: &MeetingCode, passcode: &str) -> String {
    let mut tag = mac(secret, b"hagency.meet.pwd.v1\0");
    tag.update(meeting_code.digits().as_bytes());
    tag.update(passcode.as_bytes());
    URL_SAFE_NO_PAD.encode(&tag.finalize().into_bytes()[..12])
}

/// Compare canonical encodings in constant time for equal-length tokens.
pub fn verify_pwd_token(
    secret: &[u8],
    meeting_code: &MeetingCode,
    passcode: &str,
    candidate_token: &str,
) -> bool {
    !secret.is_empty()
        && validate_passcode(passcode)
        && bool::from(
            sign_pwd_token(secret, meeting_code, passcode)
                .as_bytes()
                .ct_eq(candidate_token.as_bytes()),
        )
}

/// Signed WS identity. Waiting-room tickets use the wait ID as the peer ID.
/// The signer must derive roles from trusted server state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTicketClaims {
    pub meeting_code: String,
    pub peer_id: String,
    pub user_id: Option<String>,
    pub display_name: String,
    pub role: ParticipantRole,
    /// Exclusive expiry, in Unix milliseconds.
    pub exp_ms: i64,
}

const SESSION: &[u8] = b"hagency.meet.session.v1\0";
const WAITING: &[u8] = b"hagency.meet.waiting.v1\0";

fn sign_ticket(secret: &[u8], purpose: &[u8], claims: &SessionTicketClaims) -> String {
    let payload =
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).expect("serializable ticket fields"));
    let mut tag = mac(secret, purpose);
    tag.update(payload.as_bytes());
    format!(
        "{payload}.{}",
        URL_SAFE_NO_PAD.encode(tag.finalize().into_bytes())
    )
}

fn verify_ticket(
    secret: &[u8],
    purpose: &[u8],
    ticket: &str,
    now_ms: i64,
) -> Result<SessionTicketClaims, MeetingProtoError> {
    use MeetingProtoError::InvalidSignature;
    let (payload, signature) = ticket.split_once('.').ok_or(InvalidSignature)?;
    if secret.is_empty() || signature.len() != 43 {
        return Err(InvalidSignature);
    }
    let signature = URL_SAFE_NO_PAD
        .decode(signature)
        .map_err(|_| InvalidSignature)?;
    let mut tag = mac(secret, purpose);
    tag.update(payload.as_bytes());
    tag.verify_slice(&signature).map_err(|_| InvalidSignature)?;

    // Only decode and allocate claims after verifying the complete MAC.
    let payload = URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|_| InvalidSignature)?;
    let claims: SessionTicketClaims =
        serde_json::from_slice(&payload).map_err(|_| InvalidSignature)?;
    if claims.exp_ms <= now_ms
        || claims.peer_id.trim().is_empty()
        || !validate_luhn_code(&claims.meeting_code)
    {
        return Err(InvalidSignature);
    }
    Ok(claims)
}

fn validate_luhn_code(code: &str) -> bool {
    code.len() == 9 && MeetingCode::parse(code).is_ok()
}

pub fn sign_session_ticket(secret: &[u8], claims: &SessionTicketClaims) -> String {
    sign_ticket(secret, SESSION, claims)
}

pub fn verify_session_ticket(
    secret: &[u8],
    ticket: &str,
    now_ms: i64,
) -> Result<SessionTicketClaims, MeetingProtoError> {
    verify_ticket(secret, SESSION, ticket, now_ms)
}

/// Waiting-room tickets can only be used to wait for admission.
pub fn sign_wait_ticket(secret: &[u8], claims: &SessionTicketClaims) -> String {
    sign_ticket(secret, WAITING, claims)
}

pub fn verify_wait_ticket(
    secret: &[u8],
    ticket: &str,
    now_ms: i64,
) -> Result<SessionTicketClaims, MeetingProtoError> {
    verify_ticket(secret, WAITING, ticket, now_ms)
}
