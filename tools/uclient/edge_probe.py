#!/usr/bin/env python3
"""Non-production variants: do not infer a WAN policy from one loopback MTU.
Compare a single optional Linux ACK hint after at most one threshold crossing.
"""

import argparse
import json
from pathlib import Path
import tempfile
import shutil
import ssl
import subprocess as sp
import body_tail
from tail_probe import ROOT, TREE
from fixture import certificates


def build(work, held_out):
    data = sp.check_output(
        ["git", "archive", TREE, "components/platform", "components/ubus", "components/uclient"],
        cwd=ROOT,
    )
    sp.run(["tar", "-xf", "-"], input=data, cwd=work, check=True)
    lib = work / "components/uclient"
    socket = lib / "src/connect.rs"
    decoder = lib / "src/response.rs"
    a, b = socket.read_text(), decoder.read_text()
    programs = {}
    for count in (0, 4) if held_out else (0, 1, 2, 4):
        if count:
            out = a.replace(
                "observer: Option<Observer>,", "ack_hint: bool,\n    observer: Option<Observer>,"
            ).replace("observer: None,", "ack_hint: false,\n            observer: None,")
            hook = "Err(e) if e.kind() == ErrorKind::WouldBlock => {"
            if out.count(hook) != 1:
                raise ValueError("poll hook changed")
            out = out.replace(
                hook,
                hook
                + """
                    if events == POLLIN && std::mem::take(&mut self.ack_hint) {
                        use std::os::linux::net::TcpStreamExt;
                        let _ = self.stream.set_quickack(true);
                    }""",
            )
            seam = "pub(crate) fn start_body(&mut self) {"
            if out.count(seam) != 1:
                raise ValueError("TLS ownership changed")
            out = out.replace(
                seam,
                """pub(crate) fn arm_tail(&mut self) {
        if let Self::Secure(s) = self {
            s.sock.socket().ack_hint = true;
        }
    }

    """
                + seam,
            )
            call = "self.body.input.delivered(n);"
            if b.count(call) != 1:
                raise ValueError("consumer hook changed")
            update = b.replace(
                call,
                call
                + """
            if let State::Fixed(left) = self.body.state
                && left <= LIMIT
                && left + n as u64 > LIMIT
            {
                self.body.input.arm_tail();
            }""".replace("LIMIT", str(count * 16384)),
            )
            socket.write_text(out)
            decoder.write_text(update)
        sp.run(
            [
                "sh",
                ROOT / "tools/cargo.sh",
                "build",
                "--locked",
                "--release",
                "--manifest-path",
                lib / "Cargo.toml",
            ],
            cwd=work,
            check=True,
        )
        path = work / str(count)
        shutil.copy(lib / "target/release/uclient-fetch", path)
        programs["boundary_" + str(count)] = path
    return programs


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument(
        "--held-out",
        action="store_true",
        help="Only unmodified and 64 KiB; vary sizes and TLS version",
    )
    held_out = p.parse_args().held_out
    with tempfile.TemporaryDirectory(prefix="ack-edge-") as tmp:
        work = Path(tmp)
        programs = build(work, held_out)
        context, _, _ = certificates(work / "pki")
        context.set_ciphers("ECDHE-RSA-AES128-GCM-SHA256")
        context.maximum_version = context.minimum_version = ssl.TLSVersion.TLSv1_2
        if not held_out:
            results = body_tail.exercise(work, programs, context)
        else:
            results = {}
            # Independent of the exact 4 MiB payload used for discovery.
            # Keep multiples of 16 KiB for the paired alignment fixture.
            for version, size in [(2, 262144), (2, 2097152), (3, 4194304), (3, 8388608)]:
                if version == 3:
                    context.maximum_version = context.minimum_version = ssl.TLSVersion.TLSv1_3
                body_tail.LARGE = bytes(range(256)) * (size // 256)
                results[f"tls1.{version} bytes={size}"] = body_tail.exercise(
                    work, programs, context, f"TLSv1.{version}"
                )
        print(json.dumps(dict(pre_decision_tree=TREE, **results), separators=(",", ":")))
