use crate::{MeetingCode, MeetingInfo};
use url::{Host, Url};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeetDeepLink {
    pub meeting_code: MeetingCode,
    pub pwd_token: Option<String>,
}

pub(crate) fn valid_token(token: &str) -> bool {
    (1..=128).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(crate) enum Endpoint {
    Web,
    Signaling,
    Native,
}

// Check the parsed host without relying on DNS or textual IP prefixes.
fn allows_cleartext(host: Host<&str>) -> bool {
    match host {
        Host::Domain(name) => name == "localhost",
        Host::Ipv4(ip) => {
            ip.is_loopback() || ip.is_private() || matches!(ip.octets(), [100, 64..=127, ..])
        }
        Host::Ipv6(ip) => ip.is_loopback(),
    }
}

/// Only allow absolute endpoints without credentials, fragments or legacy call hosts.
pub(crate) fn endpoint(raw: &str, kind: Endpoint) -> Option<Url> {
    if raw.contains(['\\', '#'])
        || raw.contains(char::is_whitespace)
        || raw.contains(char::is_control)
    {
        return None;
    }
    let (prefix, rest) = raw.split_once("://")?;
    let authority = rest.split(['/', '?']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    match (kind, url.scheme()) {
        (Endpoint::Web, "https") | (Endpoint::Signaling, "wss") => {}
        (Endpoint::Web, "http") | (Endpoint::Signaling, "ws") if allows_cleartext(url.host()?) => {}
        (Endpoint::Native, "hagency" | "org.hagency.hagency" | "rinx") => {}
        _ => return None,
    }
    let host = url.host_str()?.trim_end_matches('.');
    if !prefix.eq_ignore_ascii_case(url.scheme())
        || !url.username().is_empty()
        || url.password().is_some()
        || host.is_empty()
        || host == "call.element.io"
        || host.ends_with(".call.element.io")
    {
        return None;
    }
    Some(url)
}

fn parse_link(url: &Url, digits: &str) -> Option<MeetDeepLink> {
    if digits.len() != 9
        && !(digits.len() == 11 && digits.as_bytes()[3] == b'-' && digits.as_bytes()[7] == b'-')
    {
        return None;
    }
    let meeting_code = MeetingCode::parse(digits).ok()?;
    let mut pwd_token = None;
    for (key, value) in url.query_pairs() {
        if key == "pwd" {
            if pwd_token.is_some() || !valid_token(&value) {
                return None;
            }
            pwd_token = Some(value.into_owned());
        }
    }
    Some(MeetDeepLink {
        meeting_code,
        pwd_token,
    })
}

/// Parse a native routing target. The server still has to authenticate the token.
pub fn parse_meet_deep_link(raw: &str) -> Option<MeetDeepLink> {
    let url = endpoint(raw, Endpoint::Native)?;
    if !url.host_str()?.eq_ignore_ascii_case("meet") || url.port().is_some() {
        return None;
    }
    let path = raw.split_once("://")?.1.split_once('/')?.1;
    let digits = path.split('?').next()?;
    if url.path().strip_prefix('/')? != digits {
        return None;
    }
    parse_link(&url, digits)
}

pub(crate) fn parse_web_link(raw: &str) -> Option<MeetDeepLink> {
    let url = endpoint(raw, Endpoint::Web)?;
    let (_, digits) = url.path().rsplit_once("/j/")?;
    parse_link(&url, digits)
}

pub(crate) fn invite_links(info: &MeetingInfo, code: &MeetingCode) -> (String, String) {
    let web = parse_web_link(&info.join_url).filter(|link| &link.meeting_code == code);
    let deep = parse_meet_deep_link(&info.deep_link_url).filter(|link| &link.meeting_code == code);
    let token = info
        .pwd_token
        .as_deref()
        .or_else(|| web.as_ref()?.pwd_token.as_deref())
        .or_else(|| deep.as_ref()?.pwd_token.as_deref())
        .filter(|t| valid_token(t));
    let query = token.map(|t| format!("?pwd={t}")).unwrap_or_default();
    let web_url = if web.is_some() {
        info.join_url
            .split('?')
            .next()
            .unwrap_or_default()
            .to_owned()
    } else {
        format!("https://meet.hagency.org/j/{}", code.digits())
    };
    (
        format!("{web_url}{query}"),
        format!("hagency://meet/{}{query}", code.digits()),
    )
}
