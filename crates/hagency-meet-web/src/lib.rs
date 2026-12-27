//! Embedded `<64 KB` (65,536 bytes) zero-framework responsive Web guest frontend for `meeting.hagency.org`.
//! Edit the assets in `src/`, then run `sh bundle.sh` in this crate to refresh `assets/`.
//! Building and serving a checkout requires no JavaScript tooling.

#![forbid(unsafe_code)]

pub const INDEX_HTML: &str = include_str!("../assets/index.html");
pub const STYLES_CSS: &str = include_str!("../assets/styles.css");
pub const APP_JS: &str = include_str!("../assets/app.js");

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::HashSet, io::ErrorKind, process::Command};

    #[test]
    fn embedded_bundle_fits_without_compression() {
        let bytes = INDEX_HTML.len() + STYLES_CSS.len() + APP_JS.len();
        assert!(bytes < 65_536, "guest assets total {bytes} bytes");
    }

    #[test]
    fn regional_discovery_and_public_invitations_are_bundled() {
        for js in [include_str!("app.js"), APP_JS] {
            for marker in [
                "/api/v1/regions",
                "/healthz",
                "api_base_url",
                "canonical_base_url",
                "no-store",
                "AbortController",
                "/api/v1/ws",
                "join_url",
            ] {
                assert!(js.contains(marker), "missing {marker}");
            }
        }
    }

    #[test]
    fn guest_routes_and_signals() {
        for marker in [
            "/api/v1/meetings/",
            "preview",
            "join-guest",
            "guest-join",
            "resume_ticket",
            "sessionStorage",
            "update_personal_agents",
            "peer_agents_updated",
            "SpeechRecognition",
            "autoGainControl",
            "noiseSuppression",
            "echoCancellation",
            "live_started_at_ms",
            "server_now_ms",
            "request_screen_share",
            "screen_share_requested",
            "respond_screen_share_request",
            "screen_share_request_result",
            "set_recording_state",
            "recording_state_changed",
            "MediaRecorder",
            "createMediaStreamDestination",
            "simscreen",
            "hagency://meet/",
            "waiting_room_decision",
            "wait_ticket",
            "session_ticket",
            "welcome",
            "sdp_offer",
            "sdp_answer",
            "ice_candidate",
            "update_media_state",
            "peer_joined",
            "peer_left",
            "peer_media_updated",
            "chat_message",
            "chat_broadcast",
            "raise_hand",
            "host_control_applied",
            "meeting_ended",
            "RTCPeerConnection",
            "getDisplayMedia",
            "captureStream",
            "getStats",
            "netPill",
            "netPop",
            "jitterBufferTarget",
            "playoutDelayHint",
            "balanced",
            "640,10",
            "simcam",
            "-screen",
            "a=content:slides",
            "host_control",
            "waiting_guest_arrived",
            "admit_waiting",
            "reject_waiting",
            "admit_all_waiting",
            "claim_host",
            "host_claim_result",
            "host_passcode",
            "peer_role_updated",
            "set_peer_unmute_allowed",
            "unmute_blocked",
            "set_co_host",
            "mute_all",
            "mute_peer",
            "request_unmute",
            "kick_peer",
            "set_locked",
            "set_guest_screen_share",
            "end_meeting_for_all",
            "facingMode",
        ] {
            assert!(APP_JS.contains(marker), "missing {marker}");
        }
        assert!(include_str!("app.js").contains("animation(1280,15,paintMeeting)"));
        assert!(!APP_JS.contains("pwd_token"));
        for marker in [
            "/assets/styles.css",
            "/assets/app.js",
            "viewport-fit=cover",
            " playsinline",
            " webkit-playsinline",
        ] {
            assert!(INDEX_HTML.contains(marker), "missing {marker}");
        }
        for edge in ["top", "bottom", "left", "right"] {
            assert!(STYLES_CSS.contains(&format!("env(safe-area-inset-{edge})")));
        }
    }

    #[test]
    fn balanced_markup_and_unique_control_ids() {
        let mut stack = vec![];
        let mut ids = HashSet::new();
        for fragment in INDEX_HTML.split('<').skip(1) {
            let (tag, _) = fragment.split_once('>').expect("unclosed HTML tag");
            let name = tag.split_whitespace().next().unwrap();
            if let Some(close) = name.strip_prefix('/') {
                assert_eq!(stack.pop(), Some(close), "mismatched closing tag {tag}");
            } else if !matches!(name, "!doctype" | "meta" | "link" | "input") && !tag.ends_with('/')
            {
                stack.push(name);
            }
            if let Some((_, attr)) = tag.split_once(" id=") {
                let id = attr.split_whitespace().next().unwrap().trim_matches('"');
                assert!(ids.insert(id), "duplicate id {id}");
            }
        }
        assert!(stack.is_empty(), "unclosed tags {stack:?}");
        // Minification changes the helper name and quote style, so inspect its source.
        for fragment in include_str!("app.js").split("$('").skip(1) {
            let (id, _) = fragment.split_once('\'').unwrap();
            assert!(ids.contains(id), "missing HTML control {id}");
        }
        let mut depth = 0;
        for c in STYLES_CSS.chars() {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => continue,
            }
            assert!(depth >= 0, "unexpected closing CSS brace");
        }
        assert_eq!(depth, 0, "unclosed CSS block");
    }

    #[test]
    fn guests_have_no_synthetic_agents_or_debug_controls() {
        let source = include_str!("app.js");
        for id in ["whisper", "agents", "private", "demo"] {
            assert!(INDEX_HTML.contains(&format!("id={id} hidden")), "{id}");
        }
        for code in [source, APP_JS] {
            assert!(code.contains("HAGENCY_PERSONAL_AGENTS"));
            for name in ["Claude", "WorkBuddy", "Muse", "Grok Bot"] {
                assert!(!code.contains(name), "unexpected default agent {name}");
            }
        }
        assert!(source.contains("if (!availableAgents.size) return;"));
        assert!(source.contains("!flag('demo') && !flag('sim')"));
        assert!(source.contains("agentBadge(p,el('b'))"));
    }

    #[test]
    fn smooth_screen_sharing_and_video_negotiation() {
        let source = include_str!("app.js");
        for marker in [
            "cap=ideal=>({ideal,max:ideal})",
            "frameRate:cap(60)",
            "width:cap(2560)",
            "height:{ideal:1440,max:1600}",
            "12_000_000",
            "6_000_000",
            "2_200_000",
            "2_000_000",
            "scaleResolutionDownBy",
            "adaptScreen(",
            "degradationPreference='balanced'",
            "track.onended = () => stop(k)",
            "framesPerSecond",
            "part=preferVideoSdp(part)",
        ] {
            assert!(source.contains(marker), "missing {marker}");
        }
        assert!(!APP_JS.contains("maintain-resolution"));
        assert!(!APP_JS.contains("contentHint"));
        assert!(STYLES_CSS.contains("object-fit:contain"));
    }

    #[test]
    fn javascript_syntax_when_node_is_available() {
        node(&["--check", "assets/app.js"]);
    }

    #[test]
    fn h264_and_retransmission_order_when_node_is_available() {
        node(&["tests/codecs.cjs"]);
    }

    fn node(args: &[&str]) {
        let output = Command::new("node")
            .args(args)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output();
        match output {
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => panic!("cannot start Node: {e}"),
            Ok(out) => assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            ),
        }
    }
}
