"""Read-only guest integration with a synthetic one-package loopback feed.

The SDK add/del checks are separate and have no repositories at all.
Only this fixture permits the real *guest* package query to invoke wget,
and only for one exact local address. No firmware or upgrade action.
"""

import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess as sp
import sys
import tempfile

from package import ARCH, LINK, NAME, REPO, TARGET, VERSION, require, sha

sys.path.insert(0, str(REPO / "tools/uclient"))
from fixture import certificates, reply, serve  # noqa: E402

OWUT = "851ed831fe04db196379c5535d9f85802744cbafdfd4039fc53d7b8e2b728cad"
APK = "8e248863f4e5e9c828ee00942476946de9131a46bc1cb14178ad5c8d35d3eca5"
SYSUPGRADE = "a24e6fec8f95643736e2b67844621f72e5f57339c5a3cfc07541f750f09d1c29"


def binding(root, qemu, directory, origin):
    """Run the exact owut HTTP functions in the shipped VM. No owut main."""
    source = root / "usr/bin/owut"
    require(sha(source) == OWUT, "unexpected caller")
    text = source.read_text()
    program = text[text.index("let NAME") : text.index("import * as mod_ubus")]
    program += """
function ignore() {}
function fail(message) { warn(message); exit(1); }
const L = { log: ignore, wrn: fail, err: fail, die: fail, bug: fail };
const dl_stats = { log: ignore };
const options = { keep: false, progress_size: 0 };
const tmp = {};
"""
    program += text[
        text.index("function _get_ca_files()") : text.index("function read_tmp_file(file)")
    ]
    program += """
uloop.init();
let results = [];
let i = 0;
for (let path in ["one", "head", "post", "redirect"]) {
    let params = path == "post" ? { json_data: "{}" } : { type: path == "head" ? "HEAD" : "GET" };
    let response = _request(ARGV[0]+"/"+path, ARGV[1]+"/"+path, params);
    push(results, [response.status, response.type, response.headers.content_read]);
}
_del_uclient();
print(sprintf("%J", results));
"""
    script = directory / "contract.uc"
    script.write_text(program)
    proc = sp.run(
        [qemu, "-L", root, root / "usr/bin/ucode", "-S", script, origin, directory],
        env={"LC_ALL": "C"},
        input=b"",
        capture_output=True,
        timeout=15,
        cwd=directory,
    )
    require(proc.returncode == 0, f"ucode consumer: {proc.stderr[:500]!r}")
    expected = [
        [200, method, 0 if method == "HEAD" else 2] for method in ["GET", "HEAD", "POST", "GET"]
    ]
    require(json.loads(proc.stdout) == expected, f"owut response projection: {proc.stdout}")
    for path in ["one", "head", "post", "redirect"]:
        require((directory / path).read_bytes() == (b"" if path == "head" else b"ok"), path)


def query(root, qemu, directory, origin, *, trust):
    require(sha(root / "usr/bin/apk") == APK, "unexpected apk")
    require(os.readlink(root / LINK) == "/" + TARGET, "wrong wget provider")
    url = origin + "/Packages.adb"
    # No binfmt assumption. This PATH shim is the sole QEMU exec boundary:
    # record the real apk arguments, limit the endpoint, then run that ELF.
    shim = directory / "wget"
    marker = directory / "invoked"
    marker.unlink(missing_ok=True)

    def quote(v):
        return shlex.quote(str(v))

    shim.write_text(f"""#!/bin/sh
set -eu
printf '%s\\n' "$@" >>{quote(marker)}
[ "$#" = 6 ] && [ "$4" = {quote(url)} ] || exit 4
exec {quote(qemu)} -L {quote(root)} -0 /usr/bin/wget {quote(root / TARGET)} "$@"
""")
    shim.chmod(0o700)
    proc = sp.run(
        [
            qemu,
            "-L",
            root,
            root / "usr/bin/apk",
            "--root",
            root,
            "--arch",
            ARCH,
            "--repositories-file",
            "/dev/null",
            "--no-cache",
            "--no-logfile",
            "--timeout",
            "7",
            "--repository",
            url,
            "--keys-dir",
            directory / ("keys" if trust else "empty"),
            "query",
            "--from",
            "repositories",
            "--fields",
            "name,version",
            "--format",
            "json",
            NAME,
        ],
        cwd=directory,
        env={"PATH": str(directory), "LC_ALL": "C"},
        input=b"",
        capture_output=True,
        timeout=15,
    )
    if trust:
        require(
            proc.returncode == 0
            and not proc.stderr
            and json.loads(proc.stdout) == [{"name": NAME, "version": VERSION}],
            f"guest apk query: {proc.stdout[:200]!r}, {proc.stderr[:320]!r}",
        )
    else:
        require(
            # apk query reports success even when a repository is skipped!
            # Assert both the reason and the absence of its package.
            proc.returncode == 0
            and json.loads(proc.stdout) == []
            and b"UNTRUSTED signature" in proc.stderr,
            f"guest apk without key: {proc.returncode} {proc.stdout[:200]!r}, {proc.stderr[:320]!r}",
        )
    require(
        marker.read_text().splitlines() == ["-q", "-T", "7", url, "-O", "-"],
        "apk argument contract or invocation count",
    )


def retrieval(root, qemu, directory, origin):
    # Replay only the two actual wget argument boundaries, with a private
    # destination and a benign text fixture. Never execute the caller.
    source = root / "sbin/sysupgrade"
    require(
        sha(source) == SYSUPGRADE
        and 'wget -O/tmp/sysupgrade.img "$IMAGE" || exit 1' in source.read_text(),
        "unexpected retrieval command",
    )
    output = directory / "payload"
    for path, code in [("/complete", 0), ("/missing", 8)]:
        result = sp.run(
            [qemu, "-L", root, "-0", "wget", root / TARGET, "-O" + str(output), origin + path],
            cwd=directory,
            env={"LC_ALL": "C"},
            input=b"",
            capture_output=True,
            timeout=15,
        )
        require(
            result.returncode == code and not result.stdout and output.read_bytes() == b"example",
            f"retrieval contract: {result.returncode} {result.stderr[:160]!r}",
        )


def verify(host, root, qemu, work, package):
    with tempfile.TemporaryDirectory(dir=work) as tmp:
        directory = Path(tmp)
        ca = root / "etc/ssl/certs/owrt-test.crt"
        require(
            not ca.is_symlink() and not ca.exists() and ca.resolve().is_relative_to(root),
            "refusing to alter existing trust store",
        )
        # Isolated fixture signing key, never the owner's or distribution's.
        # mkndx may read the unsigned input; the guest may only trust its
        # signed index via the isolated public key, not --allow-untrusted.
        (directory / "keys").mkdir()
        (directory / "empty").mkdir()
        sp.run(
            ["openssl", "genrsa", "-out", "feed.pem", "2048"],
            cwd=directory,
            check=True,
            stdout=sp.DEVNULL,
            stderr=sp.PIPE,
        )
        sp.run(
            ["openssl", "rsa", "-in", "feed.pem", "-pubout", "-out", "keys/feed.pem.pub"],
            cwd=directory,
            check=True,
            stdout=sp.DEVNULL,
            stderr=sp.PIPE,
        )
        index = directory / "Packages.adb"
        sp.run(
            [
                host / "bin/apk",
                "--repositories-file",
                "/dev/null",
                "--no-cache",
                "--no-network",
                "--allow-untrusted",
                "mkndx",
                "--sign-key",
                directory / "feed.pem",
                "-o",
                index,
                package,
            ],
            cwd=directory,
            check=True,
            stdout=sp.DEVNULL,
            stderr=sp.PIPE,
        )
        body = index.read_bytes()

        def route(req):
            if req.path == b"/Packages.adb":
                return reply(body)
            if req.path == b"/complete":
                return reply(b"example")
            if req.path == b"/missing":
                return reply(b"", 404)
            if req.path == b"/redirect":
                return reply(b"", 302, b"Location: /one\r\n")
            return reply(head=req.method == b"HEAD")

        ctx, _, _ = certificates(directory / "pki")
        shutil.copyfile(directory / "pki/ca.crt", ca)
        try:
            for tls in [None, ctx]:
                with serve(route, tls=tls) as srv:
                    origin = srv.base.replace("127.0.0.1", "localhost") if tls else srv.base
                    query(root, qemu, directory, origin, trust=True)
                    query(root, qemu, directory, origin, trust=False)
                    retrieval(root, qemu, directory, origin)
                    binding(root, qemu, directory, origin)
                    require(
                        [(r.method, r.path, r.body) for r in srv.log]
                        == [
                            (b"GET", b"/Packages.adb", b""),
                            (b"GET", b"/Packages.adb", b""),
                            (b"GET", b"/complete", b""),
                            (b"GET", b"/missing", b""),
                            (b"GET", b"/one", b""),
                            (b"HEAD", b"/head", b""),
                            (b"POST", b"/post", b"{}"),
                            (b"GET", b"/redirect", b""),
                            (b"GET", b"/one", b""),
                        ],
                        "unexpected guest request sequence",
                    )
        finally:
            ca.unlink()
