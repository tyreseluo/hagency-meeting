use super::*;

#[test]
fn wave0_luhn_meeting_code_round_trip() {
    let code = MeetingCode::from_prefix8("83920451").unwrap();
    let formatted = code.formatted();
    let parsed = MeetingCode::parse(&formatted).unwrap();
    assert_eq!(code, parsed);
    assert!(!parsed.is_pmi());
}

use serde_json::json;

const CODE: &str = "839204518";
const SECRET: &[u8] = b"example test key";
const TOKEN: &str = "AbCd-EfG_0123456";

fn code() -> MeetingCode {
    MeetingCode::parse(CODE).unwrap()
}

#[test]
fn supported_number_formats() {
    for raw in [CODE, "839-204-518", "839 204 518", " 839204518\n"] {
        assert_eq!(MeetingCode::parse(raw).unwrap().digits(), CODE);
    }
    assert_eq!(code().to_string(), "839-204-518");
    assert_eq!(compute_luhn_check_digit("83920451"), '8');
    assert_eq!(
        MeetingCode::parse("839-204-517"),
        Err(MeetingProtoError::ChecksumMismatch)
    );
}

#[test]
fn rejects_letters_unicode_digits_and_malformed_grouping() {
    for raw in [
        "83920a4518",
        "839-204 518",
        "8392-04-518",
        "839.204.518",
        "８３９２０４５１８",
        "839\t204\t518",
        "000000000",
        "",
        "☎839204518",
    ] {
        assert!(MeetingCode::parse(raw).is_err(), "{raw}");
    }
    for raw in ["01234567", "九12345", "123", "123456789"] {
        assert!(MeetingCode::from_prefix8(raw).is_err());
    }
}

#[test]
fn luhn_prefix_boundaries() {
    for (prefix, expected, pmi) in [
        ("10000000", "100000009", false),
        ("89999999", "899999999", false),
        ("90000000", "900000001", true),
        ("99999999", "999999998", true),
    ] {
        let code = MeetingCode::from_prefix8(prefix).unwrap();
        assert_eq!(code.digits(), expected);
        assert_eq!(code.is_pmi(), pmi);
        assert!(validate_luhn9(expected));
    }
}

#[test]
fn rejects_every_single_digit_typo() {
    for i in 0..9 {
        for digit in b'0'..=b'9' {
            let mut changed = *b"839204518";
            if changed[i] != digit {
                changed[i] = digit;
                assert!(!validate_luhn9(std::str::from_utf8(&changed).unwrap()));
            }
        }
    }
}

#[test]
fn detects_adjacent_transpositions() {
    for i in 0..8 {
        let mut changed = *b"839204518";
        changed.swap(i, i + 1);
        assert!(!validate_luhn9(std::str::from_utf8(&changed).unwrap()));
    }
}

#[test]
fn standard_luhn_cannot_detect_09_to_90() {
    assert!(validate_luhn9("109876540"));
    assert!(validate_luhn9("190876540"));
}

#[test]
fn deserialize_requires_a_valid_meeting_code() {
    assert_eq!(serde_json::to_value(code()).unwrap(), CODE);
    assert_eq!(
        serde_json::from_value::<MeetingCode>(json!("839-204-518")).unwrap(),
        code()
    );
    assert!(serde_json::from_value::<MeetingCode>(json!("839204517")).is_err());
    assert!(serde_json::from_value::<MeetingCode>(json!("")).is_err());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn generated_codes_stay_in_their_own_ranges() {
    for _ in 0..256 {
        let normal = MeetingCode::generate_random();
        let pmi = MeetingCode::generate_pmi();
        assert!(!normal.is_pmi());
        assert!(pmi.is_pmi());
        for id in [normal, pmi] {
            assert_eq!(MeetingCode::parse(id.digits()).unwrap(), id);
        }
    }
}

#[test]
fn passcodes_are_six_ascii_digits_including_leading_zeros() {
    #[cfg(not(target_arch = "wasm32"))]
    for _ in 0..256 {
        assert!(validate_passcode(&Passcode::generate_6digit()));
    }
    assert!(validate_passcode("000000"));
    for value in [
        "",
        "12345",
        "1234567",
        "１２３４５６",
        "1234 5",
        " 123456",
        "12345x",
    ] {
        assert!(!validate_passcode(value));
    }
}

#[test]
fn guest_default_remains_direct() {
    let request: CreateMeetingRequest = serde_json::from_value(json!({"title":"Sync"})).unwrap();
    assert_eq!(request.guest_join_policy, GuestJoinPolicy::PasscodeDirect);
}

#[test]
fn pwd_token_is_url_safe_and_bound_to_passcode() {
    let token = sign_pwd_token(SECRET, &code(), "012345");
    assert_eq!(token.len(), 16);
    assert!(token
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    assert!(verify_pwd_token(SECRET, &code(), "012345", &token));
    assert!(!verify_pwd_token(SECRET, &code(), "012346", &token));
    assert!(!verify_pwd_token(SECRET, &code(), "012345", &token[..15]));
    assert!(!verify_pwd_token(
        SECRET,
        &code(),
        "012345",
        &format!("{token}=")
    ));
}

#[test]
fn pwd_token_is_bound_to_meeting_and_secret() {
    let token = sign_pwd_token(SECRET, &code(), "012345");
    assert!(!verify_pwd_token(b"another key", &code(), "012345", &token));
    assert!(!verify_pwd_token(
        SECRET,
        &MeetingCode::parse("123456782").unwrap(),
        "012345",
        &token
    ));
}

#[test]
fn no_authentication_with_empty_secret_or_invalid_passcode() {
    for (key, pass) in [(SECRET, ""), (SECRET, "123abc"), (b"".as_slice(), "123456")] {
        assert!(!verify_pwd_token(
            key,
            &code(),
            pass,
            &sign_pwd_token(key, &code(), pass)
        ));
    }
}

fn claims() -> SessionTicketClaims {
    SessionTicketClaims {
        meeting_code: CODE.to_owned(),
        peer_id: "peer1".into(),
        user_id: Some("@alice:example.org".into()),
        display_name: "Alice 李".into(),
        role: ParticipantRole::CoHost,
        exp_ms: 10_000,
    }
}

#[test]
fn session_round_trip_and_expiry() {
    let ticket = sign_session_ticket(SECRET, &claims());
    assert_eq!(
        verify_session_ticket(SECRET, &ticket, 9999).unwrap(),
        claims()
    );
    for now in [10_000, 10_001] {
        assert!(verify_session_ticket(SECRET, &ticket, now).is_err());
    }
}

#[test]
fn session_rejects_another_key_or_signature() {
    let ticket = sign_session_ticket(SECRET, &claims());
    let mut changed = claims();
    changed.role = ParticipantRole::Host;
    let elevated = sign_session_ticket(SECRET, &changed);
    let forged = format!(
        "{}.{}",
        elevated.split_once('.').unwrap().0,
        ticket.split_once('.').unwrap().1
    );
    assert!(verify_session_ticket(SECRET, &forged, 0).is_err());
    assert!(verify_session_ticket(b"other", &ticket, 0).is_err());
}

#[test]
fn malformed_tickets_fail_closed() {
    let ticket = sign_session_ticket(SECRET, &claims());
    for input in [
        "",
        "bad.payload",
        ".",
        &format!("{ticket}.x"),
        &ticket[..ticket.len() - 1],
        &format!("{ticket}="),
    ] {
        assert!(verify_session_ticket(SECRET, input, 0).is_err());
    }
    assert!(verify_session_ticket(b"", &sign_session_ticket(b"", &claims()), 0).is_err());
}

#[test]
fn signed_invalid_claims_rejected() {
    let mut identity = claims();
    identity.meeting_code = "839204517".into();
    assert!(verify_session_ticket(SECRET, &sign_session_ticket(SECRET, &identity), 0).is_err());
    identity.meeting_code = CODE.into();
    identity.peer_id.clear();
    assert!(verify_session_ticket(SECRET, &sign_session_ticket(SECRET, &identity), 0).is_err());
}

#[test]
fn waiting_room_cannot_grant_session_access() {
    let guest = SessionTicketClaims {
        role: ParticipantRole::Guest,
        user_id: None,
        ..claims()
    };
    let wait = sign_wait_ticket(SECRET, &guest);
    let session = sign_session_ticket(SECRET, &guest);
    assert!(verify_session_ticket(SECRET, &wait, 0).is_err());
    assert!(verify_wait_ticket(SECRET, &session, 0).is_err());
    assert_eq!(verify_wait_ticket(SECRET, &wait, 0).unwrap(), guest);
    assert!(verify_wait_ticket(SECRET, &wait, guest.exp_ms).is_err());
}

fn meeting() -> MeetingInfo {
    serde_json::from_value(json!({
        "meeting_id":"meet-1", "meeting_code":CODE, "formatted_code":"839-204-518",
        "title":"Falcon 产品例会", "host_user_id":"@alice:example.org", "host_display_name":"Alice",
        "status":"scheduled", "guest_join_policy":"passcode_direct", "locked":false,
        "guest_screen_share_allowed":false, "has_passcode":true, "passcode":"001234",
        "pwd_token":TOKEN, "join_url":"", "deep_link_url":"", "participant_count":2,
        "scheduled_start_ms":0, "scheduled_end_ms":3600000
    }))
    .unwrap()
}

#[test]
fn english_and_chinese_invitations_round_trip() {
    let info = meeting();
    for locale in [InviteLocale::ZhCn, InviteLocale::EnUs] {
        let text = format_invite_text(&info, locale);
        assert!(text.contains("Alice"));
        assert!(text.contains("1970-01-01 00:00 UTC – 1970-01-01 01:00 UTC"));
        assert!(text.contains("839-204-518"));
        assert!(text
            .lines()
            .any(|line| line == format!("hagency://meet/{CODE}")));
        assert!(!text.contains('?'));
        assert!(!text.contains(TOKEN));
        assert_eq!(
            parse_invite_from_text(&text),
            ParsedInviteClipboard {
                meeting_code: Some(code()),
                title: Some(info.title.clone()),
                passcode: info.passcode.clone(),
                pwd_token: None,
                join_url: Some(format!("https://meet.hagency.org/j/{CODE}")),
            }
        );
    }
}

#[test]
fn custom_invites_never_share_legacy_credentials_in_urls() {
    let mut info = meeting();
    let web = format!("https://example.org/team/j/{CODE}");
    let deep = format!("hagency://meet/{CODE}");
    info.deep_link_url = format!("{deep}?pwd=stale");
    for query in [
        "?pwd=stale",
        "?ref=mail&pwd=stale",
        "?pwd=&pwd=stale",
        "?passcode=001234#frag",
    ] {
        info.join_url = format!("{web}{query}");
        for (locale, password_line) in [
            (InviteLocale::ZhCn, "会议密码：001234"),
            (InviteLocale::EnUs, "Passcode: 001234"),
        ] {
            let text = format_invite_text(&info, locale);
            assert!(text.lines().any(|line| line == web));
            assert!(text.lines().any(|line| line == deep));
            assert!(!text.contains('?'));
            assert!(!text.contains(TOKEN));
            assert!(!text.contains("stale"));
            assert_eq!(text.lines().last(), Some(password_line));
            assert_eq!(text.matches("001234").count(), 1);
        }
    }
}

#[test]
fn legacy_links_are_readable_but_never_forwarded_with_credentials() {
    let mut info = meeting();
    info.pwd_token = None;
    info.passcode = None;
    info.join_url = format!("https://example.org/j/{CODE}?pwd={TOKEN}");
    info.deep_link_url = format!("hagency://meet/{CODE}?pwd={TOKEN}");
    for url in [&info.join_url, &info.deep_link_url] {
        let parsed = parse_invite_from_text(url);
        assert_eq!(parsed.pwd_token.as_deref(), Some(TOKEN));
        let clean = strip_pwd_from_join_url(url);
        assert_eq!(strip_pwd_from_join_url(&clean), clean);
        assert!(format_invite_text(&info, InviteLocale::EnUs)
            .lines()
            .any(|line| line == clean));
    }
    let card = MatrixMeetingInviteContent::from_meeting(&info).unwrap();
    assert_eq!(card.join_url, format!("https://example.org/j/{CODE}"));
    assert_eq!(card.pwd_token, None);
    let mut legacy = serde_json::to_value(&card).unwrap();
    legacy["join_url"] = json!(info.join_url);
    let parsed = MatrixMeetingInviteContent::parse(&legacy.to_string()).unwrap();
    assert_eq!(parsed.pwd_token.as_deref(), Some(TOKEN));
}

#[test]
fn redacted_live_invitation_omits_credentials() {
    let mut info = meeting();
    info.passcode = None;
    info.pwd_token = None;
    info.scheduled_start_ms = None;
    info.scheduled_end_ms = None;
    info.status = MeetingStatus::Live;
    let text = format_invite_text(&info, InviteLocale::ZhCn);
    assert!(text.contains("进行中"));
    assert!(!text.contains("密码"));
    assert!(!text.contains("?pwd="));
}

#[test]
fn parses_wechat_and_feishu_text() {
    let raw = "转发【会议主题：设计评审\r\n时间：2026-01-02 16:00\n点击入会：https://meet.hagency.org/j/839204518?pwd=abc_123-DEF456。\n#会议号：839 204 518，密码：003421】";
    let parsed = parse_invite_from_text(raw);
    assert_eq!(parsed.title.as_deref(), Some("设计评审"));
    assert_eq!(parsed.meeting_code, Some(code()));
    assert_eq!(parsed.pwd_token.as_deref(), Some("abc_123-DEF456"));
    assert_eq!(parsed.passcode.as_deref(), Some("003421"));
}

#[test]
fn email_invite_with_mixed_case_and_punctuation() {
    let raw = "Subject: Weekly Review\nJoin <https://example.org/j/839204518?ref=mail&pwd=abc_DEF-123456>.\nPASSWORD: 012345.";
    let parsed = parse_invite_from_text(raw);
    assert_eq!(parsed.title.as_deref(), Some("Weekly Review"));
    assert_eq!(
        parsed.join_url.as_deref(),
        Some("https://example.org/j/839204518?ref=mail&pwd=abc_DEF-123456")
    );
    assert_eq!(parsed.passcode.as_deref(), Some("012345"));
}

#[test]
fn recognizes_plain_numbers_and_labeled_passwords() {
    for raw in [
        "839204518",
        "会议号：839 204 518",
        "Meeting ID: 839-204-518",
    ] {
        for label in ["密码", "会议密码", "Password", "Passcode"] {
            let parsed = parse_invite_from_text(&format!("{raw} {label}: 001234"));
            assert_eq!(parsed.meeting_code, Some(code()), "{raw}");
            assert_eq!(parsed.passcode.as_deref(), Some("001234"));
        }
    }
}

#[test]
fn recognizes_relative_and_native_links() {
    for prefix in ["/j/", "hagency://meet/"] {
        let parsed = parse_invite_from_text(&format!("Open ({prefix}{CODE}?pwd={TOKEN})."));
        assert_eq!(parsed.meeting_code, Some(code()));
        assert_eq!(parsed.pwd_token.as_deref(), Some(TOKEN));
    }
}

#[test]
fn ignores_phone_numbers_times_and_identifiers() {
    for text in [
        "+86 839 204 518",
        "18392045189",
        "Tel: 839-204-518",
        "手机：839204518",
        "839-204-5189",
        "2026-12-26 16:39:45.839204518",
        "subject: report 17839204518",
        "abc839204518",
        "839204518abc",
        "123456 Password: 123456",
        "839204517",
        "https://example.org/contact/839204518",
        "https://call.element.io/j/839204518",
    ] {
        assert_eq!(
            parse_invite_from_text(text),
            ParsedInviteClipboard::default(),
            "{text}"
        );
    }
}

#[test]
fn ignores_unlabeled_and_malformed_passcodes() {
    for text in [
        "12:34:56",
        "123456",
        "Password: 1234567",
        "密码：12x456",
        "password: 123456a",
    ] {
        assert_eq!(
            parse_invite_from_text(&format!("839-204-518\n{text}")).passcode,
            None
        );
    }
}

#[test]
fn does_not_combine_credentials_from_unrelated_links() {
    let parsed = parse_invite_from_text(
        "https://example.org/j/839204518\nhagency://meet/123456782?pwd=other\nPassword: 123456",
    );
    assert_eq!(parsed.meeting_code, Some(code()));
    assert_eq!(parsed.pwd_token, None);
    assert_eq!(parsed.passcode, None);
}

#[test]
fn deep_link_validates_code_and_decodes_query() {
    let link = parse_meet_deep_link("hagency://meet/839204518?foo=1&pwd=abc%5F123").unwrap();
    assert_eq!(link.meeting_code, code());
    assert_eq!(link.pwd_token.as_deref(), Some("abc_123"));
    assert!(parse_meet_deep_link("hagency://meet/900000001")
        .unwrap()
        .meeting_code
        .is_pmi());
}

#[test]
fn rejects_invalid_deep_links() {
    for raw in [
        "https://meet/839204518",
        "hagency://meet.evil/839204518",
        "hagency://meet/839204517",
        "hagency://user@meet/839204518",
        "hagency://@meet/839204518",
        "hagency://meet:88/839204518",
        "hagency://meet/839204518/x",
        "hagency://meet/a/../839204518",
        "hagency://meet/839204518?pwd=x&pwd=y",
        "hagency://meet/839204518?pwd=",
        "hagency://meet/839204518?pwd=%0A",
    ] {
        assert!(parse_meet_deep_link(raw).is_none(), "{raw}");
    }
}

#[test]
fn well_known_defaults_and_explicit_fields() {
    let config = parse_well_known_meet_config(
        r#"{"org.hagency.meet":{"base_url":"https://meet.example.org/path/"}}"#,
    )
    .unwrap();
    assert_eq!(config.base_url, "https://meet.example.org/path");
    assert_eq!(config.api_url, "https://meet.example.org/path/api/v1");
    assert_eq!(config.ws_url, "wss://meet.example.org/path/api/v1/ws");
    assert_eq!(
        config.join_url_template,
        "https://meet.example.org/path/j/{code}"
    );
    let mut config = config;
    config.ws_url = "wss://signal.example.org/socket".into();
    assert_eq!(
        parse_well_known_meet_config(&json!({WELL_KNOWN_MEET_KEY:config}).to_string()),
        Some(config)
    );
}

#[test]
fn msc4143_fallback_skips_forbidden_focus() {
    let raw = json!({"org.matrix.msc4143.rtc_foci":[
        {"type":"livekit","livekit_service_url":"https://call.element.io/"},
        {"type":"livekit","livekit_service_url":"https://meet.example.org/matrix-rtc/"}
    ]});
    assert_eq!(
        parse_well_known_meet_config(&raw.to_string())
            .unwrap()
            .base_url,
        "https://meet.example.org"
    );
}

#[test]
fn explicit_config_wins_over_fallback() {
    let mut raw = json!({"org.hagency.meet":{"base_url":"https://org.example"},
        "org.matrix.msc4143.rtc_foci":[{"type":"livekit","livekit_service_url":"https://fallback.example"}]});
    assert_eq!(
        parse_well_known_meet_config(&raw.to_string())
            .unwrap()
            .base_url,
        "https://org.example"
    );
    raw[WELL_KNOWN_MEET_KEY]["base_url"] = json!("https://call.element.io");
    assert!(parse_well_known_meet_config(&raw.to_string()).is_none());
}

#[test]
fn discovery_rejects_unsafe_endpoints() {
    for (key, value) in [
        ("base_url", "https://CALL.ELEMENT.IO./"),
        ("base_url", "http://meet.example.org"),
        ("api_url", "https://sub.call.element.io/api"),
        ("ws_url", "wss://call.element.io/ws"),
        ("join_url_template", "https://call.element.io/j/{code}"),
        ("api_url", "https://user@meet.example.org"),
        ("ws_url", "ws://meet.example.org/ws"),
        ("base_url", "javascript:alert(1)"),
        ("base_url", "https:example.org"),
    ] {
        let mut raw = json!({"base_url":"https://meet.example.org"});
        raw[key] = json!(value);
        assert!(
            parse_well_known_meet_config(&json!({WELL_KNOWN_MEET_KEY:raw}).to_string()).is_none(),
            "{value}"
        );
    }
}

#[test]
fn malformed_discovery_is_ignored() {
    for raw in ["", "[]", "{}", "{", r#"{"org.hagency.meet":false}"#] {
        assert!(parse_well_known_meet_config(raw).is_none());
    }
}

#[test]
fn anonymous_matrix_invite_shares_only_the_participant_passcode() {
    let mut info = meeting();
    info.host_user_id = None;
    info.passcode = Some("916623".into());
    info.has_host_passcode = true;
    info.host_passcode = Some("004357".into());
    info.join_url = format!("https://example.org/team/j/{CODE}?pwd={TOKEN}");
    let invite = MatrixMeetingInviteContent::from_meeting(&info).unwrap();
    assert!(invite.host_user_id.is_empty());
    assert_eq!(invite.host_display_name, info.host_display_name);
    assert_eq!(invite.passcode.as_deref(), Some("916623"));
    assert_eq!(
        invite.body,
        "Falcon 产品例会 · 会议号 839-204-518 · 密码 916623"
    );
    assert_eq!(
        invite.join_url,
        format!("https://example.org/team/j/{CODE}")
    );
    assert_eq!(invite.pwd_token, None);
    let raw = serde_json::to_string(&invite).unwrap();
    assert!(!raw.contains("host_passcode"));
    assert!(!raw.contains("004357"));
    assert!(!raw.contains(TOKEN));
    assert!(!raw.contains("?pwd="));
    assert_eq!(
        MatrixMeetingInviteContent::parse(&raw),
        Some(invite.clone())
    );
    let event = json!({"type":MATRIX_MEETING_INVITE_EVENT, "content":invite});
    assert_eq!(
        MatrixMeetingInviteContent::parse(&event.to_string()),
        Some(invite)
    );
}

#[test]
fn legacy_matrix_card_can_omit_host_id_and_participant_passcode() {
    let raw = json!({
        "meeting_id": "meet-1", "meeting_code": CODE, "title": "Sync",
        "host_display_name": "Alice", "has_passcode": true,
        "join_url": format!("https://example.org/j/{CODE}"),
        "body": "Alice · Sync · 839-204-518"
    });
    let invite = MatrixMeetingInviteContent::parse(&raw.to_string()).unwrap();
    assert!(invite.host_user_id.is_empty());
    assert_eq!(invite.passcode, None);
    assert_eq!(invite.body, raw["body"]);
    assert!(serde_json::to_value(invite)
        .unwrap()
        .get("passcode")
        .is_none());
}

#[test]
fn matrix_card_omits_invalid_or_unavailable_participant_passcodes() {
    let mut info = meeting();
    info.has_host_passcode = true;
    info.host_passcode = Some("004357".into());
    for value in [
        None,
        Some(""),
        Some("00123"),
        Some("0012345"),
        Some("12a456"),
        Some("１２３４５６"),
    ] {
        info.passcode = value.map(str::to_owned);
        let card = MatrixMeetingInviteContent::from_meeting(&info).unwrap();
        assert_eq!(card.passcode, None);
        assert_eq!(card.body, "Falcon 产品例会 · 会议号 839-204-518");
        assert_eq!(card.host_user_id, "@alice:example.org");
        assert!(!serde_json::to_string(&card).unwrap().contains("004357"));
    }
}

#[test]
fn matrix_card_parser_trims_valid_digits_and_rejects_malformed_passcodes() {
    let mut card = MatrixMeetingInviteContent::from_meeting(&meeting()).unwrap();
    card.passcode = Some("  001234\n".into());
    let parsed = MatrixMeetingInviteContent::parse(&serde_json::to_string(&card).unwrap()).unwrap();
    assert_eq!(parsed.passcode.as_deref(), Some("001234"));
    for raw in [
        "",
        "  ",
        "12345",
        "1234567",
        "12 3456",
        "１２３４５６",
        "12345a",
    ] {
        card.passcode = Some(raw.into());
        assert!(
            MatrixMeetingInviteContent::parse(&serde_json::to_string(&card).unwrap()).is_none()
        );
    }
}

#[test]
fn participant_invites_never_fall_back_to_host_passcode() {
    let mut info = meeting();
    info.has_host_passcode = true;
    info.host_passcode = Some("004357".into());
    info.join_url = format!("https://example.org/j/{CODE}?host_passcode=004357");
    info.deep_link_url = format!("hagency://meet/{CODE}?passcode=004357");
    for value in [Some("916623"), None, Some("123")] {
        info.passcode = value.map(str::to_owned);
        for locale in [InviteLocale::ZhCn, InviteLocale::EnUs] {
            let text = format_invite_text(&info, locale);
            assert!(!text.contains("004357"));
            assert!(!text.contains("host_passcode"));
            assert_eq!(
                parse_invite_from_text(&text).passcode.as_deref(),
                value.filter(|p| validate_passcode(p))
            );
        }
    }
}

#[test]
fn matrix_invite_rejects_mismatched_links() {
    let mut invite = MatrixMeetingInviteContent::from_meeting(&meeting()).unwrap();
    // Legacy cards can contain both an explicit token and one in the URL.
    invite.pwd_token = Some(TOKEN.into());
    for link in [
        "https://example.org/j/123456782",
        "https://example.org/j/839204518?pwd=wrong",
        "https://call.element.io/j/839204518",
    ] {
        invite.join_url = link.into();
        assert!(
            MatrixMeetingInviteContent::parse(&serde_json::to_string(&invite).unwrap()).is_none()
        );
    }
}

#[test]
fn matrix_state_round_trip_rejects_wrong_event_or_code() {
    let mut state = MatrixMeetingStateContent::from_meeting(&meeting()).unwrap();
    state.participant_user_ids = vec!["@bob:example.org".into()];
    state.duration_secs = Some(42);
    let mut event = json!({"type":MATRIX_MEETING_STATE_EVENT,"content":state});
    assert_eq!(
        MatrixMeetingStateContent::parse(&event.to_string()),
        Some(state)
    );
    event["type"] = json!(MATRIX_MEETING_INVITE_EVENT);
    assert!(MatrixMeetingStateContent::parse(&event.to_string()).is_none());
    event["content"]["meeting_code"] = json!("839204517");
    assert!(MatrixMeetingStateContent::parse(&event["content"].to_string()).is_none());
}

#[test]
fn ignores_labeled_timestamps_and_extracts_the_real_meeting() {
    for label in ["Timestamp:", "ts=", "时间戳：", "Phone:"] {
        let raw = format!("{label} 839204518\nMeeting ID: 123-456-782");
        assert_eq!(
            parse_invite_from_text(&raw).meeting_code.unwrap().digits(),
            "123456782"
        );
    }
}

#[test]
fn conflicting_plain_codes_do_not_share_passcodes() {
    let parsed = parse_invite_from_text("会议号：839-204-518\n会议号：123-456-782 密码：000123");
    assert_eq!(parsed.meeting_code, Some(code()));
    assert_eq!(parsed.passcode, None);
}

#[test]
fn cleartext_local_links_round_trip_in_invites_and_matrix() {
    for host in [
        "localhost",
        "127.0.0.1",
        "[::1]",
        "192.168.2.188",
        "100.111.75.16",
    ] {
        let mut info = meeting();
        let url = format!("http://{host}:8090/j/{CODE}");
        info.join_url = format!("{url}?pwd={TOKEN}");
        let text = format_invite_text(&info, InviteLocale::ZhCn);
        assert!(text.contains(&url), "{host}");
        let parsed = parse_invite_from_text(&text);
        assert_eq!(parsed.join_url.as_ref(), Some(&url));
        assert_eq!(parsed.meeting_code, Some(code()));
        assert_eq!(parsed.pwd_token, None);
        let invite = MatrixMeetingInviteContent::from_meeting(&info).unwrap();
        assert_eq!(invite.join_url, url);
        assert_eq!(
            MatrixMeetingInviteContent::parse(&serde_json::to_string(&invite).unwrap()),
            Some(invite)
        );
    }
}

#[test]
fn discovery_derives_local_ws_at_allowed_range_boundaries() {
    for host in [
        "localhost",
        "127.0.0.1",
        "127.255.255.255",
        "[::1]",
        "10.0.0.0",
        "10.255.255.255",
        "172.16.0.0",
        "172.31.255.255",
        "192.168.0.0",
        "192.168.2.188",
        "192.168.255.255",
        "100.64.0.0",
        "100.111.75.16",
        "100.127.255.255",
    ] {
        let base = format!("http://{host}:8090");
        let raw = json!({WELL_KNOWN_MEET_KEY: {"base_url":base}});
        let config = parse_well_known_meet_config(&raw.to_string()).unwrap();
        assert_eq!(config.api_url, format!("{base}/api/v1"));
        assert_eq!(config.ws_url, format!("ws://{host}:8090/api/v1/ws"));
        assert_eq!(config.join_url_template, format!("{base}/j/{{code}}"));
        let explicit = json!({WELL_KNOWN_MEET_KEY: config});
        assert_eq!(
            parse_well_known_meet_config(&explicit.to_string()),
            Some(config)
        );
    }
}

#[test]
fn https_on_a_private_host_still_uses_wss() {
    let raw = json!({WELL_KNOWN_MEET_KEY: {"base_url":"https://192.168.2.188:8090"}});
    let config = parse_well_known_meet_config(&raw.to_string()).unwrap();
    assert_eq!(config.ws_url, "wss://192.168.2.188:8090/api/v1/ws");
}

#[test]
fn rejects_cleartext_outside_allowed_ranges_and_lookalike_domains() {
    for host in [
        "evil.example.com",
        "localhost.evil.example.com",
        "192.168.2.188.evil.example.com",
        "127.0.0.1@evil.example.com",
        "evil.example.com@127.0.0.1",
        "8.8.8.8",
        "0.0.0.0",
        "[::]",
        "[::ffff:127.0.0.1]",
        "[fd00::1]",
        "172.15.255.255",
        "172.32.0.0",
        "192.169.0.0",
        "100.63.255.255",
        "100.128.0.0",
        "169.254.169.254",
    ] {
        let url = format!("http://{host}:8090/j/{CODE}?pwd={TOKEN}");
        assert_eq!(
            parse_invite_from_text(&url),
            ParsedInviteClipboard::default(),
            "{url}"
        );
        let mut invite = MatrixMeetingInviteContent::from_meeting(&meeting()).unwrap();
        invite.join_url = url;
        assert!(
            MatrixMeetingInviteContent::parse(&serde_json::to_string(&invite).unwrap()).is_none()
        );
        let raw = json!({WELL_KNOWN_MEET_KEY: {"base_url":format!("http://{host}:8090")}});
        assert!(
            parse_well_known_meet_config(&raw.to_string()).is_none(),
            "{host}"
        );
    }
}

#[test]
fn local_base_does_not_authorize_public_cleartext_overrides() {
    for (key, value) in [
        ("api_url", "http://evil.example.com/api/v1"),
        ("ws_url", "ws://evil.example.com/api/v1/ws"),
        ("ws_url", "ws://100.128.0.0:8090/api/v1/ws"),
        ("join_url_template", "http://evil.example.com/j/{code}"),
    ] {
        let mut fields = json!({"base_url":"http://192.168.2.188:8090"});
        fields[key] = json!(value);
        assert!(
            parse_well_known_meet_config(&json!({WELL_KNOWN_MEET_KEY: fields}).to_string())
                .is_none(),
            "{value}"
        );
    }
}

#[test]
fn canonical_and_legacy_deep_links_accept_hyphenated_codes() {
    for scheme in ["hagency", "org.hagency.hagency", "rinx"] {
        for path in [CODE, "839-204-518"] {
            let url = format!("{scheme}://meet/{path}?pwd={TOKEN}");
            let link = parse_meet_deep_link(&url).unwrap();
            assert_eq!(link.meeting_code, code());
            assert_eq!(link.pwd_token.as_deref(), Some(TOKEN));
            let parsed = parse_invite_from_text(&url);
            assert_eq!(parsed.meeting_code, Some(code()));
            assert_eq!(parsed.pwd_token, link.pwd_token);
        }
    }
}

#[test]
fn hyphenated_web_links_preserve_original_url_and_normalize_code() {
    for base in ["https://meet.hagency.org", "http://100.111.75.16:8090"] {
        let url = format!("{base}/j/839-204-518?pwd={TOKEN}");
        let parsed = parse_invite_from_text(&url);
        assert_eq!(parsed.meeting_code, Some(code()));
        assert_eq!(parsed.pwd_token.as_deref(), Some(TOKEN));
        assert_eq!(parsed.join_url.as_ref(), Some(&url));
        let mut info = meeting();
        info.join_url = url.clone();
        let card = MatrixMeetingInviteContent::from_meeting(&info).unwrap();
        assert_eq!(card.join_url, format!("{base}/j/839-204-518"));
        assert_eq!(card.meeting_code, CODE);
    }
}

#[test]
fn url_paths_reject_spaces_bad_grouping_and_wrong_checksum() {
    for path in [
        "839 204 518",
        "839%20204%20518",
        "839-204 518",
        "83-9204-518",
        "839-204-517",
    ] {
        assert!(parse_meet_deep_link(&format!("rinx://meet/{path}")).is_none());
        assert!(
            crate::links::parse_web_link(&format!("https://meet.hagency.org/j/{path}")).is_none()
        );
    }
    assert!(parse_meet_deep_link("other://meet/839-204-518").is_none());
}

#[test]
fn elapsed_time_includes_before_join_and_corrects_clock_skew() {
    // The meeting was 65.5 seconds old on receipt. Either clock may be ahead.
    for receipt in [10_000, 200_000] {
        assert_eq!(
            compute_meeting_elapsed_secs(Some(34_500), Some(100_000), receipt, receipt),
            65
        );
        assert_eq!(
            compute_meeting_elapsed_secs(Some(34_500), Some(100_000), receipt, receipt + 2_500),
            68
        );
    }
}

#[test]
fn elapsed_time_handles_missing_or_future_timestamps() {
    assert_eq!(
        compute_meeting_elapsed_secs(Some(1_000), None, 20_000, 21_999),
        20
    );
    assert_eq!(
        compute_meeting_elapsed_secs(None, Some(500_000), 20_000, 21_999),
        1
    );
    assert_eq!(compute_meeting_elapsed_secs(None, None, 20_000, 19_999), 0);
    assert_eq!(
        compute_meeting_elapsed_secs(Some(8_000), Some(1_000), 30_000, 30_100),
        0
    );
}

#[test]
fn elapsed_time_does_not_overflow_at_timestamp_limits() {
    assert_eq!(
        compute_meeting_elapsed_secs(Some(0), Some(i64::MAX), i64::MIN, i64::MIN),
        i64::MAX as u64 / 1000
    );
    assert_eq!(
        compute_meeting_elapsed_secs(Some(i64::MAX), Some(i64::MIN), i64::MAX, 0),
        0
    );
    assert_eq!(
        compute_meeting_elapsed_secs(None, None, i64::MIN, i64::MAX),
        i64::MAX as u64 / 1000
    );
}

#[test]
fn legacy_meeting_snapshots_default_new_fields_and_round_trip_updates() {
    let mut info = meeting();
    assert_eq!(info.live_started_at_ms, None);
    assert_eq!(info.server_now_ms, None);
    assert!(!info.recording_active);
    assert_eq!(info.recording_by_name, None);
    let legacy = serde_json::to_value(&info).unwrap();
    for field in ["live_started_at_ms", "server_now_ms", "recording_by_name"] {
        assert!(legacy.get(field).is_none());
    }
    assert_eq!(legacy["recording_active"], false);
    info.live_started_at_ms = Some(500);
    info.server_now_ms = Some(42_999);
    info.recording_active = true;
    info.recording_by_name = Some("Alice".into());
    let value = serde_json::to_value(&info).unwrap();
    assert_eq!(value["live_started_at_ms"], 500);
    assert_eq!(value["server_now_ms"], 42_999);
    assert_eq!(value["recording_active"], true);
    assert_eq!(value["recording_by_name"], "Alice");
    assert_eq!(serde_json::from_value::<MeetingInfo>(value).unwrap(), info);
}

#[test]
fn screen_share_and_recording_client_wire_contract() {
    for (message, wire) in [
        (
            ClientSignalMsg::RequestScreenShare,
            json!({"type":"request_screen_share"}),
        ),
        (
            ClientSignalMsg::RespondScreenShareRequest {
                request_id: "r1".into(),
                approved: false,
            },
            json!({"type":"respond_screen_share_request","request_id":"r1","approved":false}),
        ),
        (
            ClientSignalMsg::SetRecordingState { recording: true },
            json!({"type":"set_recording_state","recording":true}),
        ),
    ] {
        assert_eq!(serde_json::to_value(&message).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<ClientSignalMsg>(wire).unwrap(),
            message
        );
    }
}

#[test]
fn screen_share_and_recording_server_wire_contract() {
    for (message, wire) in [
        (
            ServerSignalMsg::ScreenShareRequested {
                request_id: "r1".into(),
                requester_peer_id: "p1".into(),
                requester_name: "李".into(),
            },
            json!({"type":"screen_share_requested","request_id":"r1","requester_peer_id":"p1","requester_name":"李"}),
        ),
        (
            ServerSignalMsg::ScreenShareRequestResult {
                request_id: "r1".into(),
                approved: false,
                reason: Some("declined".into()),
            },
            json!({"type":"screen_share_request_result","request_id":"r1","approved":false,"reason":"declined"}),
        ),
        (
            ServerSignalMsg::ScreenShareRequestResult {
                request_id: "r2".into(),
                approved: true,
                reason: None,
            },
            json!({"type":"screen_share_request_result","request_id":"r2","approved":true}),
        ),
        (
            ServerSignalMsg::RecordingStateChanged {
                recording_active: true,
                by_peer_id: Some("p1".into()),
                by_name: Some("李".into()),
            },
            json!({"type":"recording_state_changed","recording_active":true,"by_peer_id":"p1","by_name":"李"}),
        ),
        (
            ServerSignalMsg::RecordingStateChanged {
                recording_active: false,
                by_peer_id: None,
                by_name: None,
            },
            json!({"type":"recording_state_changed","recording_active":false}),
        ),
    ] {
        assert_eq!(serde_json::to_value(&message).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<ServerSignalMsg>(wire).unwrap(),
            message
        );
    }
}

#[test]
fn host_passcode_is_optional_and_distinct_from_participant_passcode() {
    let mut request: CreateMeetingRequest =
        serde_json::from_value(json!({"title":"Sync"})).unwrap();
    assert_eq!(request.host_passcode, None);
    assert!(serde_json::to_value(&request)
        .unwrap()
        .get("host_passcode")
        .is_none());
    request.passcode = Some("916623".into());
    request.host_passcode = Some("004357".into());
    let wire = serde_json::to_value(&request).unwrap();
    assert_eq!(wire["host_passcode"], "004357");
    assert_eq!(wire["passcode"], "916623");
    assert_eq!(
        serde_json::from_value::<CreateMeetingRequest>(wire).unwrap(),
        request
    );

    let mut info = meeting();
    assert!(!info.has_host_passcode);
    assert_eq!(info.host_passcode, None);
    info.has_host_passcode = true;
    let public = serde_json::to_value(&info).unwrap();
    assert_eq!(public["has_host_passcode"], true);
    assert!(public.get("host_passcode").is_none());
    info.host_passcode = request.host_passcode;
    let private = serde_json::to_value(&info).unwrap();
    assert_eq!(private["host_passcode"], "004357");
    assert_eq!(
        serde_json::from_value::<MeetingInfo>(private).unwrap(),
        info
    );
}

#[test]
fn host_control_permission_targets_one_peer() {
    for allowed in [true, false] {
        let command = HostControlCommand::SetPeerUnmuteAllowed {
            peer_id: "p1".into(),
            allow_self_unmute: allowed,
        };
        let wire =
            json!({"action":"set_peer_unmute_allowed","peer_id":"p1","allow_self_unmute":allowed});
        assert_eq!(serde_json::to_value(&command).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<HostControlCommand>(wire.clone()).unwrap(),
            command
        );
        let message = ClientSignalMsg::HostControl { command };
        let envelope = json!({"type":"host_control","command":wire});
        assert_eq!(serde_json::to_value(&message).unwrap(), envelope);
        assert_eq!(
            serde_json::from_value::<ClientSignalMsg>(envelope).unwrap(),
            message
        );
    }
}

#[test]
fn guest_join_accepts_a_resume_ticket_without_a_passcode() {
    let legacy = json!({"display_name":"Alice"});
    let mut request: GuestJoinRequest = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(request.resume_ticket, None);
    assert_eq!(serde_json::to_value(&request).unwrap(), legacy);

    request.resume_ticket = Some("session.signature".into());
    let wire = json!({"display_name":"Alice","resume_ticket":"session.signature"});
    assert_eq!(serde_json::to_value(&request).unwrap(), wire);
    assert_eq!(
        serde_json::from_value::<JoinGuestRequest>(wire).unwrap(),
        request
    );
}

#[test]
fn personal_agents_strip_controls_and_keep_first_spelling_in_order() {
    let raw = [
        "\0 \t\n",
        "\u{2003}Al\rice \0",
        "ALICE",
        "  会议 助手  ",
        "Écho",
        "écho",
        "Bob",
    ];
    assert_eq!(
        sanitize_personal_agents(&raw.map(str::to_owned)),
        ["Alice", "会议 助手", "Écho", "Bob"]
    );
    assert!(sanitize_personal_agents(&[]).is_empty());
}

#[test]
fn personal_agents_truncate_by_character_before_deduplication() {
    let prefix = "助".repeat(32);
    let raw = [
        format!("  {prefix}甲"),
        format!("{prefix}乙"),
        format!("{} suffix", "a".repeat(31)),
    ];
    assert_eq!(sanitize_personal_agents(&raw), [prefix, "a".repeat(31)]);
}

#[test]
fn personal_agent_limit_counts_only_distinct_nonempty_names() {
    let mut raw = vec![String::new(), "A".into(), "a".into()];
    raw.extend((1..=10).map(|i| i.to_string()));
    assert_eq!(
        sanitize_personal_agents(&raw),
        ["A", "1", "2", "3", "4", "5", "6", "7"]
    );
}

#[test]
fn participant_summary_defaults_and_round_trips_personal_agents() {
    let mut peer: ParticipantSummary = serde_json::from_value(json!({
        "peer_id":"p1","display_name":"Alice","role":"guest",
        "audio_muted":true,"video_muted":false,"screen_sharing":false,
        "hand_raised":false,"speaking_level":0.0
    }))
    .unwrap();
    assert_eq!(peer.personal_agent_count, 0);
    assert!(peer.personal_agents.is_empty());
    let empty = serde_json::to_value(&peer).unwrap();
    assert_eq!(empty["personal_agent_count"], 0);
    assert!(empty.get("personal_agents").is_none());

    peer.personal_agent_count = 1;
    peer.personal_agents = vec!["Notes".into()];
    let wire = serde_json::to_value(&peer).unwrap();
    assert_eq!(wire["personal_agent_count"], 1);
    assert_eq!(wire["personal_agents"], json!(["Notes"]));
    assert_eq!(
        serde_json::from_value::<ParticipantSummary>(wire).unwrap(),
        peer
    );
}

#[test]
fn personal_agent_signals_round_trip_roster_updates_and_clears() {
    for agents in [vec!["Notes".to_owned(), "助手".to_owned()], vec![]] {
        let update = ClientSignalMsg::UpdatePersonalAgents {
            agents: agents.clone(),
        };
        let wire = json!({"type":"update_personal_agents","agents":agents});
        assert_eq!(serde_json::to_value(&update).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<ClientSignalMsg>(wire).unwrap(),
            update
        );

        let broadcast = ServerSignalMsg::PeerAgentsUpdated {
            peer_id: "p1".into(),
            personal_agent_count: agents.len() as u8,
            personal_agents: agents.clone(),
        };
        let wire = json!({
            "type":"peer_agents_updated","peer_id":"p1",
            "personal_agent_count":agents.len(),"personal_agents":agents
        });
        assert_eq!(serde_json::to_value(&broadcast).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<ServerSignalMsg>(wire).unwrap(),
            broadcast
        );
    }
}

#[test]
fn participant_summary_defaults_to_self_unmute_allowed_even_when_muted() {
    let wire = json!({
        "peer_id":"p1","display_name":"Alice","role":"guest",
        "audio_muted":true,"video_muted":false,"screen_sharing":false,
        "hand_raised":false,"speaking_level":0.0
    });
    let mut peer: ParticipantSummary = serde_json::from_value(wire).unwrap();
    assert!(peer.audio_muted);
    assert!(!peer.unmute_blocked);
    peer.unmute_blocked = true;
    let updated = serde_json::to_value(&peer).unwrap();
    assert_eq!(updated["unmute_blocked"], true);
    assert_eq!(
        serde_json::from_value::<ParticipantSummary>(updated).unwrap(),
        peer
    );
}

#[test]
fn media_updates_default_and_round_trip_unmute_block() {
    let mut wire = json!({
        "type":"peer_media_updated","peer_id":"p1","audio_muted":true,
        "video_muted":false,"screen_sharing":false,"hand_raised":false,"speaking_level":0.0
    });
    let legacy = serde_json::from_value::<ServerSignalMsg>(wire.clone()).unwrap();
    assert!(matches!(
        legacy,
        ServerSignalMsg::PeerMediaUpdated {
            unmute_blocked: false,
            ..
        }
    ));
    for blocked in [true, false] {
        wire["unmute_blocked"] = json!(blocked);
        let message = serde_json::from_value::<ServerSignalMsg>(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(message).unwrap(), wire);
    }
}

#[test]
fn claim_host_preserves_leading_zeroes_and_requires_a_credential() {
    let message = ClientSignalMsg::ClaimHost {
        host_passcode: "004357".into(),
    };
    let wire = json!({"type":"claim_host","host_passcode":"004357"});
    assert_eq!(serde_json::to_value(&message).unwrap(), wire);
    assert_eq!(
        serde_json::from_value::<ClientSignalMsg>(wire).unwrap(),
        message
    );
    assert!(serde_json::from_value::<ClientSignalMsg>(
        json!({"type":"claim_host","passcode":"916623"})
    )
    .is_err());
}

#[test]
fn role_changes_and_private_host_claim_results_have_separate_wire_shapes() {
    for (message, wire) in [
        (
            ServerSignalMsg::PeerRoleUpdated {
                peer_id: "p1".into(),
                role: ParticipantRole::Host,
            },
            json!({"type":"peer_role_updated","peer_id":"p1","role":"host"}),
        ),
        (
            ServerSignalMsg::PeerRoleUpdated {
                peer_id: "p2".into(),
                role: ParticipantRole::CoHost,
            },
            json!({"type":"peer_role_updated","peer_id":"p2","role":"co_host"}),
        ),
        (
            ServerSignalMsg::HostClaimResult {
                approved: true,
                host_passcode: Some("004357".into()),
                reason: None,
            },
            json!({"type":"host_claim_result","approved":true,"host_passcode":"004357"}),
        ),
        (
            ServerSignalMsg::HostClaimResult {
                approved: false,
                host_passcode: None,
                reason: Some("denied".into()),
            },
            json!({"type":"host_claim_result","approved":false,"reason":"denied"}),
        ),
        (
            ServerSignalMsg::HostClaimResult {
                approved: false,
                host_passcode: None,
                reason: None,
            },
            json!({"type":"host_claim_result","approved":false}),
        ),
    ] {
        assert_eq!(serde_json::to_value(&message).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<ServerSignalMsg>(wire).unwrap(),
            message
        );
    }
}
