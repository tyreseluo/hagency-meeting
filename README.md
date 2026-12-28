# HAgency Meeting (`hagency-meeting`)

**English** | [简体中文](README.zh-CN.md) · [HVox Media & Voice Engine](https://github.com/tyreseluo/hvox) · [Deployment Guide](deploy/README.md)

Pure-Rust cross-platform video conferencing, multi-region cascaded WebRTC SFU server, Makepad WebGL2 Wasm Web client (`https://meeting.hagency.org`), and 6-platform native Makepad client stack (`macOS`, `Windows`, `Linux`, `iOS`, `Android`, `OpenHarmony / HarmonyOS NEXT`) — powered by **[HVox](https://github.com/tyreseluo/hvox)** (`hvox-proto`, `hvox-core`, `hvox-transport`, `hvox-agent`, `hvox-client`).

---

## Media & Voice Engine Foundation ([HVox](https://github.com/tyreseluo/hvox))

`hagency-meeting` builds its real-time packet routing, weak-network resilience, and AI voice companion runtime directly on the **[HVox](https://github.com/tyreseluo/hvox)** crate suite:

- **`hvox-core` + `hvox-transport`** (in `hagency-meet-sfu`): Zero-allocation generational packet router (`DenseSlab` + contiguous `ForwardEdge` slices), room-sharded single-port UDP mux (`7882/udp`), passive ICE-TCP (`7881/tcp`), embedded STUN/TURN (`3478/udp`), provisional DTLS first-flight stash, transactional edge GOP ring cache, explicit RFC 2198 Opus RED, cryptographic `Public | Whisper | EarPiece` voice-plane isolation, and independent public `ScreenAudio` forwarding.
- **`hvox-client`** (in `hagency-rtc`): 32-slot zero-allocation circular `JitterBuffer`, adaptive RFC 2198 Opus RED uplink, two-phase HMAC-authorized `WhisperUplinkController` (`150 ms` / `7,200 samples @ 48 kHz` capture-clock tail guard), and RFC 6184 H.264 RTP reassembly.
- **`hvox-agent`** (in `hagency-meet-agent`): In-process wait-free 128-byte-aligned atomic SPSC `AudioBus`, scoped `300 ms` `PreRollRing`, media-PTS VAD + `TurnDetector`, O(1) standby-queue swap Barge-In (`125 ns`), `20 ms` absolute-clock `PacedAudioInjector`, and SHA-256 `ActionGate` human-in-the-loop task approval.

---

## Workspace Crates

- **`crates/hagency-meet-proto`**: Shared protocol contract — 9-digit meeting codes (`100-000-000`..`899-999-999`, Luhn check digit) + `9XX-XXX-XXX` Personal Meeting ID (PMI), 6-digit numeric passcode & `?pwd=` HMAC link signature, default password-direct guest join policy, regional edge directory (`/api/v1/regions`), REST & WebSocket signaling DTOs, bilingual clipboard invite generator/parser, and Matrix `org.hagency.meeting.{invite,state,task}` event types.
- **`crates/hagency-meet-sfu`**: **HVox**-powered WebRTC SFU engine (`hvox-core` + `hvox-transport` + `hvox-proto`), room-sharded UDP Mux (`7882/udp`), ICE-TCP fallback (`7881/tcp`), built-in STUN/TURN (`3478/udp`), Simulcast/Dynacast layer selection, edge GOP caching & PLI/FIR bridging, loop-free inter-region SFU media cascading (Opus mic + independent Opus screen audio + H.264 camera/slides), and scoped audio taps.
- **`crates/hagency-meet-server`**: Co-located single-binary pure-Rust meeting server (`tokio` + `axum` + `rusqlite` WAL + `hagency-meet-sfu`), authenticated multi-region WebSocket control & SFU media cascade mesh (`Chengdu ⇄ US-West`), precompressed Brotli/Gzip `/wasm/*` asset delivery, Matrix OpenID identity verification, MatrixRTC `/matrix-rtc/sfu/get` compatibility, and macOS / Linux deployment manifests (`deploy/`).
- **`crates/hagency-meet-ui`**: Adaptive 6-platform + WebGL2 Makepad UI widget kit (`script_mod!` DSL) — desktop dual-column `MeetingHubView`, `PreJoinLobbyView`, `MeetingStageView` with private `Whisper` HUD & AI advisor drawer, mobile compact portrait/landscape stage with 90° portrait-lock fullscreen presentation mode and aspect-clamped pinch-to-zoom, and draggable `InAppPiPOverlay`.
- **`crates/hagency-meet-wasm`**: Pure Makepad WebGL2 Wasm meeting application (`https://meeting.hagency.org/j/{code}`), sharing the exact `hagency-meet-ui` widgets with native clients and binding zero-copy external WebRTC GPU video textures.
- **`crates/hagency-meet-web`**: Browser WebGL2/WebRTC host bridge (`MeetWasmWebGL` + `MeetTransport`), concurrent regional RTT edge probing & failover, parallel `.wasm` + subsetted CJK font streaming preload, independent screen-share system/tab audio transceiver, synchronous user-gesture media activation, and mobile viewport touch-zoom lock.
- **`crates/hagency-rtc`**: **HVox**-powered cross-platform client WebRTC session (`hvox-client` + `hvox-proto`), automatic `/api/v1/regions` RTT edge discovery, adaptive jitter buffer / Opus RED / PLC / `150 ms` tail-gated private Whisper uplink, H.264 RTP packetizer & reassembler, independent screen-share audio mixing, pure-Rust G.722/G.711 + native Opus, and desktop hardware media backends (`macOS`, `Windows`, `Linux`).
- **`crates/hagency-rtc-mobile`**: Mobile & HarmonyOS hardware media backends (`iOS` VideoToolbox/ReplayKit/AVAudioSession, `Android` AMediaCodec/Camera2/MediaProjection/AAudio, `OpenHarmony` OH_AVCodec/OH_Camera/OH_AVScreenCapture/OHAudio + NAPI bridge, and `webpki-root-certs` TLS helper).
- **`crates/hagency-meet-agent`**: Quiet meeting observer, private `EarPiece` / on-demand meeting advisor, **HVox** (`hvox-agent` + `hvox-proto`) zero-copy full-duplex voice companion runtime, and cryptographic `ActionGate` human-approved task routing to Matrix & webhooks.
