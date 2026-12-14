#!/usr/bin/env python3
"""Try to falsify the Linux delayed-ACK explanation on a private loopback.

Build variants only in a temporary directory, pinned before that decision.
Use the same server, body and probes as body_tail.py. These are diagnostics,
not ABBA and not an estimate of appliance performance.
"""

import argparse
import json
from pathlib import Path
import shutil
import ssl
import subprocess as sp
import tempfile

from body_tail import exercise, ROOT
from fixture import certificates, require

TREE = "93a22d8d906c5866717c535b15d7ab0a1cbd6fb1"
EAGER = """if events == POLLIN {
                        use std::os::linux::net::TcpStreamExt;
                        let _ = self.stream.set_quickack(true);
                    }"""
TARGETED = """// One Linux ACK hint, when a known long TLS body
            // crosses to its last record. Never depend on its success.
            if let State::Fixed(left) = self.body.state
                && left <= crate::WINDOW as u64
                && left + n as u64 > crate::WINDOW as u64
            {
                self.body.input.tail();
            }"""
TAIL = """pub(crate) fn tail(&mut self) {
        use std::os::linux::net::TcpStreamExt;
        if let Self::Secure(s) = self {
            let _ = s.sock.socket().stream.set_quickack(true);
        }
    }

    """


def variants(work):
    data = sp.check_output(
        ["git", "archive", TREE, "components/platform", "components/ubus", "components/uclient"],
        cwd=ROOT,
    )
    sp.run(["tar", "-xf", "-"], input=data, cwd=work, check=True)
    lib = work / "components/uclient"
    socket = lib / "src/connect.rs"
    decoder = lib / "src/response.rs"
    a, b = socket.read_text(), decoder.read_text()
    original = "Err(e) if e.kind() == ErrorKind::WouldBlock => {"
    caller = "self.body.input.delivered(n);"
    seam = "pub(crate) fn start_body(&mut self) {"
    require(a.count(original) == a.count(seam) == b.count(caller) == 1, "incorrect prototype seam")
    programs = {}
    for mode in ["borrow", "eager", "targeted"]:
        if mode == "eager":
            socket.write_text(a.replace(original, original + "\n                    " + EAGER))
        if mode == "targeted":
            socket.write_text(a.replace(seam, TAIL + seam))
            decoder.write_text(b.replace(caller, caller + "\n            " + TARGETED))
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
        path = work / mode
        shutil.copy(lib / "target/release/uclient-fetch", path)
        programs[mode] = path
    return programs


if __name__ == "__main__":
    argparse.ArgumentParser(description=__doc__).parse_args()
    with tempfile.TemporaryDirectory(prefix="ack-probe-") as tmp:
        work = Path(tmp)
        programs = variants(work)
        context, _, _ = certificates(work / "pki")
        context.maximum_version = context.minimum_version = ssl.TLSVersion.TLSv1_2
        context.set_ciphers("ECDHE-RSA-AES128-GCM-SHA256")
        results = exercise(work, programs, context)
        print(json.dumps(dict(pre_decision_tree=TREE, **results), separators=(",", ":")))
