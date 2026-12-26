#!/bin/bash
# Run in the logged-in hagency-server GUI session. Never run via sudo.
set -euo pipefail
umask 077
fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ $(uname -s) == Darwin && $(uname -m) == arm64 ]] || fail 'Expected an Apple Silicon Mac'
[[ $(id -un) == hagency-server && $HOME == /Users/hagency-server ]] || fail 'Run as hagency-server'
[[ -d /Volumes/HagencyData ]] || fail 'Mount HagencyData first'
here=$(cd "$(dirname "$0")" && pwd)
label=org.hagency.meet-server
domain="gui/$(id -u)"
data=/Volumes/HagencyData/hagency-meet
service="$HOME/Services/hagency-meet"
agent="$HOME/Library/LaunchAgents/$label.plist"
src=${1:-"$here/../../target/release/hagency-meet-server"}
[[ -x "$src" ]] || fail 'Pass the path to the release binary built with --features sfu'
plutil -lint "$here/$label.plist"
launchctl print "$domain" >/dev/null || fail 'Login required for a LaunchAgent'
[[ ! -L "$data" && ! -L "$data/hmac.key" ]] || fail 'Unexpected data or key symlink'
mkdir -p "$data" "$service/bin" "$(dirname "$agent")"
chmod 700 "$data" "$service" "$service/bin"
# Clear inherited ACLs on this private directory, including any inherited runner access.
chmod -N "$data"
if [[ ! -e "$data/hmac.key" ]]; then
    key=$(mktemp "$data/.key.XXXXXX")
    trap 'rm -f "$key"' EXIT
    head -c 48 /dev/urandom | base64 > "$key"
    ln "$key" "$data/hmac.key"
fi
chmod 600 "$data/hmac.key"
[[ $(wc -c < "$data/hmac.key") -ge 32 ]] || fail 'Existing key is too short'
target="$service/bin/hagency-meet-server"
changed=0
if ! cmp -s "$src" "$target"; then
    install -m 700 "$src" "$target.next"
    mv -f "$target.next" "$target"
    changed=1
fi
if ! cmp -s "$here/$label.plist" "$agent"; then
    install -m 600 "$here/$label.plist" "$agent"
    changed=1
fi
if launchctl print "$domain/$label" >/dev/null 2>&1; then
    if [[ $changed == 1 ]]; then launchctl bootout "$domain/$label"; fi
else
    changed=1
fi
if [[ $changed == 1 ]]; then launchctl bootstrap "$domain" "$agent"; fi
curl --silent --show-error --fail --retry 10 --retry-connrefused --retry-delay 1 http://127.0.0.1:8090/healthz
printf '\n'
# Opt-in, leaving the existing Matrix Serve route on port 443 alone.
if [[ ${ENABLE_TAILSCALE_SERVE:-0} == 1 ]]; then
    tailscale serve --bg --https=8443 http://127.0.0.1:8090
    tailscale serve status
fi
