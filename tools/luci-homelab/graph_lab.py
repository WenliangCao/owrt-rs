#!/usr/bin/env python3
"""Serve the four test renderings with fixed public RPC responses on loopback.

No production CGI, router, credentials or network requests. The HTML comes from
cargo test graph::tests::export_browser_cases. See docs/reviews/homelab/graphs.md.
"""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import mimetypes
from pathlib import Path
import time
from urllib.parse import urlsplit


REVIEW = Path(__file__).resolve().parents[2] / "docs/reviews"
GRAPHS = json.loads((REVIEW / "luci-interface-graphs/inputs.json").read_text())
FLOWS = json.loads((REVIEW / "luci-connections/inputs.json").read_text())
ROOT = "/cgi-bin/luci/admin/"
VIEWS = ("bandwidth", "wireless", "load", "connections")
STATES = ("normal", "full", "empty", "one", "zero", "error", "slow", "list-error")


def history(mode, device, state):
    if state == "empty":
        return []
    if state in ("one", "zero"):
        return GRAPHS[state]
    if mode == "conntrack":
        return FLOWS["stats"]["root"]
    if mode == "load":
        return [[100, 0, 0, 0], [101, 112, 54, 42], [102, 88, 92, 66]]
    devices = GRAPHS[mode]
    if state != "full":
        return devices[device][0]
    # Same deterministic 330-row workload as decision 0062.
    k = list(devices).index(device) + 1
    if mode == "interface":
        return [[100 + j, 325*j*k % 45300, j, 503*j*k % 30200, 0] for j in range(330)]
    return [[100 + j, 13000*j*k % 880000, 155 + 17*j*k % 90, 155 + 11*j*k % 20]
            for j in range(330)]


def reply(request, state):
    _, obj, method, args = request["params"]
    if (obj, method) == ("luci", "getRealtimeStats"):
        data = {"result": history(args["mode"], args.get("device"), state)}
    elif (obj, method) == ("luci", "getConntrackList"):
        data = {"result": [] if state == "empty" else FLOWS["flows"]}
    else:
        data = {
            ("file", "read"): {"data": FLOWS["services"]},
            ("luci-rpc", "getDHCPLeases"): FLOWS["leases"],
            ("network.rrdns", "lookup"): FLOWS["dns"],
            ("luci-rpc", "getHostHints"): FLOWS["hints"],
            ("luci-rpc", "getNetworkDevices"): FLOWS["netdevs"],
        }[obj, method]
    status = [6] if state == "list-error" and method == "getConntrackList" else [0, data]
    return {"jsonrpc": "2.0", "id": request["id"], "result": status}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send(self, mime, body, code=200):
        self.send_response(code)
        self.send_header("Content-Type", mime)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        name = urlsplit(self.path).path
        if name == "/":
            menu = " ".join(f'<a href="{ROOT}status/realtime/{v}">{v}</a>' for v in VIEWS)
            return self.send("text/html", ("Graph fixture | " + menu).encode())
        item = self.server.assets.get(name)
        if item is None:
            return self.send_error(404)
        self.send(*item)

    def do_POST(self):
        if self.path != ROOT + "ubus":
            return self.send_error(404)
        try:
            size = int(self.headers.get("Content-Length", 0))
            if not 0 < size <= 65536:
                return self.send_error(413)
            request = json.loads(self.rfile.read(size))
            state = self.server.mode.read_text().strip() if self.server.mode.exists() else "normal"
            if state not in STATES:
                raise ValueError("unknown graph test case")
            if state == "error":
                return self.send("application/json", b"{}", 503)
            if state == "slow":
                time.sleep(3.2)
            if isinstance(request, list):
                result = [reply(row, state) for row in reversed(request)]
            else:
                result = reply(request, state)
        except (KeyError, ValueError, TypeError):
            return self.send_error(400)
        self.send("application/json", json.dumps(result).encode())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--port", type=int, default=18089)
    args = parser.parse_args()
    with ThreadingHTTPServer(("127.0.0.1", args.port), Handler) as server:
        server.mode = args.work / "graph-mode"
        server.assets = {
            ROOT + "status/realtime/" + v: ("text/html; charset=utf-8", (args.work / "cases" / v).read_bytes())
            for v in VIEWS
        }
        for root, names in [
            ("candidate/www/luci-static/rs", "console.css graph.css auto.css luci.js luci_bg.wasm"),
            ("guest/rom-v041/www/luci-static/bootstrap", "cascade.css mobile.css logo_48.png logo.svg"),
        ]:
            for name in names.split():
                file = args.work / root / name
                server.assets[f"/luci-static/{file.parent.name}/{name}"] = (
                    mimetypes.guess_type(name)[0], file.read_bytes())
        print(f"Graph fixture http://127.0.0.1:{args.port}/", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    main()
