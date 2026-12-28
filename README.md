# Hagency Meeting (`hagency-meeting`)

100% Pure-Rust cross-platform video conferencing, WebRTC SFU server, WebGL2 Makepad Wasm Web client, and 6-platform native Makepad client stack (`macOS`, `Windows`, `Linux`, `iOS`, `Android`, `OpenHarmony / HarmonyOS NEXT`).

[GitHub repository](https://github.com/tyreseluo/hagency-meeting) · [Deployment guide](deploy/README.md)

## Workspace Crates

- **`crates/hagency-meet-proto`**: Shared protocol contract — 9-digit meeting codes (`100-000-000`..`899-999-999`, Luhn check digit) + `9XX-XXX-XXX` Personal Meeting ID (PMI), 6-digit numeric passcode & `?pwd=` HMAC link signature, default password-direct guest join policy, REST & WebSocket signaling DTOs, bilingual clipboard invite generator/parser, and Matrix `org.hagency.meeting.{invite,state}` event types.
- **`crates/hagency-meet-sfu`**: Pure-Rust `str0m` Sans-I/O WebRTC SFU media router, Single-Port UDP Mux (`7882/udp`), ICE-TCP fallback (`7881/tcp`), built-in lightweight STUN/TURN (`3478/udp`), Simulcast/Dynacast layer forwarding, PLI/NACK handling, and per-speaker audio track taps for AI meeting minutes.
- **`crates/hagency-meet-wasm`**: Pure Makepad WebGL2 Wasm meeting application (`meeting.hagency.org/j/{code}`), sharing the exact `hagency-meet-ui` widgets with native clients and binding zero-copy external WebRTC GPU textures.
- **`crates/hagency-meet-web`**: Thin browser WebGL2/WebRTC host bridge (`MeetWasmWebGL`, synchronous media gesture activation, streaming Wasm loader, and regional RTT edge routing).
- **`crates/hagency-meet-server`**: Co-located single-binary pure-Rust meeting server (`tokio` + `axum` + `rusqlite` WAL + `hagency-meet-sfu`), precompressed `/wasm/*` asset delivery, Matrix OpenID identity verification, MatrixRTC `/matrix-rtc/sfu/get` compatibility, and `hagency-mini` / Linux deployment manifests (`deploy/`).
- **`crates/hagency-rtc`**: Pure-Rust client WebRTC session (`str0m` with pure-Rust crypto for universal 6-platform compilation), RFC 6184 H.264 RTP packetizer/depacketizer, lock-free adaptive jitter buffer / PLC / resampler, pure-Rust wideband G.722 & G.711 codecs + OS native Opus, `PlatformMediaBackend` trait, and desktop backends (`macOS`, `Windows`, `Linux`).
- **`crates/hagency-rtc-mobile`**: Mobile & HarmonyOS hardware media backends (`iOS` VideoToolbox/ReplayKit/AVAudioSession, `Android` AMediaCodec/Camera2/MediaProjection/AAudio, `OpenHarmony` OH_AVCodec/OH_Camera/OH_AVScreenCapture/OHAudio + NAPI bridge, and `webpki-root-certs` TLS helper).
- **`crates/hagency-meet-ui`**: Adaptive 6-platform Makepad native UI widget kit (Desktop dual-column `MeetingHub` & `1120x720` `SecondaryWindow` + `320x200` desktop floating PiP; Mobile/HarmonyOS full-screen stage + draggable edge-snapping `InAppPiPOverlay`; foldable/tablet responsive stage; dynamic `MeetingCard`).
