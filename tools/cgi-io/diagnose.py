#!/usr/bin/env python3
"""Second, separate experiment for short requests and the actual HTTP relay."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess as sp
import tempfile

from build import HERE, REPO, build, check, sha
from verify import MULTI, Request, encoded, measure, multipart, pattern


def relay(out):
    data = pattern(131073)
    path = out / "target"
    (out / "payload").write_bytes(data)
    md5 = hashlib.md5(data, usedforsecurity=False).hexdigest()
    sha256 = hashlib.sha256(data).hexdigest()
    (out / "receipt").write_bytes(json.dumps(
        {"size": len(data), "checksum": md5, "sha256sum": sha256}, indent="\t").encode() + b"\n")
    (out / "usr/libexec").mkdir(parents=True)
    (out / "www/cgi-bin").mkdir(parents=True)
    for entry, payload in {"upload": multipart(path, data), "download": encoded(path=path),
                           "exec": encoded(command=str(out / "probe") + " exact"),
                           "backup": encoded()}.items():
        (out / "www/cgi-bin" / ("cgi-" + entry)).symlink_to("../../usr/libexec/cgi-io")
        (out / (entry + ".body")).write_bytes(payload)
    tree = out / "components/httpd"
    # Restore the product sources in the parent HTTP server's test copy.
    for path in ("cgi_io/mod.rs", "cgi_io/form.rs", "cgi_io/upload.rs"):
        (tree / "src" / path).write_bytes((REPO / "components/httpd/src" / path).read_bytes())
    tests = tree / "src/cgi.rs"
    head = tests.read_text().rstrip()
    check(head.endswith("}") and "mod tests {" in head, "relay test module moved")
    tests.write_text(head[:-1] + (HERE / "relay.rs").read_text() + "}\n")
    log = sp.check_output(["sh", REPO / "tools/cargo.sh", "test", "--locked", "--manifest-path",
                           tree / "Cargo.toml", "cgi::tests::isolated_cgi_relay", "--", "--exact"],
                          text=True, cwd=REPO)
    check("test result: ok. 1 passed; 0 failed;" in log, "relay not executed")
    return "C+Rust fixed POST, chunked PUT, download, backup, exec; Rust truncated POST preserved"


def diagnose(out):
    batch = 8
    up = Request("upload", multipart(out / "target", pattern(4096)), MULTI)
    blocks = {}
    for case, req in [("startup", Request("exec", b"")), ("upload", up), ("inline", up),
                      ("download", Request("download", encoded(path=out / "target"))),
                      ("backup", Request("backup", encoded())),
                      ("exec", Request("exec", encoded(command=str(out / "probe") + " exact")))]:
        pair = ("reread", "rust") if case == "inline" else ("c", "rust")
        blocks[case] = measure(out, req, pair, accepted=case != "startup", repeats=batch)
    return {"requests_per_trial": batch, "blocks": blocks, "relay": relay(out)}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source", type=Path, required=True)
    p.add_argument("--busybox", type=Path, required=True)
    a = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="cgi-io-", dir="/tmp") as work:
        root = Path(work)
        build(root, a.source.resolve(), a.busybox.resolve(), root / "extra", metered=False)
        result = diagnose(root)
        result["host_busybox_sha256"] = sha(a.busybox)
        print(json.dumps(result, indent=2))
