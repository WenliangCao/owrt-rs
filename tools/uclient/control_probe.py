#!/usr/bin/env python3
"""Replay host C certificate diagnostics. Counts are not an acceptance threshold."""

import argparse
from hashlib import sha256
import json
from pathlib import Path
import ssl
import subprocess as sp
import tempfile
from differential import early_c_rejection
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


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--control", type=Path, required=True)
    opt = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="tls-control-") as tmp:
        print(json.dumps(replay(opt.control.resolve(), Path(tmp)), separators=(",", ":")))
