# hagency-rtc

## Client lifecycle

1. Create a shared `MeetApiClient::from_env()` on a Tokio runtime. It uses `https://meet.hagency.org` unless `HAGENCY_MEET_URL` is set. `MeetApiClient::new("http://192.168.2.188:8090")` is also supported for a trusted LAN. HTTP and WS are plaintext. Use HTTPS and WSS for real credentials.
2. Call `join_as_guest` or `join_as_matrix_user` with a meeting code and the corresponding protocol request. Pass the result, a fresh `Arc<media::MediaBridge>`, and an optional Opus factory to `RtcSessionController::start`. The controller handles waiting-room admission and reconnects with the assigned session ticket.
3. Drain `pop_event()`, `pop_signal()` and `pop_frame()` regularly on the UI thread. All three queues are bounded and discard oldest entries on overflow. The connected event indicates room admission. ICE and DTLS follow asynchronously. Use `send(ClientSignalMsg::UpdateMediaState { ... })` to announce changes and enable the corresponding local capture gate. Use `send` for chat, subscriptions and moderation.
4. Stop capture and drop the controller to end the session. Create a new bridge for each room to isolate queued media.

## Platform integration

Desktop hosts can provide `desktop::DesktopDeviceHost` to enumerate devices, select sources and control OS capture. Event-driven hosts can instead push enumeration snapshots with `update_devices` and observe `capture_state`. The host owns permission prompts, device handles, echo processing and callbacks. Desktop capture starts disabled. Pass tightly packed NV12 to `push_local_nv12_frame` and `push_screen_nv12_frame`. Pass mono 48 kHz PCM to `push_mic_pcm_f32` and mix into an initialized playback buffer with `mix_playback_pcm_f32`.

Use `media::HardwareVideoCodec` for encoder and decoder hooks. Dispatch expensive work off the session thread. An asynchronous implementation can return `None` and post results with `push_encoded` and `push_decoded`. Without a codec, `capture` provides raw local preview and `pop_encoded` supplies remote Annex-B to a host-managed decoder. Check `take_keyframe_request` before submitting frames to a host-managed encoder. For headless tests install `synthetic::PatternCodec` and call `bridge.capture(synthetic::pattern(pts_us))`. This codec handles only its own 64×48 I_PCM format.

WebRTC uses bundled host candidates on the WebSocket route, UDP and active ICE-TCP. The SFU must advertise reachable addresses. Client-side TURN allocation and STUN server-reflexive gathering are not implemented. Each SSRC has its own reorder buffer and codec state. Audio uses 20 ms packets with 48 kHz Opus when supplied by the host, 16 kHz G.722 via nanoaudio-g722, or G.711. The audio callbacks, resampling, jitter buffer and built-in codecs use fixed storage after initialization. The network stack allocates RTP packets. Native Opus is required for streams sent exclusively as Opus.

## Makepad JIT builds

On OpenHarmony, TLS and WebRTC use the pure Rust rind providers. Other targets use AWS-LC through rustls and str0m, with native compilation enabled by Makepad's `--allow-c`. Both configurations use bundled WebPKI roots.

The workspace patches SCTP and X.509 address imports to use `std::net` and pins the SDP parser to the patched `combine 4.6.7`. Cargo applies patches from the consuming workspace root. An application using this crate through Git should also patch `sctp-proto`, `dimpl` and `combine` to the same Git revision. Only `dimpl` references the vendored `x509-cert 0.3` by path, so consumers of `x509-cert 0.2` still resolve through crates.io. The desktop app currently locks `cpufeatures 0.3.0`. With `0.3.2`, the JIT's rustc shim could not produce the target-feature list for that crate's build script.

## Verification

Run `CARGO_INCREMENTAL=0 cargo test -p hagency-rtc` from the workspace. Tests use local sockets, including a TCP-only ICE-lite endpoint, encrypted UDP loss recovery and a waiting-room WebSocket server. No camera, microphone or external meeting account is needed.
