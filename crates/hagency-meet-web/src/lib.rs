//! Makepad WebGL2 and WebRTC browser host bridge (`host/`) packaged alongside
//! `hagency-meet-wasm` by `scripts/build-wasm-web.sh`.

#![forbid(unsafe_code)]

pub const MEET_WASM_HOST_JS: &str = include_str!("../host/meet_wasm_host.js");
pub const RTC_TRANSPORT_JS: &str = include_str!("../host/rtc_transport.js");

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn legacy_dom_frontend_is_removed() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        for removed in [
            "assets",
            "bundle.sh",
            "bundle.cjs",
            "src/app.js",
            "src/index.html",
            "src/styles.css",
        ] {
            assert!(
                !root.join(removed).exists(),
                "legacy DOM web artifact must not exist: {removed}"
            );
        }
    }

    #[test]
    fn wasm_host_and_transport_contracts_are_present() {
        assert!(!MEET_WASM_HOST_JS.contains("eval("));
        assert!(!MEET_WASM_HOST_JS.contains("new Function"));
        for marker in [
            "export class MeetWasmWebGL",
            "remove_canvas_loader",
            "static async boot",
            "FromWasmMeetCommand",
            "ToWasmMeetEvent",
        ] {
            assert!(
                MEET_WASM_HOST_JS.contains(marker),
                "missing host marker: {marker}"
            );
        }
        for marker in [
            "/api/v1/regions",
            "/healthz",
            "/api/v1/ws",
            "join-guest",
            "resume_ticket",
        ] {
            assert!(
                RTC_TRANSPORT_JS.contains(marker),
                "missing transport marker: {marker}"
            );
        }
    }
}
