#!/usr/bin/env python3
"""Replay C certificate diagnostics. Counts are not an acceptance threshold."""

import argparse
from hashlib import sha256
import json
from pathlib import Path
import ssl
import subprocess as sp
import tempfile
from differential import Matrix, STOCK_SHA, early_c_rejection
from fixture import certificates, require, serve, reply


def replay(control, root):
    trusted, expired, missing = certificates(root / "pki")
    ca = "--ca-certificate=" + str(root / "pki/ca.crt")
    result = {
        "control_sha256": sha256(control.read_bytes()).hexdigest(),
        "openssl": ssl.OPENSSL_VERSION,
        "cases": {},
    }
    for ver in (ssl.TLSVersion.TLSv1_2, ssl.TLSVersion.TLSv1_3):
        for name, context in [
            ("tls-chain", trusted),
            ("tls-expired", expired),
            ("tls-missing-intermediate", missing),
        ]:
            context.maximum_version = context.minimum_version = ver
            statuses = []
            with serve(lambda req: reply(b"unexpected"), tls=context) as server:
                url = server.base.replace("127.0.0.1", "localhost") + "/ok"
                args = (
                    ["wget", "-q", url, "-O", "-"]
                    if name == "tls-chain"
                    else ["uclient-fetch", "-qO-", ca, url]
                )
                for _ in range(80):
                    proc = sp.run(
                        args,
                        executable=control,
                        cwd=root,
                        env={"LC_ALL": "C"},
                        input=b"",
                        capture_output=True,
                        timeout=12,
                    )
                    require(
                        proc.returncode == 5 or early_c_rejection(name, "control", False, 5, proc),
                        (name, proc.returncode, proc.stderr[:200]),
                    )
                    require(not proc.stdout and not server.log, "unexpected HTTP data")
                    statuses.append(proc.returncode)
            require(
                not server.log and list(root.iterdir()) == [root / "pki"],
                "unexpected request or file",
            )
            result["cases"][ver.name + " " + name] = dict(exit=statuses, requests=len(server.log))
    return result


def replay_guest(release, qemu, native, work):
    """Repeat the production gate, not a status-only subprocess check."""
    stock = release / "bin/uclient-fetch"
    require(sha256(stock.read_bytes()).hexdigest() == STOCK_SHA, "wrong control")
    trusted, expired, missing = certificates(work / "pki")
    trusted.maximum_version = ssl.TLSVersion.TLSv1_2
    ca = "--ca-certificate=" + str(work / "pki/ca.crt")
    cases = {}
    for name, context in [
        ("tls-missing-intermediate", missing),
        ("tls-expired", expired),
        ("tls-chain", trusted),
    ]:
        events = []
        with serve(lambda req: reply(b"unexpected"), tls=context) as server:
            url = server.base.replace("127.0.0.1", "localhost") + "/ok"
            entry, args = (
                ("wget", ["-q", url, "-O", "-"])
                if name == "tls-chain"
                else ("uclient-fetch", ["-qO-", ca, url])
            )
            for n in range(120):
                matrix = Matrix(stock, native, work, qemu, release)
                matrix.case(name, args, entry=entry, peers=[server], status=5, count=0)
                for event in matrix.early_rejections:
                    events.append(dict(iteration=n + 1, **event))
        require(not server.log, "unexpected HTTP data")
        cases[name] = dict(pairs=120, requests=0, early_c=events)
    return dict(
        control_sha256=STOCK_SHA, native_sha256=sha256(native.read_bytes()).hexdigest(), cases=cases
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    source = p.add_mutually_exclusive_group(required=True)
    source.add_argument("--control", type=Path)
    source.add_argument("--root", type=Path)
    p.add_argument("--qemu", type=Path)
    p.add_argument("--native", type=Path)
    opt = p.parse_args()
    if not (bool(opt.root) == bool(opt.qemu) == bool(opt.native)):
        p.error("use --control or --root with --qemu and --native")
    with tempfile.TemporaryDirectory(prefix="tls-control-") as tmp:
        result = (
            replay_guest(opt.root.resolve(), opt.qemu.resolve(), opt.native, Path(tmp))
            if opt.root
            else replay(opt.control.resolve(), Path(tmp))
        )
        print(json.dumps(result, separators=(",", ":")))
