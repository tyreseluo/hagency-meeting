use crate::{
    links::{invite_links, parse_web_link},
    parse_meet_deep_link, validate_passcode, MeetingCode, MeetingInfo, MeetingStatus,
    ParsedInviteClipboard,
};
use regex::Regex;
use std::sync::LazyLock;
use time::OffsetDateTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InviteLocale {
    ZhCn,
    EnUs,
}

fn timestamp(ms: i64) -> Option<String> {
    let t = OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()?;
    Some(format!(
        "{} {:02}:{:02} UTC",
        t.date(),
        t.hour(),
        t.minute()
    ))
}

/// Format a copy-ready invitation with credential-free links. Only the
/// participant passcode is shared, on its own line. Never include host credentials.
/// Times are explicitly UTC so all clients show the same instant.
pub fn format_invite_text(info: &MeetingInfo, locale: InviteLocale) -> String {
    let Ok(code) = MeetingCode::parse(&info.meeting_code) else {
        return String::new();
    };
    let (web, deep) = invite_links(info, &code);
    let host = info.host_display_name.replace(['\n', '\r'], " ");
    let title = info.title.replace(['\n', '\r'], " ");
    let mut time = info
        .scheduled_start_ms
        .and_then(timestamp)
        .unwrap_or_else(|| {
            match (locale, info.status) {
                (InviteLocale::ZhCn, MeetingStatus::Scheduled) => "待定",
                (InviteLocale::ZhCn, MeetingStatus::Live) => "进行中",
                (InviteLocale::ZhCn, MeetingStatus::Ended) => "已结束",
                (InviteLocale::EnUs, MeetingStatus::Scheduled) => "To be confirmed",
                (InviteLocale::EnUs, MeetingStatus::Live) => "In progress",
                (InviteLocale::EnUs, MeetingStatus::Ended) => "Ended",
            }
            .to_owned()
        });
    if let Some(end) = info.scheduled_end_ms.and_then(timestamp) {
        time.push_str(" – ");
        time.push_str(&end);
    }
    let (mut text, label) = match locale {
        InviteLocale::ZhCn => (format!(
            "{host} 邀请你参加 Hagency 会议\n会议主题：{title}\n会议时间：{time}\n\n点击链接入会：\n{web}\n使用 Hagency 打开：\n{deep}\n\n会议号：{code}"
        ), "会议密码："),
        InviteLocale::EnUs => (format!(
            "{host} invites you to a Hagency meeting\nTopic: {title}\nTime: {time}\n\nJoin online:\n{web}\nOpen in Hagency:\n{deep}\n\nMeeting ID: {code}"
        ), "Passcode: "),
    };
    if let Some(passcode) = info.passcode.as_deref().filter(|p| validate_passcode(p)) {
        text.push('\n');
        text.push_str(label);
        text.push_str(passcode);
    }
    text
}

static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:[a-z][a-z0-9+.-]*://|/j/)[^\s<>"'，。；、（）【】《》：！？]+"#).unwrap()
});
static CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[0-9]{3}[- ]?[0-9]{3}[- ]?[0-9]{3}").unwrap());
static NON_MEETING_LABEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:电话|手机|热线|联系号码|时间戳?|\b(?:phone|mobile|tel|call|fax|timestamp|time|ts))\s*[:：=]?\s*$")
        .unwrap()
});
static PASSCODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:密码|\bpass(?:code|word))\s*[:：=]?\s*([0-9]{6})(?:$|[^0-9A-Za-z_])")
        .unwrap()
});
static TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:会议主题|会议标题|会议名称|主题|标题|\b(?:topic|title|subject))\s*[:：][ \t]*([^\r\n]+)").unwrap()
});
static NEXT_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:会议号|会议时间|会议密码|密码|meeting id|time|passcode|password)\s*[:：]|https?://|hagency://").unwrap()
});

fn plain_codes(text: &str) -> impl Iterator<Item = MeetingCode> + '_ {
    CODE.find_iter(text).filter_map(move |m| {
        let code = MeetingCode::parse(m.as_str()).ok()?;
        let before = &text[..m.start()];
        let after = &text[m.end()..];
        let part_of_word =
            |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-' | '/');
        // Do not match fragments of identifiers, phone numbers, or fractional timestamps.
        if before.ends_with(part_of_word)
            || after.starts_with(part_of_word)
            || before
                .trim_end_matches(' ')
                .ends_with(|c: char| c.is_ascii_digit() || c == '+')
            || after
                .trim_start_matches(' ')
                .starts_with(|c: char| c.is_ascii_digit())
            || before
                .strip_suffix('.')
                .is_some_and(|s| s.ends_with(|c: char| c.is_ascii_digit()))
            || NON_MEETING_LABEL
                .is_match(&before[before.ceil_char_boundary(before.len().saturating_sub(64))..])
        {
            return None;
        }
        Some(code)
    })
}

/// Prefer a complete web link over a matching native or relative link. Never
/// interpret digits in arbitrary URLs, query strings, or tokens as meeting IDs.
pub fn parse_invite_from_text(clipboard: &str) -> ParsedInviteClipboard {
    let mut result = ParsedInviteClipboard::default();
    let mut multiple = false;
    let text = URL.replace_all(clipboard, |caps: &regex::Captures<'_>| {
        let raw = caps[0].trim_end_matches(['.', ',', ';', ')', ']', '}', '!', '>', '*']);
        let web = parse_web_link(raw);
        let is_web = web.is_some();
        let parsed = web.or_else(|| parse_meet_deep_link(raw)).or_else(|| {
            let rel = raw.strip_prefix("/j/")?;
            parse_web_link(&format!("https://meet.hagency.org/j/{rel}"))
        });
        if let Some(link) = parsed {
            if result
                .meeting_code
                .as_ref()
                .is_some_and(|code| *code != link.meeting_code)
            {
                multiple = true;
            } else {
                result.meeting_code = Some(link.meeting_code);
                if is_web && result.join_url.is_none() {
                    result.join_url = Some(raw.to_owned());
                    result.pwd_token = link.pwd_token.or(result.pwd_token.take());
                } else if result.pwd_token.is_none() {
                    result.pwd_token = link.pwd_token;
                }
            }
        }
        " "
    });
    for code in plain_codes(&text) {
        if result
            .meeting_code
            .as_ref()
            .is_some_and(|known| *known != code)
        {
            multiple = true;
            break;
        }
        result.meeting_code = Some(code);
    }
    if result.meeting_code.is_some() && !multiple {
        result.passcode = PASSCODE.captures(&text).map(|caps| caps[1].to_owned());
        if let Some(caps) = TITLE.captures(&text) {
            let title = NEXT_FIELD.split(&caps[1]).next().unwrap_or_default().trim();
            if !title.is_empty() {
                result.title = Some(title.to_owned());
            }
        }
    }
    result
}
