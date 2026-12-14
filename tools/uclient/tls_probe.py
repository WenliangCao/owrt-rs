#!/usr/bin/env python3
"""Locate (do not average away) the original TLS wall-time regression.

Build isolated, temporary variants from the pre-fix tree. Only this fixture
changes the test server's TCP option. The ABBA benchmark remains unchanged.
"""

import argparse
import json
from pathlib import Path
import shutil
import socket
import ssl
import subprocess as sp
import tempfile
from time import monotonic_ns

from fixture import certificates, receive, reply, require

ROOT = Path(__file__).resolve().parents[2]
TREE = "3b34c95ffac4852a170b2d40a3c48af0b70715a8"
VECTORS = {
    "Socket": "self.wait_io(POLLOUT, |stream| stream.write_vectored(bufs))",
    "Wire": "match self { Self::Tcp(s) => s.write_vectored(bufs), Self::Secure(s) => s.write_vectored(bufs) }",
}


def builds(work):
    data = sp.check_output(
        ["git", "archive", TREE, "components/platform", "components/ubus", "components/uclient"],
        cwd=ROOT,
    )
    sp.run(["tar", "-xf", "-"], input=data, cwd=work, check=True)
    src = work / "components/uclient/src/connect.rs"
    original = src.read_text()
    out = {}
    for mode in ["original", "nodelay", "vectors", "both"]:
        text = original
        if mode in ["vectors", "both"]:
            for ty, body in VECTORS.items():
                stem = f"impl Write for {ty} {{"
                require(text.count(stem) == 1, "write seam")
                text = text.replace(
                    stem,
                    stem
                    + """
                    fn write_vectored(&mut self, bufs: &[io::IoSlice<'_>]) -> io::Result<usize> {
                        """
                    + body
                    + """
                    }
                """,
                )
        if mode in ["nodelay", "both"]:
            seam = "let mut connection = tls.connection(host, proxy)?;"
            require(text.count(seam) == 1, "socket seam")
            text = text.replace(seam, "self.socket().stream.set_nodelay(true)?;\n" + seam)
        src.write_text(text)
        sp.run(
            [
                "sh",
                ROOT / "tools/cargo.sh",
                "build",
                "--locked",
                "--release",
                "--manifest-path",
                "components/uclient/Cargo.toml",
            ],
            cwd=work,
            check=True,
        )
        out[mode] = work / mode
        shutil.copy(work / "components/uclient/target/release/uclient-fetch", out[mode])
    return out


def measure(binary, context, nodelay, work, body):
    data = reply(body)
    with socket.socket() as sock, tempfile.TemporaryFile(dir=work) as out:
        sock.bind(("127.0.0.1", 0))
        sock.listen(1)
        sock.settimeout(8)
        url = f"https://localhost:{sock.getsockname()[1]}/measure"
        times = [monotonic_ns()]
        with sp.Popen(
            ["wget", "-qO-", "--ca-certificate", work / "pki/ca.crt", url],
            executable=binary,
            env={"LC_ALL": "C"},
            stdin=sp.DEVNULL,
            stdout=out,
            stderr=sp.PIPE,
        ) as proc:
            try:
                raw, _ = sock.accept()
                times.append(monotonic_ns())
                raw.settimeout(8)
                raw.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, int(nodelay))
                with raw, context.wrap_socket(raw, server_side=True) as peer:
                    times.append(monotonic_ns())
                    with peer.makefile("rb") as reader:
                        req = receive(reader)
                    times.append(monotonic_ns())
                    require(req.method == b"GET" and req.path == b"/measure", "wrong request")
                    peer.sendall(data)
                    times.append(monotonic_ns())
                    try:
                        peer.unwrap().close()
                    except OSError:
                        pass
                require(proc.wait(timeout=8) == 0, "transfer failed")
                times.append(monotonic_ns())
                out.seek(0)
                require(out.read() == body, "wrong contents")
                return [(b - a) // 1000 for a, b in zip(times, times[1:])]
            finally:
                if proc.poll() is None:
                    proc.kill()


def run(work, control):
    binaries = {"control": control, **builds(work)}
    context, _, _ = certificates(work / "pki")
    context.maximum_version = context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.set_ciphers("ECDHE-RSA-AES128-GCM-SHA256")
    results = {}
    for size in [4096, 4194304]:
        body = bytes(range(256)) * (size // 256)
        for option in [False, True]:
            label = f"bytes={size} server_nodelay={int(option)}"
            rows = results[label] = {k: [] for k in binaries}
            for repeat in range(5):
                order = list(binaries)
                for name in order[repeat:] + order[:repeat]:
                    rows[name].append(measure(binaries[name], context, option, work, body))
    return dict(
        pre_fix_tree=TREE,
        intervals_us=["spawn_to_accept", "handshake", "request", "server_send", "drain_close_wait"],
        results=results,
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--control", type=Path, required=True)
    a = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="tls-probe-") as tmp:
        print(json.dumps(run(Path(tmp), a.control.resolve()), separators=(",", ":")))
