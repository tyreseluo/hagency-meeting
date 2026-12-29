#!/usr/bin/env bash
# Read-only public checks. Region discovery tests the advertised topology;
# it cannot attest to authenticated cascade sessions or RTP delivery.
set -euo pipefail
exec python3 - "$@" <<'PY'
import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
from html.parser import HTMLParser
from http.client import HTTPException
import json
import re
import socket
import ssl
import sys
import time
from urllib.parse import parse_qs, urlsplit
from urllib.request import build_opener, HTTPRedirectHandler, HTTPSHandler, ProxyHandler

CANONICAL = "https://meeting.hagency.org"
EDGES = {
    "us-west": "https://us-west.meeting.hagency.org",
    "cn-chengdu": "https://8.137.186.63",
}
TIMEOUT = 12
MAX_BODY = 1024 * 1024


class NoRedirect(HTTPRedirectHandler):
    # A redirect to the other node must not mask a broken deployment.
    def redirect_request(self, *args):
        return None


class Shell(HTMLParser):
    def __init__(self):
        super().__init__()
        self.assets = set()

    def handle_starttag(self, tag, attrs):
        if tag != "link":
            return
        link = urlsplit(dict(attrs).get("href") or "")
        if link.netloc or link.scheme or not link.path.startswith("/wasm/"):
            return
        if link.path.endswith(".wasm"):
            versions = parse_qs(link.query).get("v", [])
            if len(versions) == 1 and re.fullmatch(r"[0-9a-fA-F]+", versions[0]):
                self.assets.add(link.path + "?v=" + versions[0])


def check(base, minimum):
    result = {"url": base, "ok": False}
    stage = "TLS"
    try:
        # create_default_context verifies the certificate chain and host/IP.
        ctx = ssl.create_default_context()
        host = urlsplit(base).hostname
        with socket.create_connection((host, 443), timeout=TIMEOUT) as conn:
            with ctx.wrap_socket(conn, server_hostname=host) as tls:
                cert = tls.getpeercert()
        if not cert.get("subjectAltName"):
            raise ValueError("certificate lacks subjectAltName")
        expiry = ssl.cert_time_to_seconds(cert["notAfter"])
        hours = (expiry - time.time()) / 3600
        result["cert_expires_utc"] = datetime.fromtimestamp(expiry, timezone.utc).isoformat()
        result["cert_hours"] = round(hours, 2)
        if hours < minimum:
            raise ValueError(f"certificate expires in {hours:.2f}h (minimum {minimum}h)")

        client = build_opener(ProxyHandler({}), HTTPSHandler(context=ctx), NoRedirect())

        def get(path, mime):
            nonlocal stage
            stage = path
            with client.open(base + path, timeout=TIMEOUT) as response:
                if response.status != 200 or response.headers.get_content_type() != mime:
                    raise ValueError(f"HTTP {response.status}, Content-Type {response.headers.get('Content-Type')}")
                data = response.read(MAX_BODY + 1)
            if not data or len(data) > MAX_BODY:
                raise ValueError("empty or unexpectedly large body")
            return data

        health = json.loads(get("/healthz", "application/json"))
        if health.get("ok") is not True or health.get("service") != "hagency-meet-server":
            raise ValueError("unhealthy or unexpected service")
        directory = json.loads(get("/api/v1/regions", "application/json"))
        nodes = {edge["id"] for edge in directory["edges"]}
        if not nodes.issuperset(EDGES):
            raise ValueError("missing cn-chengdu or us-west")
        node = directory["current_node_id"]
        if node not in EDGES or (base != CANONICAL and EDGES[node] != base):
            raise ValueError(f"unexpected serving region {node!r}")
        result["node"] = node
        result["regions"] = sorted(nodes)
        get("/favicon.ico", "image/x-icon")
        html = get("/", "text/html").decode("utf-8")
        if "<title>HAgency Meet</title>" not in html:
            raise ValueError("missing HAgency Meet title")
        shell = Shell()
        shell.feed(html)
        shell.close()
        if not shell.assets:
            raise ValueError("missing versioned Wasm link")
        result["wasm"] = sorted(shell.assets)
        result["ok"] = True
    except (OSError, HTTPException, ValueError, KeyError, TypeError, AttributeError) as exc:
        result["error"] = f"{stage}: {exc}"
    return result


parser = argparse.ArgumentParser(prog="check-prod-health.sh", description="Check HAgency Meet TLS, region discovery and Wasm parity.")
parser.add_argument("--min-cert-hours", type=int, default=36, help="minimum remaining certificate lifetime (default 36)")
parser.add_argument("--json", action="store_true", help="emit a JSON summary")
args = parser.parse_args()
if args.min_cert_hours < 0:
    parser.error("--min-cert-hours must be nonnegative")

with ThreadPoolExecutor(max_workers=3) as pool:
    results = list(pool.map(lambda url: check(url, args.min_cert_hours), [CANONICAL, *EDGES.values()]))
parity = all(r.get("wasm") and r["wasm"] == results[0].get("wasm") for r in results)
ok = all(r["ok"] for r in results) and parity
if args.json:
    print(json.dumps({"ok": ok, "min_cert_hours": args.min_cert_hours,
                      "wasm_parity": parity, "endpoints": results}, indent=2))
else:
    for r in results:
        if r["ok"]:
            print(f"OK    {r['url']}  {r['node']}  TLS {r['cert_hours']:.1f}h left  {', '.join(r['wasm'])}")
        else:
            print(f"FAIL  {r['url']}  {r['error']}")
    if not parity:
        print("FAIL  Matching Wasm versions could not be confirmed across all endpoints.")
sys.exit(0 if ok else 1)
PY
