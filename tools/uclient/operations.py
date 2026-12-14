#!/usr/bin/env python3
"""Exercise the actual Linux entrypoints under bounded process and I/O faults."""

import argparse
import json
import os
from pathlib import Path
import signal
import socket
import subprocess as sp
import tempfile
import threading
import time

from fixture import certificates, reply, require, serve

ROOT = Path(__file__).resolve().parents[2] / "components/uclient"
ENV = {"LC_ALL": "C"}
ENTITY = bytes(range(256)) * 259


def execute(command, *, status, **kwargs):
    result = sp.run(command, env=ENV, stdin=sp.DEVNULL, stderr=sp.PIPE, timeout=15, **kwargs)
    require(
        result.returncode == status, (command[0], status, result.returncode, result.stderr[:180])
    )
    return result.stdout


def exercise(wget, work):
    result = {}
    with serve(lambda req: reply()) as srv:
        # Force short-lived sockets and per-file ownership through more
        # operations than the process could sustain if one leaked each time.
        urls = [f"{srv.base}/{i}" for i in range(64)]
        limit = ["prlimit", "--nofile=24:24", "--", *wget]
        execute([*limit, "-q", *urls], cwd=work, status=0, stdout=sp.PIPE)
        require(
            len(srv.log) == len(urls)
            and all((work / str(i)).read_bytes() == b"ok" for i in range(len(urls))),
            "descriptor release",
        )
        result["sequential_files_at_nofile_24"] = len(urls)
        r, w = os.pipe()
        os.close(r)
        with os.fdopen(w, "wb") as writer:
            execute([*wget, "-qO-", urls[0]], status=2, stdout=writer)
        result["broken_pipe_exit"] = 2
        # No process-wide RLIMIT or signal changes in the test runner.
        # Read-only directory as an input fails after successful open.
        execute([*wget, "-qO-", "--post-file", work, urls[0]], status=4, stdout=sp.PIPE)
        result["upload_read_error_exit"] = 4

    path = work / "stable"
    for status, content in [(200, b"ok"), (206, b"two"), (416, b"")]:

        def replace(req):
            require(req.get(b"Range") == b"bytes=3-", "missing original offset")
            temp = work / "other"
            temp.write_bytes(b"new")
            temp.replace(path)
            fields = {
                200: b"",
                206: b"Content-Range: bytes 3-5/6\r\n",
                416: b"Content-Range: bytes */3\r\n",
            }
            return reply(content, status, fields[status])

        path.write_bytes(b"old")
        with serve(replace) as srv:
            execute([*wget, "-qcO", path, srv.base + "/file"], status=8, stdout=sp.PIPE)
            require(
                path.read_bytes() == b"new" and len(srv.log) == 1, "stale identity was accepted"
            )
        result[f"replaced_before_{status}"] = True

    ready, closed = threading.Event(), threading.Event()

    def partial(peer):
        peer.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\nhalf")
        ready.set()
        if peer.recv(1) == b"":
            closed.set()

    with serve(lambda req: partial) as srv:
        partial_file = work / "part"
        with sp.Popen(
            [*wget, "-qO", partial_file, srv.base + "/part"],
            env=ENV,
            stdin=sp.DEVNULL,
            stdout=sp.DEVNULL,
            stderr=sp.PIPE,
        ) as child:
            try:
                require(ready.wait(8), "never reached body")
                deadline = time.monotonic() + 6
                while not (partial_file.exists() and partial_file.stat().st_size == 4):
                    require(
                        child.poll() is None and time.monotonic() < deadline, "no incremental write"
                    )
                    closed.wait(0.01)
                child.terminate()
                require(
                    child.wait(timeout=5) in (-signal.SIGTERM, 128 + signal.SIGTERM), "signal exit"
                )
                require(
                    closed.wait(5) and partial_file.read_bytes() == b"half", "cancellation cleanup"
                )
            finally:
                if child.poll() is None:
                    child.kill()
        result["signal_after_four_bytes"] = True
    return result


def same_elf(server, wget, work):
    # Bind only ephemeral loopback sockets. Do not depend on host CGI,
    # credentials, /etc/httpd.conf, or the real ubus side of the server.
    pki = work / "pki"
    certificates(pki)
    # The existing uhttpd consumes one DER leaf and a DER private key.
    # Trust its direct issuer; the separate parity fixture tests chains.
    sp.run(
        ["openssl", "x509", "-in", "leaf.crt", "-outform", "DER", "-out", "leaf.der"],
        cwd=pki,
        check=True,
    )
    sp.run(
        [
            "openssl",
            "pkcs8",
            "-topk8",
            "-nocrypt",
            "-in",
            "leaf.key",
            "-outform",
            "DER",
            "-out",
            "key.der",
        ],
        cwd=pki,
        check=True,
    )
    docroot = work / "www"
    docroot.mkdir()
    (docroot / "proof").write_bytes(ENTITY)
    config = work / "empty.conf"
    config.touch()
    with socket.socket() as a, socket.socket() as b:
        a.bind(("127.0.0.1", 0))
        b.bind(("127.0.0.1", 0))
        http, https = a.getsockname(), b.getsockname()
    args = [
        *server,
        "-f",
        "-h",
        docroot,
        "-c",
        config,
        "-p",
        "%s:%d" % http,
        "-s",
        "%s:%d" % https,
        "-C",
        pki / "leaf.der",
        "-K",
        pki / "key.der",
    ]
    with sp.Popen(args, env=ENV, stdin=sp.DEVNULL, stdout=sp.DEVNULL, stderr=sp.PIPE) as child:
        try:
            deadline = time.monotonic() + 6
            while True:
                if child.poll() is not None:
                    raise RuntimeError(child.stderr.read()[:300])
                try:
                    with socket.create_connection(http, timeout=0.3):
                        break
                except OSError:
                    require(time.monotonic() < deadline, "local listener not ready")
            for url in [f"http://127.0.0.1:{http[1]}/proof", f"https://localhost:{https[1]}/proof"]:
                output = execute(
                    [*wget, "-qO-", "--ca-certificate", pki / "intermediate.crt", url],
                    status=0,
                    stdout=sp.PIPE,
                )
                require(output == ENTITY and child.poll() is None, "client/server ELF isolation")
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=5)
                except sp.TimeoutExpired:
                    child.kill()
    return len(ENTITY)


def run(qemu):
    table = {}
    for layout, program in [("standalone", "uclient-fetch"), ("shared", "httpd-rs")]:
        for which, guest in [("host", False), ("guest", True)]:
            with tempfile.TemporaryDirectory(prefix="entry-") as d:
                work = Path(d)
                build = ROOT / "shared" if layout == "shared" else ROOT
                target = build / "target"
                if guest:
                    target = target / "aarch64-unknown-linux-musl"
                elf = target / "release" / program

                def command(name):
                    link = work / name
                    link.symlink_to(elf)
                    return [qemu, "-0", name, link] if guest else [link]

                wget = command("wget")
                result = exercise(wget, work)
                if layout == "shared":
                    result["separate_process_get_bytes_each_http_https"] = same_elf(
                        command("uhttpd"), wget, work
                    )
                table[layout + "_" + which] = result
    return table


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--qemu", type=Path, required=True)
    print(json.dumps(run(p.parse_args().qemu.resolve()), indent=2))
