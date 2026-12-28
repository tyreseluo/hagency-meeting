#!/usr/bin/env bash
# Adapt only Makepad's Wasm backend. Keep the crate identity, dependency
# graph, resources, build scripts and native builds exactly as Cargo resolved.
set -eu
if [[ ${CARGO_PKG_NAME:-} == makepad-platform && " $* " == *" --crate-name makepad_platform "* && " $* " == *"wasm32-unknown-unknown"* ]]; then
    here=$(cd "$(dirname "$0")" && pwd)
    copy="$here/../../target/meet-web-platform"
    python3 "$here/web_platform.py" "$CARGO_MANIFEST_DIR" "$copy"
    args=("$@")
    for i in "${!args[@]}"; do
        if [[ ${args[$i]} == "$CARGO_MANIFEST_DIR/src/lib.rs" ]]; then
            args[$i]="$copy/src/lib.rs"
            exec "${args[@]}"
        fi
    done
    echo 'Unable to locate Makepad Web platform entry point' >&2
    exit 1
fi
exec "$@"
