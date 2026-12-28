//! Exercise the vendored parser paths used by str0m's SDP parser.
#![cfg(not(target_arch = "wasm32"))]
use combine::{parser::char::char, stream::RangeStreamOnce, Parser};

#[test]
fn sequence_reports_committed_failure_at_mismatch() {
    let mut parser = (char('v'), char('='), char('0'));
    assert_eq!(parser.parse("v=0\r\n").unwrap(), (('v', '=', '0'), "\r\n"));
    let mut input = "v=1\r\n";
    assert!(matches!(
        parser.parse_stream(&mut input),
        combine::ParseResult::CommitErr(_)
    ));
    // The committed error consumes the unexpected token for its diagnostic.
    assert_eq!(input, "\r\n");
}

#[test]
fn streams_keep_the_first_nonmatching_token() {
    let mut line = "会议室\r\n";
    assert_eq!(line.uncons_while(|c| c != '\r').unwrap(), "会议室");
    assert_eq!(line, "\r\n");
    let mut text = "会";
    assert!(text.uncons_range(1).is_err());
    assert_eq!(text, "会");

    let mut bytes = b"123456789:track".as_slice();
    assert_eq!(
        bytes.uncons_while(|b| b.is_ascii_digit()).unwrap(),
        b"123456789"
    );
    assert_eq!(bytes, b":track");
    let mut refs = combine::stream::SliceStream(b"123456789:track");
    assert_eq!(
        refs.uncons_while(|b| b.is_ascii_digit()).unwrap(),
        b"123456789"
    );
    assert_eq!(refs.0, b":track");
}
