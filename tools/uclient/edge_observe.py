#!/usr/bin/env python3
"""Exercise the actual SDK executables against a held TLS record on loopback.
No timing comparisons: the server waits for a guest hint or a fixed timeout.
"""

import argparse
from pathlib import Path
import re
import tempfile
import threading
import json
import subprocess as sp
from fixture import certificates, serve, reply, require

ROOT = Path(__file__).resolve().parents[2]


def probe(work, qemu, image, before):
    cert, _, _ = certificates(work / "pki")
    counts = {}
    common = ROOT / "components/uclient"
    for label, component, name in [
        ("shared", common / "shared", "httpd-rs"),
        ("separate", common, "uclient-fetch"),
    ]:
        exe = component / "target/aarch64-unknown-linux-musl/release" / name
        stats = counts[label] = {}
        for case in ["plain", "small", "chunked", "fixed"]:
            tls = case != "plain"
            body = bytes(range(256)) * (16 if case == "small" else 1024)
            if case == "chunked":
                data = (
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
                    + b"40000\r\n"
                    + body
                    + b"\r\n0\r\n\r\n"
                )
            else:
                data = reply(body)
            hint = threading.Event()

            def send(peer):
                peer.sendall(data[:-32])
                hint.wait(4 if case == "fixed" else 0.15)
                peer.sendall(data[-32:])

            with serve(lambda req: send, tls=cert if tls else None) as server:
                base = server.base.replace("127.0.0.1", "localhost") + "/end"
                out = work / "recv"
                cmd = [
                    qemu,
                    "-L",
                    image,
                    "-0",
                    "wget",
                    "-strace",
                    exe,
                    "--ca-certificate",
                    work / "pki/ca.crt",
                    "-q",
                    base,
                    "-O",
                    out,
                ]
                with sp.Popen(
                    cmd, stdin=sp.DEVNULL, stderr=sp.PIPE, stdout=sp.DEVNULL, env={"LC_ALL": "C"}
                ) as proc:
                    rows = []

                    def drain():
                        for line in proc.stderr:
                            if b"setsockopt" in line:
                                # Keep the meaningful syscall result, not a
                                # PID, descriptor number or guest pointer.
                                success = re.search(
                                    rb"setsockopt\(\d+,6,12,[^,]+,(?:4|0x4)\)\s*=\s*0\s*$",
                                    line,
                                )
                                rows.append("TCP_QUICKACK=0" if success else "unexpected")
                                if success:
                                    hint.set()

                    reader = threading.Thread(target=drain, daemon=True)
                    reader.start()
                    try:
                        rc = proc.wait(timeout=15)
                    except sp.TimeoutExpired:
                        proc.kill()
                        raise
                    finally:
                        reader.join(2)
                    require(not reader.is_alive(), "trace reader did not finish")
                require(
                    len(server.log) == 1
                    and server.log[0].path == b"/end"
                    and rc == 0
                    and out.read_bytes() == body,
                    case,
                )
                expected = ["TCP_QUICKACK=0"] if not before and case == "fixed" else []
                require(rows == expected, (label, case, rows, expected))
                stats[case] = rows
    return counts


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--qemu", type=Path, required=True)
    p.add_argument("--root", type=Path, required=True)
    p.add_argument("--before", action="store_true", help="expect the pre-hint control binaries")
    a = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="ack-observe-") as tmp:
        print(json.dumps(probe(Path(tmp), a.qemu.resolve(), a.root.resolve(), a.before), indent=2))
