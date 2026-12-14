#!/usr/bin/env python3
"""Independent TLS body tail diagnostic, not part of the ABBA timing gate."""

import argparse
import json
from pathlib import Path
import socket
import ssl
import subprocess as sp
import tempfile
from time import monotonic_ns
from threading import Event

from fixture import certificates, reply, require, serve

ROOT = Path(__file__).resolve().parents[2]
LARGE = bytes(range(256)) * 16384


def exercise(work, programs, cert, version="TLSv1.2"):
    result = {}
    out = work / "download"
    # Change just the *tail* of the last TLS write: exact 16 KiB record
    # multiple vs one small fragment on top. Check the actual total.
    aligned = LARGE[: -(len(reply(LARGE)) - len(LARGE))]
    require(len(reply(aligned)) == len(LARGE), "record boundary")
    for named, body in [("standard", LARGE), ("aligned", aligned)]:
        data = reply(body)
        for option in [False, True]:
            stamps = []
            sent = Event()

            def send(peer):
                peer.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, int(option))
                require(peer.version() == version, "TLS version")
                stamps.append(monotonic_ns())
                peer.sendall(data)
                stamps.append(monotonic_ns())
                sent.set()

            with serve(lambda req: send, tls=cert) as server:
                base = server.base.replace("127.0.0.1", "localhost") + "/tail"

                def sample(binary, output):
                    stamps.clear()
                    sent.clear()
                    start = monotonic_ns()
                    proc = sp.run(
                        ["wget", "--ca-certificate", work / "pki/ca.crt", "-q", base, "-O", output],
                        executable=binary,
                        env={"LC_ALL": "C"},
                        stdin=sp.DEVNULL,
                        stdout=sp.DEVNULL,
                        stderr=sp.PIPE,
                        timeout=15,
                    )
                    end = monotonic_ns()
                    require(proc.returncode == 0 and len(server.log) == 1, "transfer failed")
                    req = server.log.pop()
                    require(req.method == b"GET" and req.path == b"/tail", "request changed")
                    # A fast reader can exit before the sender regains the GIL.
                    # Retain the original signed offset, never charge this wait
                    # to the child, and don't race the next repetition.
                    require(sent.wait(2) and len(stamps) == 2, "server did not send")
                    if output == out:
                        require(out.read_bytes() == body, "wrong bytes")
                    a, b = stamps
                    return [(a - start) // 1000, (b - a) // 1000, (end - b) // 1000]

                for exe in programs.values():
                    sample(exe, out)
                for sink, name in [(out, "file"), ("/dev/null", "null")]:
                    label = f"{named} nodelay={int(option)} sink={name}"
                    rows = result[label] = {k: [] for k in programs}
                    keys = list(programs)
                    for n in range(7):
                        at = n % len(keys)
                        for k in keys[at:] + keys[:at]:
                            rows[k].append(sample(programs[k], sink))
    return dict(intervals_us=["spawn_to_response", "server_send", "drain_close"], results=result)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--control", type=Path, required=True)
    args = p.parse_args()
    client = ROOT / "components/uclient"
    programs = {
        "C": args.control.resolve(),
        "shared": client / "shared/target/release/httpd-rs",
        "separate": client / "target/release/uclient-fetch",
    }
    with tempfile.TemporaryDirectory(prefix="body-tail-") as tmp:
        work = Path(tmp)
        context, _, _ = certificates(work / "pki")
        context.maximum_version = context.minimum_version = ssl.TLSVersion.TLSv1_2
        context.set_ciphers("ECDHE-RSA-AES128-GCM-SHA256")
        print(json.dumps(exercise(work, programs, context), separators=(",", ":")))
