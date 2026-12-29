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
python="$HOME/.cache/hagency-wasm-tools/bin/python3"
[[ -x $python ]] || python=python3
for tool in cargo cargo-makepad gzip "$python"; do
    command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 1; }
done

# Keep the Web compatibility build distinct from a plain cargo makepad
# build in the compiler cache. Native builds do not use this wrapper.
if [[ $crate == hagency-meet-wasm ]]; then
    export RUSTC_WRAPPER="$root/crates/hagency-meet-wasm/web-rustc.sh"
    cargo makepad wasm --no-threads --production --brotli build -p "$crate" \
        --config "$root/crates/hagency-meet-wasm/wasm-patch.toml" \
        --config 'profile.release.package.makepad-platform.opt-level="s"'
else
    cargo makepad wasm --no-threads --production --brotli build -p "$crate" \
        --config "$root/crates/hagency-meet-wasm/wasm-patch.toml"
fi

# Never evaluate the generated inline script. Read the emitted artifact names,
# including content hashes and (when enabled) Makepad's split-module manifest.
"$python" - "$crate" "$out" "$root/scripts/build-wasm-web.sh" <<'PY'
import hashlib
import json
from pathlib import Path
import posixpath
import re
import shutil
import struct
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
brotli_cli = shutil.which("brotli")
if not brotli_cli:
    try:
        import brotli
    except ImportError:
        brotli = None
        print("Brotli unavailable; generating gzip only", file=sys.stderr)

def files(root):
    return sorted(p for p in root.rglob("*") if p.is_file())

def clear_sidecars(path):
    for ext in (".gz", ".br"):
        Path(str(path) + ext).unlink(missing_ok=True)

def replace_text(path, text):
    if path.exists() and path.read_text() == text:
        return
    path.write_text(text)
    clear_sidecars(path)

font_root = "makepad_widgets/resources/"
latin_fonts = ["IBMPlexSans-Text.ttf", "IBMPlexSans-SemiBold.ttf"]
cjk_fonts = ["LXGWWenKaiRegular.ttf", "LXGWWenKaiBold.ttf"]

def unicode_cmap(font):
    try:
        return font.getBestCmap()
    except IndexError:
        # Makepad's LXGW format 4 exceeds its 16-bit length field. Its
        # format 12 covers the entire repertoire, including the BMP.
        from fontTools.ttLib import newTable
        from fontTools.ttLib.tables._c_m_a_p import CmapSubtable
        raw = font.reader["cmap"]
        for i in range(struct.unpack_from(">H", raw, 2)[0]):
            platform, encoding, offset = struct.unpack_from(">HHI", raw, 4 + 8 * i)
            if (platform, encoding) != (3, 10) or struct.unpack_from(">H", raw, offset)[0] != 12:
                continue
            full = CmapSubtable.newSubtable(12)
            full.platformID, full.platEncID = platform, encoding
            length = struct.unpack_from(">I", raw, offset + 4)[0]
            full.decompile(raw[offset:offset + length], font)
            bmp = CmapSubtable.newSubtable(4)
            bmp.platformID, bmp.platEncID, bmp.language = 3, 1, 0
            bmp.cmap = {cp: glyph for cp, glyph in full.cmap.items() if cp < 0xFFFF}
            font["cmap"] = newTable("cmap")
            font["cmap"].tableVersion = 0
            font["cmap"].tables = [bmp, full]
            return full.cmap
        raise

def subset_cjk(dist):
    try:
        from fontTools import subset
        from fontTools.ttLib import TTFont
    except ImportError:
        print("fontTools unavailable; keeping full CJK fonts", file=sys.stderr)
        return

    points = set()
    for start, end in [(0x20, 0x24F), (0x2000, 0x27BF), (0x3000, 0x303F),
                       (0xFE10, 0xFE6F), (0xFF00, 0xFFEF)]:
        points.update(range(start, end + 1))
    for high in range(0xA1, 0xF8):
        for low in range(0xA1, 0xFF):
            try:
                points.add(ord(bytes((high, low)).decode("gb2312")))
            except UnicodeDecodeError:
                pass
    for path in files(Path("crates")):
        if path.suffix in (".rs", ".js", ".html", ".css"):
            points.update(map(ord, path.read_text(encoding="utf-8")))

    for name in cjk_fonts:
        path = dist / font_root / name
        if not path.is_file():
            continue
        original = path.stat().st_size
        # Keep source bounds, line metrics and timestamps stable across builds.
        with TTFont(path, recalcBBoxes=False, recalcTimestamp=False) as font:
            expected = points.intersection(unicode_cmap(font))
            options = subset.Options(layout_features=["*"], notdef_outline=True)
            # Unsupported legacy Apple shaping tables reference pre-subset glyph IDs.
            options.drop_tables.extend(["feat", "morx", "FFTM"])
            subsetter = subset.Subsetter(options=options)
            subsetter.populate(unicodes=points)
            subsetter.subset(font)
            font.save(path)
        with TTFont(path) as result:
            if not expected.issubset(result.getBestCmap()):
                sys.exit(f"Lost required glyphs while subsetting {name}")
        clear_sidecars(path)
        print(f"{name}: {original:,} -> {path.stat().st_size:,} bytes")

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

    LOADER_CSS = """* {
    box-sizing: border-box;
    user-select: none;
    -webkit-user-select: none;
}
html, body, canvas.full_canvas {
    touch-action: none;
    overscroll-behavior: none;
    -webkit-user-select: none;
    user-select: none;
    -webkit-touch-callout: none;
}
html, body {
    margin: 0;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background-color: #EEF2F7;
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Display", "SF Pro Text", "PingFang SC", "Hiragino Sans GB", "Microsoft YaHei", system-ui, sans-serif;
    -webkit-font-smoothing: antialiased;
    -moz-osx-font-smoothing: grayscale;
}
body {
    position: fixed;
    inset: 0;
}
canvas.full_canvas,
canvas.full_canvas:focus,
canvas.full_canvas:focus-visible {
    display: block;
    width: 100%;
    height: 100%;
    outline: none;
    border: none;
}
.canvas_loader {
    position: fixed;
    inset: 0;
    z-index: 20;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
    pointer-events: none;
    background:
        radial-gradient(680px 440px at 50% 34%, rgba(11, 114, 130, 0.09) 0%, rgba(255, 255, 255, 0.78) 46%, rgba(238, 242, 247, 0) 100%),
        linear-gradient(180deg, #F6F9FD 0%, #EAF0F7 100%);
    color: #1E293B;
    opacity: 1;
    transition: opacity 180ms cubic-bezier(0.22, 1, 0.36, 1);
}
.canvas_loader.is-ready {
    opacity: 0;
    pointer-events: none;
}
.meet_loader_card {
    position: relative;
    width: min(376px, calc(100vw - 36px));
    padding: 34px 30px 28px;
    border-radius: 22px;
    background: rgba(255, 255, 255, 0.86);
    border: 1px solid rgba(203, 213, 225, 0.78);
    box-shadow:
        0 24px 60px -12px rgba(15, 23, 42, 0.10),
        0 4px 16px -2px rgba(15, 23, 42, 0.04),
        inset 0 1px 0 rgba(255, 255, 255, 0.95);
    backdrop-filter: blur(20px) saturate(160%);
    -webkit-backdrop-filter: blur(20px) saturate(160%);
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
}
.meet_loader_mark {
    width: 56px;
    height: 56px;
    border-radius: 14px;
    background: #0A0A0F;
    box-shadow:
        0 14px 28px -6px rgba(10, 10, 15, 0.32),
        0 0 0 4px rgba(101, 213, 189, 0.14);
    display: flex;
    align-items: center;
    justify-content: center;
    margin-bottom: 16px;
    overflow: hidden;
}
.meet_loader_mark svg {
    width: 56px;
    height: 56px;
    display: block;
}
.meet_loader_mark .meet_mark_ring {
    transform-origin: 20px 20px;
    animation: meet_ring_pulse 1.6s ease-in-out infinite;
}
@keyframes meet_ring_pulse {
    0%, 100% { transform: scale(0.94); opacity: 0.88; }
    50% { transform: scale(1.08); opacity: 1; }
}
.meet_loader_eyebrow {
    font-size: 10.5px;
    font-weight: 700;
    letter-spacing: 0.14em;
    text-transform: uppercase;
    color: #09616F;
    opacity: 0.85;
    margin-bottom: 6px;
}
.meet_loader_title {
    margin: 0;
    font-size: 18px;
    font-weight: 650;
    letter-spacing: -0.015em;
    color: #0F172A;
}
.meet_loader_room {
    margin-top: 10px;
    padding: 4px 12px;
    border-radius: 999px;
    background: linear-gradient(180deg, #EAF6F7 0%, #E0F0F2 100%);
    border: 1px solid rgba(9, 97, 111, 0.18);
    color: #09616F;
    font-size: 12.5px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    letter-spacing: 0.03em;
}
.meet_loader_track {
    width: 100%;
    height: 6px;
    margin-top: 22px;
    border-radius: 999px;
    background: #E2E8F0;
    overflow: hidden;
    box-shadow: inset 0 1px 2px rgba(15, 23, 42, 0.06);
}
.meet_loader_bar {
    width: 100%;
    height: 100%;
    border-radius: 999px;
    background: linear-gradient(90deg, #09616F 0%, #1098AD 55%, #09616F 100%);
    transform: scaleX(var(--meet-progress, 0.06));
    transform-origin: left center;
    transition: transform 120ms ease-out;
}
.meet_loader_meta {
    width: 100%;
    margin-top: 11px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    font-size: 12.5px;
    color: #64748B;
}
.meet_loader_stage {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
}
.meet_loader_pct {
    padding: 1px 7px;
    border-radius: 6px;
    background: rgba(9, 97, 111, 0.08);
    font-size: 11.5px;
    font-weight: 650;
    color: #09616F;
    font-variant-numeric: tabular-nums;
    flex-shrink: 0;
}
.canvas_loader.has-error .meet_loader_track,
.canvas_loader.has-error .meet_loader_pct {
    display: none;
}
.canvas_loader.has-error .meet_loader_mark .meet_mark_ring {
    animation: none;
}
.meet_loader_error {
    margin-top: 12px;
    font-size: 12.5px;
    line-height: 1.5;
    color: #C43245;
}
.meet_loader_retry {
    pointer-events: auto;
    margin-top: 14px;
    height: 38px;
    padding: 0 20px;
    border: none;
    border-radius: 10px;
    background: linear-gradient(180deg, #0B7282 0%, #09616F 100%);
    box-shadow: 0 6px 16px -4px rgba(9, 97, 111, 0.35);
    color: #FFFFFF;
    font-size: 13px;
    font-weight: 600;
    cursor: pointer;
}
.meet_loader_retry:hover {
    background: linear-gradient(180deg, #0D8294 0%, #0B7282 100%);
}
"""
    replace_text(dist / "makepad_platform/full_canvas.css", LOADER_CSS)
    subset_cjk(dist)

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
        return url + ("?v=" + version if name.endswith((".wasm", ".js", ".mjs", ".css", ".ttf", ".otf", ".svg", ".png", ".ico")) else "")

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
            text = text.replace(
                "document.title=args.title",
                'document.title=(!args.title||args.title.trim()==="Makepad")?"HAgency Meet":args.title',
            )
        replace_text(p, text)

    options = {}
    for key, name in re.findall(r"""(split_data_url|secondary_wasm_url)\s*:\s*['"](?:\./)?([\w.-]+)['"]""", shell):
        options[key] = asset(name)
    if re.search(r"defer_secondary_wasm\s*:\s*true", shell):
        options["defer_secondary_wasm"] = True

    host_url = asset("host/meet_wasm_host.js")
    wasm_raw_bytes = (dist / wasm).stat().st_size
    preload_fonts = []
    for name in latin_fonts + cjk_fonts:
        path = font_root + name
        if (dist / path).is_file():
            preload_fonts.append({"url": asset(path), "bytes": (dist / path).stat().st_size})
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
    preloadFonts: {json.dumps(preload_fonts)},
    options: {json.dumps(options)},
}});
""")
    # Inline LOADER_CSS directly inside index.html so deep links paint with zero
    # external stylesheet round-trip and can never collide with stale proxy caches.
    replace_text(dist / "index.html", f"""<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<base href="/wasm/">
<meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1,user-scalable=no,viewport-fit=cover">
<meta name="theme-color" content="#EEF2F7">
<title>HAgency Meet</title>
<link rel="icon" type="image/svg+xml" href="{asset('host/icons/hagency-mark.svg')}">
<link rel="icon" type="image/png" sizes="32x32" href="{asset('host/icons/icon-32.png')}">
<link rel="icon" type="image/png" sizes="64x64" href="{asset('host/icons/icon-64.png')}">
<link rel="icon" type="image/png" sizes="128x128" href="{asset('host/icons/icon-128.png')}">
<link rel="shortcut icon" href="/favicon.ico?v={version}">
<link rel="apple-touch-icon" sizes="180x180" href="/apple-touch-icon.png?v={version}">
<style>{LOADER_CSS}</style>
<link rel="preload" href="{asset(wasm)}" as="fetch" type="application/wasm" crossorigin>
<link rel="modulepreload" href="{host_url}">
<script type="module" src="{asset('meet_boot.js')}"></script>
</head>
<body>
<canvas class="full_canvas"></canvas>
<div class="canvas_loader" role="status" aria-live="polite">
  <div class="meet_loader_card">
    <div class="meet_loader_mark" aria-hidden="true"><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40" fill="none"><rect width="40" height="40" rx="8" fill="#0a0a0f"/><g stroke="#65d5bd"><path d="M9 9v22M31 9v22M9 20h22M9 9l22 22M31 9 9 31" stroke-width="1.2"/><circle cx="9" cy="9" r="3" fill="#65d5bd"/><circle cx="31" cy="9" r="3" fill="#65d5bd"/><circle cx="9" cy="31" r="3" fill="#65d5bd"/><circle cx="31" cy="31" r="3" fill="#65d5bd"/></g><circle class="meet_mark_ring" cx="20" cy="20" r="4" fill="#0a0a0f" stroke="#ffbd65" stroke-width="1.5"/></svg></div>
    <div class="meet_loader_eyebrow">HAgency · HVox</div>
    <h1 class="meet_loader_title">HAgency Meet</h1>
    <div class="meet_loader_room" hidden></div>
    <div class="meet_loader_track"><div class="meet_loader_bar"></div></div>
    <div class="meet_loader_meta">
      <span class="meet_loader_stage">正在连接高清音视频通道…</span>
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
        if p.suffix in (".js", ".mjs", ".css", ".html", ".wasm", ".ttf", ".otf"):
            subprocess.run(["gzip", "-k", "-9", "-f", str(p)], check=True)
            quality = 9 if p.suffix in (".ttf", ".otf") else 11
            if brotli_cli:
                subprocess.run([brotli_cli, "-k", "-q", str(quality), "-f", str(p)], check=True)
            elif brotli:
                Path(str(p) + ".br").write_bytes(brotli.compress(p.read_bytes(), quality=quality))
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
