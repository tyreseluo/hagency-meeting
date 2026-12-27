#!/bin/sh
# Developer-only. Cargo embeds the checked-in output, so deployment needs no JS tools.
set -eu
cd "$(dirname "$0")"
node bundle.cjs
wc -c assets/app.js assets/index.html assets/styles.css
bytes=$(cat assets/index.html assets/styles.css assets/app.js | wc -c)
[ "$bytes" -lt 65536 ] || { echo "Guest assets must be under 65,536 bytes" >&2; exit 1; }
