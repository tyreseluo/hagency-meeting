# Hagency Meeting on a single host

For a fresh deployment, clone the [Hagency Meeting repository](https://github.com/tyreseluo/hagency-meeting)
and build the server with the SFU engine and guest assets.

```sh
git clone https://github.com/tyreseluo/hagency-meeting.git
cd hagency-meeting
cargo test -p hagency-meet-server --features sfu
cargo build --release -p hagency-meet-server --features sfu
```

Both service definitions require this build. The default development build
bridges SDP and ICE between two peers for signaling tests. It has no media
listeners. Run one process for each database. Rooms, settings, code reservations
and bans survive restarts. Live connections and unredeemed tickets do not.
Back up SQLite using its online backup API and keep the HMAC key with the backup
under separate access control. Changing this key invalidates credential checks.

## hagency-mini

Log into the macOS GUI as `hagency-server`, mount `HagencyData` with ownership
enabled, then run from the repository root.

```sh
deploy/hagency-mini/install-mini.sh target/release/hagency-meet-server
```

The installer creates a private data directory, generates the key once, installs
the binary and LaunchAgent, and checks local health. Repeating it with identical
files leaves an already loaded agent running. The agent follows that user's login
session.

The repository rename leaves the `org.hagency.meet-server` LaunchAgent and its
installed paths unchanged.

- LaunchAgent file — `~/Library/LaunchAgents/org.hagency.meet-server.plist`
- Server binary — `/Users/hagency-server/Services/hagency-meet/bin/hagency-meet-server`
- Database, HMAC key and logs — `/Volumes/HagencyData/hagency-meet`

Exclude the data directory from CI access and configure log rotation on the host.

Set `ENABLE_TAILSCALE_SERVE=1` on the install command to opt into a private
[Tailscale Serve](https://tailscale.com/kb/1312/serve) HTTPS proxy on port
8443. Reserve that port first. This helper leaves port 443 alone. The configured
public invitation and WS URLs still use meet.hagency.org.

## Linux

Create a dedicated system account and install the service as root. On a different
machine set `ICE_CANDIDATE_IPS` in `/etc/hagency-meet.env` before starting.

```sh
id hagency-meet >/dev/null 2>&1 || useradd --system --home-dir /var/lib/hagency-meet --shell /usr/sbin/nologin hagency-meet
install -d -m 700 -o hagency-meet -g hagency-meet /var/lib/hagency-meet
key=/var/lib/hagency-meet/hmac.key
if [ ! -e "$key" ]; then
    (umask 077 && head -c 48 /dev/urandom | base64 > "$key")
    chown hagency-meet:hagency-meet "$key"
fi
install -m 755 target/release/hagency-meet-server /usr/local/bin/
install -m 644 deploy/linux/hagency-meet.service /etc/systemd/system/
systemctl daemon-reload
systemctl enable --now hagency-meet
curl -f http://127.0.0.1:8090/healthz
```

## Public routing and authentication

- Import `Caddyfile.meet.snippet` at top level. Use the firewall to limit TCP 8090
  to trusted ingress. The [Caddy proxy](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy)
  overwrites `X-Real-IP`. Only the configured `TRUSTED_PROXY_IP` may supply this
  header. Restrict other loopback proxies to trusted users. Redact query strings
  in access logs because invitations and WebSocket handshakes can carry credentials.
- Advertise addresses reachable by participants. The mini defaults cover LAN and
  tailnet only. External browsers need a publicly reachable media path. Forward
  7882/UDP, 7881/TCP and 3478/UDP separately from HTTPS and allow the TURN
  server's relay UDP ports. Check media from an external network.
- Merge the Meet keys from `well-known-matrix-client.json` into the existing
  `https://hagency.org/.well-known/matrix/client` document. Preserve unrelated
  discovery keys and serve as JSON with cross-origin reads allowed.
- Configure `MATRIX_HOMESERVER_URL` to serve the
  [Matrix OpenID userinfo endpoint](https://spec.matrix.org/latest/server-server-api/#get_matrixfederationv1openiduserinfo).
  Set `MATRIX_SERVER_NAME` to the domain in the returned Matrix IDs. Keep
  `ALLOW_DEV_OPENID_BYPASS=false` outside isolated development.
- The MatrixRTC endpoint accepts `room`, `device_id` and `openid_token.access_token`
  and returns `url`, a short-lived `jwt` and the native joined response. It uses
  Hagency JSON signaling. Clients requiring LiveKit's media protocol need a
  different transport. OpenID authenticates accounts only. For room-level
  restrictions set `MATRIX_RTC_MEMBERSHIP_TOKEN_FILE` to a private file holding
  a service account token with read access to the room's membership state.
  Without it, any verified local account knowing the room ID can access that
  MatrixRTC call. MatrixRTC calls are isolated from passcode meetings.
- For REST control send a command as JSON with the session ticket as a bearer
  token, or send `{"session_ticket":"…","command":{"action":"set_locked","locked":true}}`.
  Use the first WebSocket frame for ticket authentication where possible.
  Unredeemed sessions expire after five minutes, waiting requests after thirty.
  Guest bans use a keyed digest of the client IP and normalized display name.
  Anonymous guests can change identity. Enable the waiting room when stricter
  admission is necessary.
