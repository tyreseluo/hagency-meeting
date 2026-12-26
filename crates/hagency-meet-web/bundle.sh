#!/bin/sh
# Developer-only. Cargo embeds the checked-in output, so deployment needs no JS tools.
set -eu
cd "$(dirname "$0")"
hash=$(node -e 'process.stdout.write(require("node:crypto").createHash("sha256").update(require("node:fs").readFileSync("src/app.js")).digest("hex"))')
npx --yes esbuild@0.25.12 src/app.js --minify --charset=utf8 \
  --banner:js="// Generated from src/app.js by sh bundle.sh ($hash)" --outfile=assets/app.js
wc -c assets/app.js assets/index.html assets/styles.css
bytes=$(cat assets/index.html assets/styles.css assets/app.js | wc -c)
[ "$bytes" -lt 51200 ] || { echo "Guest assets must be under 51,200 bytes" >&2; exit 1; }
