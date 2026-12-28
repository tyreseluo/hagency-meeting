# Hagency Meet for WebGL2

The Makepad app owns navigation, dialogs, meeting state and the stage. The
browser host in `../hagency-meet-web/host` owns permissions, signaling,
WebRTC and video uploads. Each `rtc:<stream_key>` player updates a WebGL2
texture directly from browser video. Camera, share, clipboard and audio
unlock commands must run in the click action to retain browser activation.

## Build and serve

Run from the workspace root with cargo-makepad, Rust nightly with rust-src
and wasm32-unknown-unknown, Python 3 and gzip installed.

```sh
./scripts/build-wasm-web.sh
export MEET_WEB_DIST_DIR="$PWD/target/meet-wasm-dist"
export MEET_HMAC_SECRET="$(openssl rand -hex 32)"
cargo run -p hagency-meet-server --features sfu -- \
  --listen-addr 127.0.0.1:8090 --database-path "$(mktemp -d)/meet.db" \
  --meet-public-base-url http://127.0.0.1:8090 --ice-candidate-ips 127.0.0.1 \
  --udp-mux-port 19422 --ice-tcp-port 19423 --stun-turn-port 19424 --require-sfu
```

Use the packaging script for deployment. It installs the meeting host,
rewrites deep-link resource paths and builds with a Wasm-only rustc wrapper.
For Makepad d051cc3 the wrapper copies the platform source under `target`,
skips native worker timing in the single-threaded browser build and ignores
native text-menu operations already handled by browser input controls.
The compatibility patch checks its source anchors and leaves Cargo's
checkout untouched. Recheck these workarounds when updating Makepad.

## Two-browser smoke test

With the disposable server running, run these commands in another shell.
The test creates a meeting and uses two isolated Chromium contexts. It
requires WebGL2 and uses simulated camera and screen sources with real
WebRTC connections through the SFU. Set `CHROMIUM_PATH` to use an existing
Chromium executable instead of installing the Playwright browser.

```sh
tmp=$(mktemp -d)
cp crates/hagency-meet-wasm/tests/meeting.mjs "$tmp/"
npm install --prefix "$tmp" playwright
"$tmp/node_modules/.bin/playwright" install chromium
MEET_URL=http://127.0.0.1:8090 node "$tmp/meeting.mjs"
rm -rf "$tmp"
```

The test checks canvas pixels, remote texture identity, chat, roster,
screen sharing and approval followed by a fresh user gesture for takeover.
Browser permission dialogs and physical devices still require a manual test.
