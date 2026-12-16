#!/usr/bin/env python3
"""Drive LuCI's four CGI entries over the LAN on both servers and compare.

Usage: cgi.py SSH_HOST ADDRESS IMAGE   (after copying httpd-rs, mntns and
cgi-side.sh to /tmp/trial). C is the live LuCI server, R is main's httpd with
its own cgi-io, M is main's httpd with the stock cgi-io.
"""
import hashlib
import http.client
import io
import json
import re
import socket
import subprocess
import sys
import tarfile
import time
import urllib.parse

HOST, ADDR, IMAGE = sys.argv[1:4]
D = "/tmp/trial"
PORTS = {"C": 80, "R": 8081, "M": 8082}


def ssh(command):
    return subprocess.run(["ssh", HOST, command], capture_output=True, text=True, check=True).stdout


def ask(side, path, body=b"", headers=None, method="POST"):
    conn = http.client.HTTPConnection(ADDR, PORTS[side], timeout=90)
    try:
        conn.request(method, path, body, headers or {})
        reply = conn.getresponse()
        kept = {k.lower(): v for k, v in reply.getheaders()}
        names = ("content-type", "content-disposition", "content-length", "cache-control")
        return reply.status, {k: kept[k] for k in names if k in kept}, reply.read()
    except (OSError, http.client.HTTPException) as error:
        return type(error).__name__, {}, b""
    finally:
        conn.close()


def form(side, entry, **fields):
    body = urllib.parse.urlencode(fields).encode()
    return ask(side, "/cgi-bin/cgi-" + entry, body,
               {"Content-Type": "application/x-www-form-urlencoded"})


def multipart(fields, boundary="----WebKitFormBoundaryTrial7MA4YWxk"):
    out = io.BytesIO()
    for name, value in fields:
        out.write(f"--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"".encode())
        if isinstance(value, bytes):
            out.write(b"; filename=\"blob\"\r\nContent-Type: application/octet-stream\r\n\r\n" + value)
        else:
            out.write(b"\r\n\r\n" + value.encode())
        out.write(b"\r\n")
    out.write(f"--{boundary}--\r\n".encode())
    return out.getvalue(), {"Content-Type": f"multipart/form-data; boundary={boundary}"}


def upload(side, data, path, session, mode="600", method="POST", order=None):
    fields = [("sessionid", session), ("filename", path), ("filemode", mode), ("filedata", data)]
    body, headers = multipart([f for f in fields if f[1] is not None])
    return ask(side, "/cgi-bin/cgi-upload", body, headers, method)


same = different = 0


def brief(result):
    status, headers, body = result
    text = body[:160] if len(body) < 400 else hashlib.sha256(body).hexdigest()[:16]
    return f"{status} {headers} {len(body)}B {text}"


def compare(name, call, normal=lambda body: body):
    global same, different
    results = {}
    for side in "CRM":
        status, headers, body = call(side)
        body = normal(body)
        headers.pop("content-length", None)
        results[side] = (status, headers, body)
    for side in "RM":
        if results[side] == results["C"]:
            if side == "R":
                same += 1
            continue
        if side == "R":
            different += 1
        print(f"DIFF {name} [{side}]\n    C: {brief(results['C'])}\n    {side}: {brief(results[side])}")
    status, _, body = results["C"]
    print(f"     {name}: C={status} {len(body)}B")


def cpu(pids):
    """Own plus reaped-children ticks: covers the CGI and what it runs."""
    rows = ssh("cat " + " ".join(f"/proc/{p}/stat" for p in pids)).splitlines()
    return [sum(int(v) for v in re.sub(r"^.*\) ", "", r).split()[11:15]) * 10 for r in rows]


def members(data):
    try:
        with tarfile.open(fileobj=io.BytesIO(data)) as tar:
            rows = sorted((m.name, m.mode, m.size, m.linkname,
                           hashlib.sha256(tar.extractfile(m).read()).hexdigest() if m.isfile() else "")
                          for m in tar)
        return f"{len(rows)} members {hashlib.sha256(repr(rows).encode()).hexdigest()}".encode()
    except tarfile.TarError:
        return b"not an archive: " + data[:80]


def main():
    session, pids = ssh(f"sh {D}/cgi-side.sh start {D}").strip().splitlines()
    pids = pids.split()
    image = open(IMAGE, "rb").read()
    try:
        stored = lambda: (form("C", "download", sessionid=session, path=f"{D}/up/f")[2],
                          re.sub(rb"\w{3} +\d+ [\d:]+", b"T", form(
                              "C", "exec", sessionid=session, command=f"/bin/ls -ln {D}/up")[2]))

        def put(side, *args, **kw):
            status, headers, body = upload(side, *args, **kw)
            data, listing = stored()
            return status, headers, body + b"|" + hashlib.sha256(data).hexdigest().encode() + listing

        print("== upload")
        f = f"{D}/up/f"
        tricky = b"a\r\n------WebKitFormBoundaryTrial7MA4YWxkX\r\n--\r\n\0\xff" * 50
        for name, args, kw in [
            ("small", (b"hello", f, session), {}), ("overwrite-mode", (b"again", f, session, "644"), {}),
            ("empty", (b"", f, session), {}), ("boundary-like", (tricky, f, session), {}),
            ("put-method", (b"put", f, session), {"method": "PUT"}), ("1MB", (image[:1 << 20], f, session), {}),
            ("firmware", (image, f, session), {}), ("no-mode", (b"x", f, session, None), {}),
            ("denied-path", (b"x", "/etc/passwd", session), {}), ("wrong-session", (b"x", f, "0" * 32), {}),
            ("no-session", (b"x", f, None), {}), ("no-filename", (b"x", None, session), {}),
            ("missing-dir", (b"x", f"{D}/up/no/dir/f", session), {}),
            ("traversal", (b"x", f"{D}/up/../../../etc/trial", session), {}),
        ]:
            compare("upload-" + name, lambda side: put(side, *args, **kw))
        compare("upload-flash", lambda side: upload(side, b"cert", "/etc/luci-uploads/trial", session))
        ssh("rm -f /etc/luci-uploads/trial")

        def cut(side):
            body, headers = multipart([("sessionid", session), ("filename", f), ("filedata", image[:300000])])
            with socket.create_connection((ADDR, PORTS[side]), 20) as s:
                s.sendall(f"POST /cgi-bin/cgi-upload HTTP/1.1\r\nHost: x\r\nContent-Type: {headers['Content-Type']}\r\n"
                          f"Content-Length: {len(body)}\r\n\r\n".encode() + body[:150000])
            time.sleep(1)
            data, listing = stored()
            return "cut", {}, hashlib.sha256(data).hexdigest().encode() + listing
        compare("upload-interrupted", cut)

        print("== download")
        upload("C", image, f, session)
        for name, kw in [
            ("firmware", {"path": f, "filename": "fw.bin", "mimetype": "application/octet-stream"}),
            ("named", {"path": "/etc/openwrt_release", "filename": 'a "b".txt', "mimetype": "text/plain"}),
            ("plain", {"path": "/etc/openwrt_release"}),
            ("spaced", {"path": "/etc/openwrt_release", "filename": "a b-1.txt"}), ("block-device", {"path": "/dev/mtdblock0"}),
            ("directory", {"path": "/etc"}),
            ("missing", {"path": "/nope"}), ("denied", {"path": "/etc/shadow"}), ("no-path", {}),
        ]:
            compare("download-" + name, lambda side: form(side, "download", sessionid=session, **kw))
        # R's private namespace adds the cgi-io mount and reorders the rest.
        compare("download-procfs", lambda side: form(side, "download", sessionid=session, path="/proc/mounts"),
                lambda body: b"".join(l for l in sorted(body.splitlines(True)) if b"/usr/libexec/cgi-io" not in l))
        compare("download-wrong-session", lambda side: form(side, "download", sessionid="0" * 32, path=f))
        compare("download-get", lambda side: ask(side, "/cgi-bin/cgi-download", method="GET"))

        print("== exec and backup")
        for command in ["/bin/cat /etc/openwrt_release", "/bin/dmesg -r", "/bin/ls /nope",
                        "/usr/libexec/package-manager-call list-installed",
                        "/usr/sbin/nft --terse --json list ruleset", "/bin/nope", "/bin/id", ""]:
            compare("exec " + command, lambda side: form(side, "exec", sessionid=session, command=command),
                    lambda body: re.sub(rb'"(packets|bytes)": \d+', b"N", body))  # live counters
        compare("exec-stderr", lambda side: form(side, "exec", sessionid=session, command="/bin/ls /nope", stderr="1"))
        compare("exec-filename", lambda side: form(side, "exec", sessionid=session,
                                                   command="/bin/cat /etc/openwrt_release", filename="r.txt"))
        compare("backup", lambda side: form(side, "backup", sessionid=session), members)
        compare("backup-wrong-session", lambda side: form(side, "backup", sessionid="0" * 32))

        print("== the server itself")
        for path in ["/", "/cgi-bin/luci/", "/luci-static/resources/ui.js", "/nope", "/cgi-bin/nope", "/%2e%2e/etc/passwd"]:
            compare("GET " + path, lambda side: ask(side, path, method="GET"))
        call = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "call",
                           "params": [session, "system", "board", {}]}).encode()
        compare("ubus", lambda side: ask(side, "/ubus", call, {"Content-Type": "application/json"}))

        print("== cost: router CPU ms per request (server, CGI and its children), wall ms")
        jobs = [
            ("upload 14.6 MB", 8, lambda side: upload(side, image, f, session)),
            ("download 14.6 MB", 8, lambda side: form(side, "download", sessionid=session, path=f)),
            ("upload 1 KB", 30, lambda side: upload(side, b"x" * 1024, f + "s", session)),
            ("exec cat", 30, lambda side: form(side, "exec", sessionid=session, command="/bin/cat /etc/openwrt_release")),
            ("backup", 8, lambda side: form(side, "backup", sessionid=session)),
        ]
        for label, count, job in jobs:
            used, wall = dict.fromkeys("CRM", 0), {s: [] for s in "CRM"}
            for turn in range(2):  # C R M, then M R C
                for side in "CRM"[:: 1 if turn == 0 else -1]:
                    pid = pids["CRM".index(side)]
                    before = cpu([pid])[0]
                    for _ in range(count // 2):
                        start = time.monotonic()
                        status = job(side)[0]
                        wall[side].append((time.monotonic() - start) * 1000)
                        if status != 200:
                            raise SystemExit(f"{label} on {side}: {status}")
                    used[side] += cpu([pid])[0] - before
            print(f"{label}: " + "  ".join(
                f"{s} cpu={used[s] / count:.1f} wall={sorted(wall[s])[len(wall[s]) // 2]:.0f}" for s in "CRM"))
        for side, pid in zip("CRM", pids):
            print(f"memory {side}: " + " ".join(ssh(f"grep -E 'VmHWM|VmRSS|RssAnon' /proc/{pid}/status").split()))
        print(f"== summary same={same} diff={different}")
    finally:
        ssh(f"sh {D}/cgi-side.sh stop {D}")


main()
