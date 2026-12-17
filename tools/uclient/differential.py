#!/usr/bin/env python3
"""Exercise the actual command, not a second hand-written Rust CLI model.

No real endpoints. No calls to package managers or device updater logic.
Inputs are ordinary synthetic requests. Framing/failure controls target only
the new implementation. The stock executable is used as a positive oracle.
"""

import argparse
import hashlib
import json
from pathlib import Path
import re
import ssl
import subprocess as sp
import tempfile
from urllib.parse import urlsplit

from fixture import certificates, reply, require, serve

ROOT = Path(__file__).resolve().parents[2]
BIN = ROOT / "components/uclient/target"
STOCK_SHA = "899a27bc08f58cb302ddba34ab09d0e66143cb85f3f3938681cf42379657f13c"
BLOB = bytes(range(256)) * 129  # > two windows, includes embedded NULs
SMALL = b"ok"
FIXED = reply()


def route(req):
    path = urlsplit(req.path).path
    if path == b"/binary":
        return reply(BLOB)
    if path == b"/chunks":
        return (
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
            b"1\r\no\r\n1\r\nk\r\n0\r\n\r\n"
        )
    if path in (b"/short", b"/close"):
        return (
            b"HTTP/1.1 200 OK\r\nConnection: close\r\n"
            + (b"Content-Length: 9\r\n" if path == b"/short" else b"")
            + b"\r\npart"
        )
    if path.startswith(b"/status/"):
        return reply(b"", int(path.split(b"/")[-1]))
    if path == b"/fragment":

        def send(peer):
            for byte in FIXED:
                peer.sendall(bytes([byte]))

        return send
    if path.startswith(b"/go/"):
        return reply(b"", int(path.split(b"/")[-1]), b"Location: /ok\r\n")
    if path == b"/rel":
        return reply(b"", 302, b"Location: sub\r\n")
    if path == b"/moved":
        return reply(b"", 302, b"Location: /satisfied\r\n")
    if path == b"/loop":
        return reply(b"", 302, b"Location: /loop\r\n")
    if path in (b"/basic", b"/digest", b"/refuse"):
        if not req.get(b"Authorization") or path == b"/refuse":
            offer = (
                b'Digest realm="test", nonce="N", opaque="O", qop="auth"'
                if path == b"/digest"
                else b'Basic realm="test"'
            )
            return reply(b"", 401, b"WWW-Authenticate: " + offer + b"\r\n")
    if path in (b"/range", b"/satisfied", b"/retry", b"/wrong", b"/mismatch"):
        if path == b"/retry" and req.get(b"range"):
            return reply(b"", 204)
        if path == b"/satisfied":
            return reply(b"", 416, b"Content-Range: bytes */4\r\n")
        if path == b"/wrong":
            return reply(b"two", 206, b"Content-Range: bytes 1-3/4\r\n")
        if path == b"/mismatch":
            return reply(b"two", 206, b"Content-Range: bytes 3-6/7\r\n")
        if req.get(b"range") == b"bytes=3-":
            return reply(b"two", 206, b"Content-Range: bytes 3-5/6\r\n")
    return reply(head=req.method == b"HEAD")


def digest(value, target):
    require(value and value.startswith(b"Digest "), "absent Digest reply")
    params = dict(re.findall(rb'(\w+)=(?:"([^"]*)")', value))
    require(b"qop=auth" in value and b"nc=00000001" in value, "challenge parameters")
    require(
        params[b"uri"] == target
        and params[b"username"] == b"user"
        and params[b"realm"] == b"test"
        and params[b"nonce"] == b"N"
        and params[b"opaque"] == b"O",
        "challenge values",
    )

    def h(*parts):
        return hashlib.md5(b":".join(parts), usedforsecurity=False).hexdigest().encode()

    expected = h(
        h(b"user", b"test", b"pw"), b"N", b"00000001", params[b"cnonce"], b"auth", h(b"GET", target)
    )
    require(params[b"response"] == expected, "independent RFC 2617 digest check")


ISSUER = b"certificate is self-signed or not signed by a trusted CA"


def distrust(reason):
    """The mbedTLS backend's wording, which -q does not silence."""
    return b"SSL verify error: " + reason + b"\n"


def early_c_stderr(name, guest):
    # Both C backends may finish verification inside init_request before
    # uloop dispatches UCLIENT_ERROR_SSL_INVALID_CERT. uclient-fetch.c:950-957
    # maps this path to 4. Match the entire backend- and case-specific message,
    # including the different strerror(-1) on glibc and musl.
    if name == "tls-expired":
        reason = b"certificate has expired"
    elif name in ("tls-chain", "tls-missing-intermediate"):
        reason = (
            b"certificate is self-signed or not signed by a trusted CA"
            if guest
            else b"unable to get local issuer certificate"
        )
    else:
        return None
    detail = b"No error information" if guest else b"Unknown error -1"
    return b"SSL verify error: " + reason + b"\nFailed to send request: " + detail + b"\n"


def early_c_rejection(name, label, guest, expected, proc):
    if label != "control" or expected != 5 or proc.returncode != 4:
        return False
    message = early_c_stderr(name, guest)
    return message is not None and proc.stderr == message


class Matrix:
    def __init__(self, base, candidate, work, qemu=None, root=None):
        self.bins = dict(control=base.resolve(), native=candidate.resolve())
        self.base = work
        self.qemu = qemu
        self.root = root
        self.rows = []
        self.early_rejections = []
        self.native = False

    def execute(self, label, directory, entry, args, env):
        options = dict(
            cwd=directory, env=dict(LC_ALL="C", **env), input=b"", capture_output=True, timeout=12
        )
        exe = self.bins[label]
        if self.qemu:
            return sp.run([self.qemu, "-L", self.root, "-0", entry, exe, *args], **options)
        return sp.run([entry, *args], executable=exe, **options)

    def case(
        self,
        name,
        args,
        *,
        peers=(),
        status=0,
        out=b"",
        count=None,
        entry="uclient-fetch",
        env=None,
        files=None,
        written=None,
        control_written=None,
        same_err=False,
        native_err=None,
        native=False,
        verify=None,
        private=(),
    ):
        """Require status, payload and file side effects independently.
        The final comparison includes ordered method, target, request fields
        and complete decoded request bodies, never just response bytes.
        """
        native = native or self.native
        if control_written is not None:
            require(
                not native
                and written
                and control_written.keys() == written.keys()
                and control_written != written,
                "expected a paired file difference",
            )
        previous = None
        for label in ["native"] if native else ["control", "native"]:
            with tempfile.TemporaryDirectory(dir=self.base) as tmp:
                directory = Path(tmp)
                for path, data in (files or {}).items():
                    full = directory / path
                    full.parent.mkdir(parents=True, exist_ok=True)
                    full.write_bytes(data)
                sizes = [len(peer.log) for peer in peers]
                proc = self.execute(label, directory, entry, args, env or {})
                tag = f"{name}/{label}"
                early = early_c_rejection(name, label, self.qemu, status, proc)
                require(
                    proc.returncode == status or early,
                    f"{tag}: expected {status}, got {proc.returncode}: {proc.stderr[:250]!r}",
                )
                require(proc.stdout == out, f"{tag}: wrong output ({len(proc.stdout)} B)")
                if native_err is not None and label == "native":
                    require(proc.stderr == native_err, f"{tag}: stderr: {proc.stderr[:220]!r}")
                for secret in private:
                    require(secret not in proc.stderr, f"{tag}: private value in diagnostics")
                if same_err and label == "native" and previous is not None:
                    # Strip only wall-dependent ETA, not bar spelling or size.
                    def clean(b):
                        return re.sub(rb"\s+\d+:\d+:\d+ ETA", b" ETA", b)

                    require(
                        clean(proc.stderr) == clean(previous[0]),
                        f"{tag}: stderr: {proc.stderr[:220]!r}",
                    )
                logs = [req for peer, start in zip(peers, sizes) for req in peer.log[start:]]
                if count is not None:
                    require(len(logs) == count, f"{tag}: {len(logs)} requests, expected {count}")
                if verify:
                    verify(logs)
                observed = {
                    str(f.relative_to(directory)): f.read_bytes()
                    for f in directory.rglob("*")
                    if f.is_file()
                }
                expected = dict(files or {})
                if label == "control" and control_written is not None:
                    expected.update(control_written)
                else:
                    expected.update(written or {})
                require(observed == expected, f"{tag}: wrong file bytes; names={list(observed)}")
                if early:
                    # Do not let a future change in the caller's expectations
                    # turn a partial exchange into a certificate rejection.
                    require(
                        peers and count == 0 and not out and not observed, f"{tag}: side effect"
                    )
                    self.early_rejections.append(
                        dict(name=name, status=4, stderr=proc.stderr.decode())
                    )
                # Digest uses a fresh random cnonce. Verify it, then replace
                # only that independently checked field for wire comparison.
                for req in logs:
                    for idx, (field, value) in enumerate(req.fields):
                        if field.lower() == b"authorization" and value.startswith(b"Digest "):
                            digest(value, req.path)
                            req.fields[idx] = (field, b"Digest verified")
                if previous is not None:
                    require(previous[1] == logs, f"{tag}: request transcript differs")
                previous = (proc.stderr, logs)
        require(not any(row["name"] == name for row in self.rows), "duplicate case label")
        self.rows.append(
            dict(
                name=name,
                path=(
                    "native-control"
                    if native
                    else "differential-file-delta"
                    if control_written is not None
                    else "differential"
                ),
                status=status,
                requests=len(previous[1]),
                stderr=same_err and not native,
            )
        )

    def http(self, srv):
        base = srv.base
        url = base + "/ok"

        def run(name, args, **kw):
            self.case(name, args, peers=[srv], **kw)

        for name, args in (
            ("usage", []),
            ("method-spider", ["--method=GET", "--spider", url]),
            ("post-method", ["--method=PUT", "--post-data=x", url]),
            ("repeated-body", ["--post-data=x", "--body-data=x", url]),
            ("missing-method", ["--body-file=f", url]),
            ("empty-field", ["--header=X:", url]),
            ("bad-header", ["--header", "Bad key: value", url]),
            ("missing-colon", ["--header", "Bad", url]),
        ):
            run(name, args, status=1, count=0, same_err=True)
        for name, args in [
            ("help", ["--help"]),
            ("unknown", ["-X"]),
            ("missing", ["-O"]),
            ("ambiguous", ["--us"]),
        ]:
            run(name, args, status=1, count=0, same_err=bool(self.qemu))
        run("bad-directory", ["-P", "not-present", url], status=1, count=0)
        run("bad-url", ["-qO-", "ftp://127.0.0.1/"], status=1, count=0)
        run(
            "wget-apk",
            ["-q", "-T", "4", url, "-O", "-"],
            entry="wget",
            out=SMALL,
            count=1,
            same_err=True,
        )
        run(
            "permutation",
            ["-4", url, "--quiet", "-O-", "--timeout=2"],
            out=SMALL,
            count=1,
            same_err=True,
        )
        run("long-prefix", ["--qui", "-O-", "--", url], out=SMALL, count=1, same_err=True)
        run("status-lines", ["-O-", url], out=SMALL, count=1, same_err=True)
        run("status-file", ["-O", "lorem", url], written={"lorem": SMALL}, count=1, same_err=True)
        run("spider", ["-s", url], count=1, same_err=True)
        run("quiet-spider", ["--quiet", "--spider", url], count=1, same_err=True)
        run("v4-last", ["-64qO-", url], out=SMALL, count=1)
        run("v6-wrong-family", ["-6qO-", url], status=4, count=0)
        for path, out in (
            ("/binary", BLOB),
            ("/chunks", SMALL),
            ("/fragment", SMALL),
            ("/status/204", b""),
            ("/ok?q=a%20b", SMALL),
        ):
            run("get-" + path[1:], ["-qO-", base + path], out=out, count=1)
        for status in (201, 206, 304, 400, 403, 404, 429, 500, 503):
            run(f"status-{status}", ["-qO-", f"{base}/status/{status}"], status=8, count=1)
        run("verbose-404", [base + "/status/404"], status=8, count=1, same_err=True)
        for path in ("short", "close"):
            run(path, ["-qO-", base + "/" + path], out=b"part", status=4, count=1)
        for method in "GET HEAD OPTIONS POST PUT DELETE COPY LOCK MKCOL MOVE PROPFIND PROPPATCH UNLOCK".split():
            run(
                "method-" + method,
                ["-qO-", "--method", method, url],
                out=b"" if method == "HEAD" else SMALL,
                count=1,
                verify=lambda rows: require(rows[0].method == method.encode(), "method"),
            )
        run("invalid-method", ["-qO-", "--method=unsupported", url], status=4, count=0)
        for method in "POST PUT DELETE PROPFIND PROPPATCH LOCK MKCOL".split():
            run(
                "body-" + method,
                ["-qO-", "--method=" + method, "--body-data", "a%2fb", url],
                out=SMALL,
                count=1,
                verify=lambda rows: require(rows[0].body == b"a%2fb", "inline body"),
            )
        for flag, data in [("--post-file", BLOB), ("--body-file", BLOB), ("--post-file", b"")]:
            extra = ["--method=PUT"] if flag.startswith("--body") else []
            run(
                flag + str(len(data)),
                ["-qO-", *extra, flag, "blob", url],
                files={"blob": data},
                out=SMALL,
                count=1,
                verify=lambda rows: require(rows[0].body == data, "upload bytes"),
            )
        run("missing-upload", ["-qO-", "--post-file=absent", url], status=4, count=0)
        run("post-and-spider", ["-qs", "--post-data=submit", url], count=1)
        run(
            "custom",
            [
                "-qO-",
                "--header=Alpha: one",
                "--header=Alpha: two",
                "-Uold",
                "--user-agent=ignored",
                "--header=user-Agent: winner",
                "--header=Content-type: plain",
                "--post-data=text",
                url,
            ],
            out=SMALL,
            count=1,
        )
        run("ua", ["--user-agent=OpenWrt", "-qO-", url], out=SMALL, count=1)
        run("empty-agent", ["-qO-", "-U", "", url], out=SMALL, count=1)
        with serve(route, ipv6=True) as ipv6:
            for flags in ["-6qO-", "-qO-"]:
                self.case(
                    "ipv6-" + flags,
                    [flags, ipv6.base + "/ok"],
                    peers=[ipv6],
                    count=1,
                    out=SMALL,
                    verify=lambda rows: require(
                        rows[0].get(b"Host") == ipv6.authority.encode(), "IPv6 Host"
                    ),
                )
        run(
            "unexpected-content-type",
            ["-qO-", "--header=Content-Type: text", url],
            status=4,
            count=0,
        )
        for status in (301, 302, 303, 307, 308):
            path = base + "/go/" + str(status)
            run(f"redirect-{status}", ["-qO-", path], out=SMALL, count=2)
            run(f"redirect-post-{status}", ["-qO-", "--post-data=text", path], out=SMALL, count=2)
        run("redirect-head", ["-qs", base + "/go/303"], count=2)
        run(
            "relative",
            ["-qO-", base + "/rel?q=a"],
            out=SMALL,
            count=2,
            verify=lambda rows: require(rows[-1].path == b"/rel/sub", "relative redirect"),
        )
        run("loop-stop", ["-qO-", base + "/loop"], status=8, count=11)
        run("two-stdout", ["-qO-", url, base + "/binary"], out=SMALL + BLOB, count=2)
        run(
            "two-named",
            ["-q", url, base + "/binary"],
            written={"ok": SMALL, "binary": BLOB},
            count=2,
        )
        run(
            "two-shared",
            ["-qO", "joined", url, base + "/binary"],
            written={"joined": SMALL + BLOB},
            count=2,
        )
        run("two-error", ["-qO-", base + "/status/404", url], out=SMALL, status=8, count=2)
        run("cwd", ["-qPout", url], files={"out/.keep": b""}, written={"out/ok": SMALL}, count=1)
        for i, (path, name) in enumerate(
            [
                ("/", "index.html"),
                ("/a/", "a"),
                ("/a;end", "a"),
                ("/a?k=v&x=y", "a?k=v"),
                ("/a%20b", "a%20b"),
            ]
        ):
            run(f"basename-{i}", ["-q", base + path], written={name: SMALL}, count=1)
        run("exclusive", ["-q", url], files={"ok": b"old"}, status=3, count=1)
        run("overwrite", ["-qOok", url], files={"ok": b"stale"}, written={"ok": SMALL}, count=1)
        run(
            "do-not-truncate-error",
            ["-qOfile", base + "/status/404"],
            files={"file": b"old"},
            status=8,
            count=1,
        )
        run("sink-error", ["-qO/dev/full", url], status=2, count=1)
        run(
            "resume",
            ["--quiet", "--continue", base + "/range"],
            files={"range": b"one"},
            written={"range": b"onetwo"},
            count=1,
        )
        # C opens a continued file without truncation. Preserve its HEAD
        # semantics, but replace the whole entity for GET, not just its prefix.
        for suffix, flags, target in [("", [], "ok"), ("-O", ["-O", "file"], "file")]:
            # Keep the URL basename present too: C stats it even with -O.
            initial = {"ok": b"other", target: b"stale"}
            for method in ("HEAD", "GET"):
                head = method == "HEAD"
                run(
                    ("resume-head-200" if head else "truncate-200") + suffix,
                    ["-qc", "--method=" + method, *flags, base + "/ok"],
                    files=initial,
                    written=None if head else {target: SMALL},
                    control_written=None if head else {target: b"okale"},
                    count=1,
                    verify=lambda rows: require(
                        rows[0].method == method.encode() and rows[0].get(b"Range") == b"bytes=5-",
                        "expected file-backed range",
                    ),
                )
        run("complete", ["-qc", base + "/satisfied"], files={"satisfied": b"full"}, count=1)
        run("resume-204", ["-qc", base + "/retry"], files={"retry": b"one"}, status=3, count=2)
        run(
            "resume-204-O",
            ["-qcOretry", base + "/retry"],
            files={"retry": b"one"},
            written={"retry": SMALL},
            count=2,
        )
        for path, code in [("basic", 0), ("digest", 0), ("refuse", 8)]:
            run(
                "auth-" + path,
                ["-qO-", "--user=user", "--password", "pw", base + "/" + path],
                out=SMALL if not code else b"",
                count=2,
                status=code,
                verify=lambda rows: require(
                    rows[1].get(b"authorization") is not None, "missing authorization"
                ),
            )
        run(
            "url-auth",
            ["-qO-", "--user=ignored", base.replace("://", "://u%73er:p%77@") + "/basic"],
            out=SMALL,
            count=2,
            verify=lambda rows: require(
                rows[1].get(b"authorization") == b"Basic dXNlcjpwdw==", "Basic"
            ),
        )
        run(
            "no-upload-retry",
            ["-qO-", "--user=user", "--post-data=send", base + "/basic"],
            status=8,
            count=1,
        )
        with serve(route) as proxy:
            for i, flags in enumerate(
                [[], ["--proxy=on"], ["-Yon"], ["-Yoff"], ["--no-proxy"], ["--proxy=off"]]
            ):
                self.case(
                    f"proxy-{i}",
                    ["-qO-", *flags, url],
                    peers=[srv, proxy],
                    env={"http_proxy": proxy.base},
                    out=SMALL,
                    count=1,
                    verify=lambda rows: require(
                        rows[0].path == (url.encode() if i < 3 else b"/ok"), "proxy target"
                    ),
                )

    def tls(self, directory):
        context, expired, missing = certificates(directory)
        context.maximum_version = ssl.TLSVersion.TLSv1_2
        ca = "--ca-certificate=" + str(directory / "ca.crt")
        with serve(route, tls=context) as srv:
            ip = srv.base + "/ok"
            url = ip.replace("127.0.0.1", "localhost")
            for name, args, target, code in [
                ("trust", [ca], url, 0),
                ("chain", [], url, 5),
                ("opt-out", ["--no-check-certificate"], ip, 0),
                ("apk-https", ["-T", "4", "--no-check-certificate"], url, 0),
            ]:
                self.case(
                    "tls-" + name,
                    ["-q", *args, target, "-O", "-"],
                    entry="wget",
                    peers=[srv],
                    status=code,
                    count=0 if code else 1,
                    out=b"" if code else SMALL,
                    native_err=distrust(ISSUER) if code else b"",
                )
            # Negative identity controls require that the new client send
            # no application bytes, not just return a nonzero exit code.
            self.case("tls-name", ["-qO-", ca, ip], peers=[srv], status=5, count=0, native=True)
            self.case(
                "tls-der",
                ["-qO-", "--ca-certificate", str(directory / "ca.der"), url],
                peers=[srv],
                count=1,
                out=SMALL,
                native=True,
            )
            self.case("tls-multi-ca", ["-qO-", ca, ca, url], peers=[srv], count=1, out=SMALL)
            self.case(
                "tls-bad-store",
                ["-qO-", "--ca-certificate=/dev/null", url],
                peers=[srv],
                count=0,
                status=5,
            )
            self.case(
                "tls-ciphers",
                ["-qO-", ca, "--ciphers=TLS-ECDHE-RSA-WITH-AES-128-GCM-SHA256", url],
                peers=[srv],
                count=1,
                out=SMALL,
                native=not self.qemu,
            )
            self.case(
                "tls-unsupported",
                ["-qO-", ca, "--ciphers=unavailable", url],
                peers=[srv],
                count=0,
                status=1,
            )
            for outer in [False, True]:
                with serve(route, tls=context if outer else None, tunnel=context) as proxy:
                    env = {"https_proxy": proxy.base.replace("127.0.0.1", "localhost")}
                    self.case(
                        "tunnel-" + str(outer),
                        ["-qO-", ca, url],
                        env=env,
                        peers=[srv, proxy],
                        out=SMALL,
                        count=2,
                        native=True,
                        verify=lambda r: require(
                            r[0].method == b"CONNECT"
                            and r[0].path == f"localhost:{srv.port}".encode()
                            and r[1].path == b"/ok",
                            "origin tunnel",
                        ),
                    )
                    self.case(
                        "tunnel-name-" + str(outer),
                        ["-qO-", ca, ip],
                        env=env,
                        peers=[srv, proxy],
                        status=5,
                        count=1,
                        native=True,
                    )
            with serve(
                lambda req: reply(b"", 302, b"Location: http://127.0.0.1:1/\r\n"), tls=context
            ) as down:
                self.case(
                    "no-downgrade",
                    ["-qO-", ca, down.base.replace("127.0.0.1", "localhost") + "/"],
                    peers=[down],
                    status=8,
                    count=1,
                    native=True,
                )
        context.maximum_version = ssl.TLSVersion.TLSv1_3
        context.minimum_version = ssl.TLSVersion.TLSv1_3
        with serve(route, tls=context) as srv:
            url = srv.base.replace("127.0.0.1", "localhost") + "/ok"
            self.case("tls13", ["-qO-", ca, url], peers=[srv], out=SMALL, count=1, native=True)
            self.case(
                "tls13-keep-legacy-limit",
                ["-qO-", "--no-check-certificate", url],
                peers=[srv],
                status=4,
                count=0,
                native=True,
            )
        for name, tls, reason in [
            ("expired", expired, b"certificate has expired"),
            ("missing-intermediate", missing, ISSUER),
        ]:
            with serve(route, tls=tls) as srv:
                self.case(
                    "tls-" + name,
                    ["-qO-", ca, srv.base.replace("127.0.0.1", "localhost") + "/ok"],
                    peers=[srv],
                    status=5,
                    count=0,
                    native_err=distrust(reason),
                )

    def resume_redirects(self):
        # Both endpoints are private loopbacks. Observe the actual hop order
        # rather than concatenating A and B logs, which loses A -> B -> A.
        def respond(origin, req):
            i = len(seen)
            ranges = [value for key, value in req.fields if key.lower() == b"range"]
            seen.append((origin, req.method, ranges))
            if i + 1 < len(hops):
                target = sites[hops[i + 1]].base
                return reply(b"", 302, f"Location: {target}/file\r\n".encode())
            return reply(payload, status, fields, head=method == "HEAD")

        with serve(lambda req: respond("A", req)) as a, serve(lambda req: respond("B", req)) as b:
            sites = {"A": a, "B": b}
            for hops, sent in [
                ("AA", "++"),
                ("AB", "+-"),
                ("ABA", "+--"),
                ("ABB", "+--"),
                ("AAB", "++-"),
            ]:
                for method in ("GET", "HEAD"):
                    for status, payload, fields in [
                        (200, b"ok", b""),
                        (206, b"ok", b"Content-Range: bytes 5-6/7\r\n"),
                        (416, b"", b"Content-Range: bytes */5\r\n"),
                    ]:
                        seen = []
                        reject = status != 200 and sent[-1] != "+"
                        after = b"stale"
                        if method == "GET" and not reject:
                            after = {200: b"ok", 206: b"staleok", 416: b"stale"}[status]
                        self.case(
                            f"resume-{hops}-{method}-{status}",
                            ["-qcOfile", "--method=" + method, a.base + "/file"],
                            peers=[a, b],
                            count=len(hops),
                            files={"file": b"stale"},
                            written={"file": after},
                            status=8 if reject else 0,
                            native=True,
                        )
                        expected = [
                            (origin, method.encode(), [b"bytes=5-"] if mark == "+" else [])
                            for origin, mark in zip(hops, sent, strict=True)
                        ]
                        require(seen == expected, (hops, method, status, seen))

    def controls(self, srv):
        self.native = True
        base = srv.base

        def run(name, args, **kw):
            self.case(name, args, peers=[srv], **kw)

        run(
            "actual-output-range",
            ["-qcOother", base + "/range"],
            files={"other": b"one"},
            written={"other": b"onetwo"},
            count=1,
        )
        run(
            "resume-distinct-head",
            ["-qcOother", "--method=HEAD", base + "/ok"],
            files={"other": b"stale"},
            count=1,
            verify=lambda rows: require(
                rows[0].method == b"HEAD" and rows[0].get(b"Range") == b"bytes=5-",
                "HEAD uses the actual output even without a matching basename",
            ),
        )
        for code, payload, field in [
            (206, b"ok", b"Content-Range: bytes 5-6/7\r\n"),
            (416, b"", b"Content-Range: bytes */5\r\n"),
        ]:
            with serve(
                lambda req: reply(b"", 204) if req.get(b"Range") else reply(payload, code, field)
            ) as fallback:
                self.case(
                    f"resume-204-no-range-{code}",
                    ["-qcOfile", fallback.base + "/file"],
                    peers=[fallback],
                    files={"file": b"stale"},
                    count=2,
                    status=8,
                    verify=lambda rows: require(
                        [r.get(b"Range") for r in rows] == [b"bytes=5-", None],
                        "normal retry must not inherit resume",
                    ),
                )
        run("no-unsolicited-416", ["-qO-", base + "/satisfied"], count=1, status=8)
        run(
            "resume-target-moved",
            ["-qc", base + "/moved"],
            files={"moved": b"full"},
            count=2,
            status=8,
        )
        run("resume-target-fixed", ["-qcOfile", base + "/moved"], files={"file": b"full"}, count=2)
        run(
            "field-value-line-break",
            ["-qO-", "--header=X:\r\n next", base + "/ok"],
            status=1,
            count=0,
        )
        run(
            "no-implicit-payload",
            ["-qO-", "--method=GET", "--body-data=unused", base + "/ok"],
            status=4,
            count=0,
        )
        with serve(route) as proxy:
            proxied = proxy.base.replace("://", "://user:pw@")
            self.case(
                "proxy-basic",
                ["-qO-", base + "/ok"],
                peers=[proxy, srv],
                count=1,
                out=SMALL,
                env={"http_proxy": proxied},
                verify=lambda r: require(
                    r[0].get(b"proxy-authorization") == b"Basic dXNlcjpwdw=="
                    and r[0].get(b"authorization") is None,
                    "proxy credentials",
                ),
            )
        run(
            "no-forward-proxy-header",
            ["-qO-", "--header=Proxy-Authorization: token", base + "/ok"],
            count=1,
            out=SMALL,
            verify=lambda r: require(
                r[0].get(b"proxy-authorization") is None, "leaked proxy header"
            ),
        )
        run("no-multi-resume", ["-qcOjoined", base + "/a", base + "/b"], count=0, status=8)
        for path in ["wrong", "mismatch"]:
            run(
                "wrong-offset-" + path,
                ["-qc", base + "/" + path],
                files={path: b"one"},
                status=8,
                count=1,
            )
        for option in ["Host: other", "Content-Length: 0", "Transfer-Encoding: chunked"]:
            run(
                "reserved-" + option.split(":")[0],
                ["-qO-", "--header=" + option, base + "/ok"],
                status=1,
                count=0,
            )
        run(
            "redaction",
            ["-O-", base.replace("://", "://user:example@") + "/basic?private=1"],
            out=SMALL,
            count=2,
            private=[b"example", b"private", b"dXNlcjo"],
        )
        with serve(lambda req: reply(b"", 302, f"Location: {base}/ok\r\n".encode())) as other:

            def restricted(rows):
                require(
                    rows[0].get(b"Authorization") and rows[0].get(b"Cookie"),
                    "missing source fields",
                )
                require(
                    not rows[1].get(b"Authorization") and not rows[1].get(b"Cookie"),
                    "forwarded fields",
                )

            self.case(
                "new-origin",
                ["-qO-", "--header=Cookie: demo", "--header=Authorization: demo", other.base + "/"],
                peers=[other, srv],
                count=2,
                out=SMALL,
                verify=restricted,
            )
        for label, wire, expected, code in [
            ("interim", b"HTTP/1.1 100 Continue\r\n\r\n" + FIXED, SMALL, 0),
            (
                "chunk-cut",
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok",
                SMALL,
                4,
            ),
            ("header-limit", b"HTTP/1.1 200 OK\r\nName: " + b"a" * 8192 + b"\r\n\r\n", b"", 4),
            ("extra", b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nokextra", SMALL, 0),
        ]:
            with serve(lambda req: wire) as fixture:
                self.case(
                    label,
                    ["-qO-", fixture.base + "/"],
                    peers=[fixture],
                    status=code,
                    out=expected,
                    count=1,
                )

        def pause(peer):
            require(peer.recv(1) == b"", "deadline did not close the socket")

        with serve(lambda req: pause) as silent:
            self.case(
                "timeout-header",
                ["-qO-", "-T1", silent.base + "/"],
                peers=[silent],
                status=4,
                count=1,
            )

        def stalled(peer):
            peer.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\no")
            pause(peer)

        with serve(lambda req: stalled) as silent:
            self.case(
                "timeout-body",
                ["-qO-", "-T1", silent.base + "/"],
                peers=[silent],
                status=4,
                count=1,
                out=b"o",
            )


def run(args):
    with tempfile.TemporaryDirectory(prefix="uclient-") as tmp:
        work = Path(tmp)
        if args.qemu:
            require(args.root is not None, "missing root")
            stock = args.root / "bin/uclient-fetch"
            require(hashlib.sha256(stock.read_bytes()).hexdigest() == STOCK_SHA, "wrong control")
            candidate = args.native or BIN / "aarch64-unknown-linux-musl/release/uclient-fetch"
        else:
            require(args.control is not None, "missing optimized C control")
            stock = args.control
            candidate = args.native or BIN / "release/uclient-fetch"
        matrix = Matrix(stock, candidate, work, args.qemu, args.root)
        with serve(route) as srv:
            matrix.http(srv)
            matrix.tls(work / "pki")
            matrix.resume_redirects()
            matrix.controls(srv)
        return dict(
            architecture="SDK/QEMU" if args.qemu else "host",
            cases=matrix.rows,
            c_early_rejections=matrix.early_rejections,
            differential=sum(
                r["path"] in ("differential", "differential-file-delta") for r in matrix.rows
            ),
            native_controls=sum(r["path"] == "native-control" for r in matrix.rows),
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ["control", "native", "qemu", "root"]:
        parser.add_argument("--" + key, type=Path)
    print(json.dumps(run(parser.parse_args()), indent=2))
