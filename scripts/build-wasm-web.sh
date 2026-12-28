#!/usr/bin/env bash
# Build from the workspace root. Requires cargo-makepad, Python 3 and gzip.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
out="$root/target/meet-wasm-dist"
crate=hagency-meet-wasm
usage() { echo "Usage: $0 [--out-dir DIR] [--crate NAME]"; }
while (($#)); do
    case "$1" in
        --out-dir) out=${2:?missing output directory}; shift 2 ;;
        --crate) crate=${2:?missing package name}; shift 2 ;;
        --help|-h) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done
[[ "$crate" =~ ^[A-Za-z0-9_][A-Za-z0-9_-]*$ ]] || { echo "Invalid crate name" >&2; exit 2; }
[[ $out = /* ]] || out="$PWD/$out"
cd "$root"
if ! command -v cargo-makepad >/dev/null; then
    export PATH="$HOME/.cargo/bin:$PATH"
fi
for tool in cargo cargo-makepad gzip python3; do
    command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 1; }
done

# Keep the Web compatibility build distinct from a plain cargo makepad
# build in the compiler cache. Native builds do not use this wrapper.
if [[ $crate == hagency-meet-wasm ]]; then
    export RUSTC_WRAPPER="$root/crates/hagency-meet-wasm/web-rustc.sh"
    cargo makepad wasm --no-threads --production --brotli build -p "$crate" \
        --config 'profile.release.package.makepad-platform.opt-level="s"'
else
    cargo makepad wasm --no-threads --production --brotli build -p "$crate"
fi

# Never evaluate the generated inline script. Read the emitted artifact names,
# including content hashes and (when enabled) Makepad's split-module manifest.
python3 - "$crate" "$out" "$root/scripts/build-wasm-web.sh" <<'PY'
import hashlib
import json
from pathlib import Path
import posixpath
import re
import shutil
import subprocess
import sys
import tempfile
from urllib.parse import quote

crate, output, script = sys.argv[1:]
out = Path(output)
host = Path("crates/hagency-meet-web/host")
base = Path("target/makepad-wasm-app")
candidates = [base / profile / crate for profile in ("release", "small")]
indexes = [d / "index.html" for d in candidates if (d / "index.html").is_file()]
if not indexes:
    sys.exit(f"No Makepad index.html in {candidates}")
index = max(indexes, key=lambda p: p.stat().st_mtime_ns)
src = index.parent
if not (host / "meet_wasm_host.js").is_file():
    sys.exit(f"Missing {host}/meet_wasm_host.js")
if out.is_symlink() or (out.exists() and (not out.is_dir() or
        (any(out.iterdir()) and not (out / ".meet-wasm-dist").is_file()))):
    sys.exit(f"Choose an empty directory or a previous Meet distribution: {out}")
out.parent.mkdir(parents=True, exist_ok=True)
brotli = shutil.which("brotli")

def files(root):
    return sorted(p for p in root.rglob("*") if p.is_file())

def replace_text(path, text):
    if path.exists() and path.read_text() == text:
        return
    path.write_text(text)
    # cargo-makepad also compresses its HTML and JS. Never serve old bytes.
    for ext in (".gz", ".br"):
        Path(str(path) + ext).unlink(missing_ok=True)

with tempfile.TemporaryDirectory(prefix=".meet-build-", dir=out.parent) as tmp:
    dist = Path(tmp) / "dist"
    for source, dest in ((src, dist), (host, dist / "host")):
        if any(p.is_symlink() for p in source.rglob("*")):
            sys.exit(f"Refusing symlinks in {source}")
        shutil.copytree(source, dest, dirs_exist_ok=True)

    shell = index.read_text()
    main = re.search(r"""fetch_and_instantiate_wasm\(\s*['"](?:\./)?([\w.-]+\.wasm)['"]""", shell)
    if main:
        wasm = main.group(1)
    else:
        binaries = [p.name for p in dist.glob("*.wasm")
                    if ".secondary." not in p.name and not p.name.endswith(".names.wasm")]
        if len(binaries) != 1:
            sys.exit(f"Cannot identify primary Wasm in {index}")
        wasm = binaries[0]

    digest = hashlib.sha256(Path(script).read_bytes())
    for p in files(dist):
        if p.suffix not in (".gz", ".br"):
            digest.update(p.relative_to(dist).as_posix().encode() + b"\0")
            digest.update(hashlib.sha256(p.read_bytes()).digest())
    version = digest.hexdigest()[:16]

    def asset(name):
        if name.startswith("/") or ".." in Path(name).parts or not (dist / name).is_file():
            sys.exit(f"Missing or unsafe web asset: {name}")
        url = "/wasm/" + quote(name)
        return url + ("?v=" + version if name.endswith((".wasm", ".js", ".mjs", ".css")) else "")

    # Root every local import, including the host's ./makepad_platform alias.
    # Keep API paths, blob URLs and external module specifiers untouched.
    local = re.compile(r"""(?P<q>['"])(?P<path>(?:\.{1,2}/|/wasm/)[\w./-]+\.(?:m?js|wasm|css|ttf|otf|woff2))(?:\?v=[\w.-]+)?(?P=q)""")
    for p in files(dist):
        if p.suffix not in (".js", ".mjs", ".css"):
            continue
        def rewrite(match):
            raw = match.group("path")
            if raw.startswith("/wasm/"):
                name = raw[6:]
            elif raw.startswith(("./makepad_platform/", "./makepad_wasm_bridge/")):
                name = raw[2:]
            else:
                name = posixpath.normpath(posixpath.join(p.parent.relative_to(dist).as_posix(), raw))
            if not (dist / name).is_file():
                return match.group(0)
            return match.group("q") + asset(name) + match.group("q")

        text = local.sub(rewrite, p.read_text())
        if p.suffix == ".css":
            text = re.sub(r"url\((?![/'\"#]|data:|https?:)([\w./-]+)\)",
                          lambda m: "url(" + asset(posixpath.normpath(posixpath.join(
                              p.parent.relative_to(dist).as_posix(), m.group(1)))) + ")", text)
        if p.relative_to(dist).as_posix() == "makepad_platform/web.js":
            # Makepad derives /j/<code>/<crate>/resources/... from location.pathname
            # in Rust. Remap only packaged resources, preserving the real deep link
            # for the meeting application and the original base for API requests.
            hook = re.compile(r"new URL\(url,\s*window\.location\.href\)")
            if hook.search(text):
                text = hook.sub("meetResourceURL(url)", text)
                text += r"""
function meetResourceURL(raw) {
    const url = new URL(raw, window.location.href);
    if (url.origin === location.origin) {
        url.pathname = url.pathname.replace(
            /^\/(?:j\/(?:[^/]+\/)?|room\/)?([\w-]+\/resources\/.+)$/, "/wasm/$1");
    }
    return url;
}
"""
        replace_text(p, text)

    options = {}
    for key, name in re.findall(r"""(split_data_url|secondary_wasm_url)\s*:\s*['"](?:\./)?([\w.-]+)['"]""", shell):
        options[key] = asset(name)
    if re.search(r"defer_secondary_wasm\s*:\s*true", shell):
        options["defer_secondary_wasm"] = True

    host_url = asset("host/meet_wasm_host.js")
    wasm_raw_bytes = (dist / wasm).stat().st_size
    replace_text(dist / "makepad_platform/full_canvas.css", """* {
    box-sizing: border-box;
    user-select: none;
    -webkit-user-select: none;
}
html, body {
    margin: 0;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background-color: #EEF2F7;
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "PingFang SC", "Hiragino Sans GB", "Microsoft YaHei", system-ui, sans-serif;
    -webkit-font-smoothing: antialiased;
}
body {
    position: fixed;
    inset: 0;
}
canvas.full_canvas {
    display: block;
    width: 100%;
    height: 100%;
}
.canvas_loader {
    position: fixed;
    inset: 0;
    z-index: 20;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
    background: radial-gradient(circle at 50% 36%, #FFFFFF 0%, #EEF2F7 70%, #E5ECF5 100%);
    color: #202B3C;
    opacity: 1;
    transition: opacity 165ms cubic-bezier(0.22, 1, 0.36, 1);
}
.canvas_loader.is-ready {
    opacity: 0;
    pointer-events: none;
}
.meet_loader_card {
    width: min(356px, calc(100vw - 36px));
    padding: 28px 26px 24px;
    border-radius: 16px;
    background: rgba(255, 255, 255, 0.88);
    border: 1px solid rgba(201, 211, 224, 0.85);
    box-shadow: 0 18px 44px rgba(32, 43, 60, 0.08), 0 2px 6px rgba(32, 43, 60, 0.04);
    backdrop-filter: blur(12px);
    -webkit-backdrop-filter: blur(12px);
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
}
.meet_loader_mark {
    width: 50px;
    height: 50px;
    border-radius: 14px;
    background: linear-gradient(140deg, #0C7C8E 0%, #09616F 100%);
    box-shadow: 0 8px 20px rgba(9, 97, 111, 0.24);
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 3.5px;
    margin-bottom: 16px;
}
.meet_loader_mark span {
    width: 3px;
    border-radius: 99px;
    background: #FFFFFF;
    animation: meet_wave 1.15s ease-in-out infinite;
    transform-origin: center;
}
.meet_loader_mark span:nth-child(1) { height: 11px; animation-delay: 0.00s; opacity: 0.78; }
.meet_loader_mark span:nth-child(2) { height: 19px; animation-delay: 0.14s; }
.meet_loader_mark span:nth-child(3) { height: 25px; animation-delay: 0.28s; }
.meet_loader_mark span:nth-child(4) { height: 17px; animation-delay: 0.42s; }
.meet_loader_mark span:nth-child(5) { height: 10px; animation-delay: 0.56s; opacity: 0.78; }
@keyframes meet_wave {
    0%, 100% { transform: scaleY(0.58); }
    50% { transform: scaleY(1.08); }
}
.meet_loader_title {
    margin: 0;
    font-size: 16px;
    font-weight: 650;
    letter-spacing: -0.01em;
    color: #202B3C;
}
.meet_loader_room {
    margin-top: 7px;
    padding: 3px 10px;
    border-radius: 999px;
    background: #E4F1F3;
    border: 1px solid rgba(9, 97, 111, 0.18);
    color: #09616F;
    font-size: 12px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    letter-spacing: 0.03em;
}
.meet_loader_track {
    width: 100%;
    height: 5px;
    margin-top: 18px;
    border-radius: 999px;
    background: #DCE5F0;
    overflow: hidden;
}
.meet_loader_bar {
    width: 100%;
    height: 100%;
    border-radius: 999px;
    background: linear-gradient(90deg, #09616F 0%, #118A9E 100%);
    transform: scaleX(var(--meet-progress, 0.06));
    transform-origin: left center;
    transition: transform 120ms ease-out;
}
.meet_loader_meta {
    width: 100%;
    margin-top: 10px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 12px;
    color: #5A677A;
}
.meet_loader_stage {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
}
.meet_loader_pct {
    font-weight: 600;
    color: #09616F;
    font-variant-numeric: tabular-nums;
    flex-shrink: 0;
}
.canvas_loader.has-error .meet_loader_track,
.canvas_loader.has-error .meet_loader_pct {
    display: none;
}
.canvas_loader.has-error .meet_loader_mark span {
    animation: none;
}
.meet_loader_error {
    margin-top: 12px;
    font-size: 12px;
    line-height: 1.5;
    color: #C43245;
}
.meet_loader_retry {
    margin-top: 14px;
    height: 36px;
    padding: 0 18px;
    border: none;
    border-radius: 8px;
    background: #09616F;
    color: #FFFFFF;
    font-size: 12.5px;
    font-weight: 600;
    cursor: pointer;
}
.meet_loader_retry:hover {
    background: #0B7282;
}
""")
    css = asset("makepad_platform/full_canvas.css")
    workers = ""
    for name in ("audio_worklet", "web_worker"):
        path = f"makepad_platform/{name}.js"
        if (dist / path).is_file():
            workers += f'globalThis.makepad_{name}_url = "{asset(path)}";\n'
    replace_text(dist / "meet_boot.js", f"""import {{ MeetWasmWebGL }} from "{host_url}";
{workers}
await MeetWasmWebGL.boot({{
    wasmUrl: "{asset(wasm)}",
    wasmBytes: {wasm_raw_bytes},
    options: {json.dumps(options)},
}});
""")
    replace_text(dist / "index.html", f"""<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<base href="/wasm/">
<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<meta name="theme-color" content="#EEF2F7">
<title>HAgency Meeting</title>
<link rel="stylesheet" href="{css}">
<link rel="preload" href="{asset(wasm)}" as="fetch" type="application/wasm" crossorigin>
<link rel="modulepreload" href="{host_url}">
<script type="module" src="{asset('meet_boot.js')}"></script>
</head>
<body>
<canvas class="full_canvas"></canvas>
<div class="canvas_loader" role="status" aria-live="polite">
  <div class="meet_loader_card">
    <div class="meet_loader_mark" aria-hidden="true"><span></span><span></span><span></span><span></span><span></span></div>
    <h1 class="meet_loader_title">HAgency Meeting</h1>
    <div class="meet_loader_room" hidden></div>
    <div class="meet_loader_track"><div class="meet_loader_bar"></div></div>
    <div class="meet_loader_meta">
      <span class="meet_loader_stage">正在加载 WebGL2 实时音视频引擎…</span>
      <span class="meet_loader_pct">6%</span>
    </div>
    <div class="meet_loader_error" hidden></div>
    <button type="button" class="meet_loader_retry" hidden>重新加载</button>
  </div>
</div>
</body>
</html>
""")
    for p in files(dist):
        if p.suffix in (".js", ".mjs", ".css", ".wasm", ".ttf", ".otf"):
            subprocess.run(["gzip", "-k", "-9", "-f", str(p)], check=True)
            if brotli:
                subprocess.run([brotli, "-k", "-q", "11", "-f", str(p)], check=True)
    (dist / ".meet-wasm-dist").write_text(version + "\n")
    previous = Path(tmp) / "previous"
    if out.exists():
        out.rename(previous)
    try:
        dist.rename(out)
    except OSError:
        if previous.exists():
            previous.rename(out)
        raise
    print(f"Packaged {src} as {out} (v={version})")
PY
