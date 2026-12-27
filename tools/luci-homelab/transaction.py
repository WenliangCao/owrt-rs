#!/usr/bin/env python3
"""Exercise LuCI's real CGI, rpcd and UCI transaction contract.

Run on the Linux build host with ``--root`` naming an experiment root that has
``lab/guest.py``, ``lab/rom-v041``, ``lab/downloads`` and synthetic fixtures.
Pass ``--overlay`` for either the baseline or a candidate staged tree. The
test owns only ``ROOT/transaction-lab`` and loopback port 18085. It never talks
to a router or another lab. No credential or capability is printed.
"""

import argparse
import html
import http.client
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
from urllib.parse import urlencode


PORT = 18085
ORIGINAL = "Atlas"
HEX32 = re.compile(r"[0-9a-f]{32}")


class CheckError(RuntimeError):
    pass


def check(condition, message):
    if not condition:
        raise CheckError(message)


def run_guest(guest, *arguments, timeout=180):
    environment = os.environ.copy()
    environment["PYTHONDONTWRITEBYTECODE"] = "1"
    result = subprocess.run(
        [sys.executable, str(guest), *arguments],
        env=environment,
        text=True,
        capture_output=True,
        timeout=timeout,
        check=False,
    )
    if result.returncode:
        detail = (result.stderr or result.stdout).strip().splitlines()[-8:]
        raise CheckError("isolated guest command failed: " + " | ".join(detail))
    return result.stdout


def prepare(root_argument, overlay_argument, fixtures_argument):
    check(sys.platform.startswith("linux"), "run this test on the oracle build host")
    root = root_argument.expanduser().resolve(strict=True)
    check(root.is_dir(), "experiment root is not a directory")
    lab = root / "lab"
    guest = lab / "guest.py"
    public_root = lab / "rom-v041"
    downloads = lab / "downloads"
    work = root / "transaction-lab"
    check(guest.is_file(), "experiment root is missing lab/guest.py")
    check(public_root.is_dir() and downloads.is_dir(), "missing lab public ROM inputs")

    fixtures = fixtures_argument.expanduser() if fixtures_argument else None
    if fixtures is None:
        for candidate in (lab / "fixtures", root / "components/luci/examples/status-lab"):
            if candidate.is_dir():
                fixtures = candidate
                break
    check(fixtures is not None and fixtures.is_dir(), "missing synthetic status-lab fixtures")
    fixtures = fixtures.resolve(strict=True)
    for name in ("board.json", "network", "firewall", "dhcp.append", "dhcp.leases"):
        check((fixtures / name).is_file(), f"synthetic fixtures are missing {name}")

    resolved_overlay = overlay_argument.expanduser().resolve(strict=True)
    check(resolved_overlay.is_dir(), "overlay is not a directory")
    for name in (
        "www/cgi-bin/luci",
        "www/luci-static/rs/luci.js",
        "www/luci-static/rs/luci_bg.wasm",
        "www/luci-static/rs/auto.css",
    ):
        check((resolved_overlay / name).is_file(), f"overlay is missing {name}")

    check(not work.is_symlink(), "refusing symlinked transaction-lab")
    work.mkdir(mode=0o700, exist_ok=True)
    work.chmod(0o700)
    for name, source in (
        ("rom-v041", public_root),
        ("downloads", downloads),
    ):
        link = work / name
        if link.is_symlink():
            check(link.resolve(strict=True) == source, f"wrong {name} link in transaction-lab")
        else:
            check(not link.exists(), f"unexpected {name} entry in transaction-lab")
            link.symlink_to(source, target_is_directory=True)

    metadata = work / "current.json"
    if metadata.is_file():
        old = json.loads(metadata.read_text())
        check(old.get("port") == PORT, "transaction-lab metadata names another port")
    return root, guest, work, fixtures, resolved_overlay


class Client:
    def __init__(self):
        self.cookie = ""

    def request(self, method, path, fields=None, *, json_body=None, timeout=30):
        headers = {"Accept-Language": "zh-CN,zh;q=0.9"}
        body = None
        if json_body is not None:
            body = json.dumps(json_body, separators=(",", ":")).encode()
            headers["Content-Type"] = "application/json"
        elif fields is not None:
            body = urlencode(fields).encode()
            headers["Content-Type"] = "application/x-www-form-urlencoded"
        if body is not None:
            headers["Content-Length"] = str(len(body))
        if self.cookie:
            headers["Cookie"] = self.cookie
        connection = http.client.HTTPConnection("127.0.0.1", PORT, timeout=timeout)
        try:
            connection.request(method, path, body=body, headers=headers)
            response = connection.getresponse()
            data = response.read()
            return response.status, response.getheaders(), data.decode("utf-8", "replace")
        finally:
            connection.close()

    def login(self):
        status, headers, _ = self.request(
            "POST", "/cgi-bin/luci/", {"luci_username": "root", "luci_password": ""}
        )
        check(status == 302, f"synthetic login returned {status}")
        cookies = [
            value.split(";", 1)[0]
            for name, value in headers
            if name.lower() == "set-cookie"
        ]
        check(len(cookies) == 1, "synthetic login did not set exactly one cookie")
        self.cookie = cookies[0]

    def get(self, path):
        return self.request("GET", path)

    def post(self, path, fields):
        return self.request("POST", path, fields)

    def rpc(self, object_name, method, arguments):
        payload = {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "call",
            "params": ["0" * 32, object_name, method, arguments],
        }
        status, _, body = self.request(
            "POST", "/cgi-bin/luci/admin/ubus", json_body=payload
        )
        check(status == 200, f"{object_name}.{method} RPC returned HTTP {status}")
        document = json.loads(body)
        result = document.get("result")
        check(isinstance(result, list) and result and result[0] == 0, f"{object_name}.{method} RPC failed")
        check(len(result) == 2 and isinstance(result[1], dict), f"{object_name}.{method} returned no object")
        return result[1]

    def changes(self):
        return self.rpc("uci", "changes", {})["changes"]

    def hostname(self):
        values = self.rpc("uci", "get", {"config": "system"})["values"]
        check(isinstance(values, dict), "uci.get system returned no sections")
        sections = [value for value in values.values() if isinstance(value, dict)]
        core = [value for value in sections if value.get(".type") == "system"]
        check(len(core) == 1 and isinstance(core[0].get("hostname"), str), "system hostname missing")
        return core[0]["hostname"]


class Form:
    def __init__(self, document):
        match = re.search(r'<div\b[^>]*\bid="view"[^>]*>', document, re.S)
        check(match is not None, "system page has no #view")
        self.document = document
        self.attributes = {
            html.unescape(name): html.unescape(value)
            for name, value in re.findall(r'\b(data-[\w-]+)\s*=\s*"([^"]*)"', match.group(0))
        }
        check(HEX32.fullmatch(self.attributes.get("data-token", "")), "form CSRF token malformed")
        try:
            self.before = json.loads(self.attributes["data-before"])
        except (KeyError, json.JSONDecodeError) as error:
            raise CheckError("form before snapshot malformed") from error
        check(isinstance(self.before, dict) and isinstance(self.before.get("hostname"), str), "hostname baseline malformed")

    @property
    def token(self):
        return self.attributes["data-token"]

    @property
    def hostname(self):
        return self.before["hostname"]

    @property
    def review(self):
        return 'data-indicator="uci-changes"' in self.document

    def values(self, hostname):
        values = dict(self.before)
        values["hostname"] = hostname
        return values


def system_page(client):
    status, _, body = client.get("/cgi-bin/luci/admin/system/system")
    check(status == 200, f"system page returned HTTP {status}")
    return Form(body)


def save(client, form, hostname, *, token=None, before=None):
    status, _, _ = client.post(
        "/cgi-bin/luci/admin/system/system",
        {
            "token": token if token is not None else form.token,
            "action": "save",
            "before": json.dumps(form.before if before is None else before, separators=(",", ":")),
            "values": json.dumps(form.values(hostname), separators=(",", ":")),
        },
    )
    return status


def action(client, form, name):
    return client.post(f"/cgi-bin/luci/admin/uci/{name}", {"token": form.token})


def assert_clean(client, hostname):
    check(client.changes() == {}, "UCI journal is not empty")
    check(client.hostname() == hostname, "UCI hostname readback differs")
    form = system_page(client)
    check(form.hostname == hostname and not form.review, "form readback or review state differs")
    return form


def assert_review(client, hostname):
    form = system_page(client)
    check(form.hostname == hostname and form.review, "saved change was not offered for review")
    changes = client.changes()
    rows = [row for entries in changes.values() if isinstance(entries, list) for row in entries]
    check(
        any(
            isinstance(row, list)
            and len(row) == 4
            and row[0] == "set"
            and row[2] == "hostname"
            and row[3] == hostname
            for row in rows
        ),
        "UCI journal does not contain the saved hostname change",
    )
    return form


def check_contract():
    client = Client()
    client.login()
    check(client.hostname() == ORIGINAL and client.changes() == {}, "guest did not start clean")
    form = assert_clean(client, ORIGINAL)
    negative = 0

    check(save(client, form, "Atlas-Bad-CSRF", token="0" * 32) == 403, "bad save CSRF was accepted")
    negative += 1
    stale = dict(form.before)
    stale["hostname"] = "Atlas-Stale-Before"
    check(save(client, form, "Atlas-Stale", before=stale) == 400, "stale form snapshot was accepted")
    negative += 1
    malformed = form.values("Atlas-Malformed")
    malformed.pop("hostname")
    status, _, _ = client.post(
        "/cgi-bin/luci/admin/system/system",
        {
            "token": form.token,
            "action": "save",
            "before": json.dumps(form.before, separators=(",", ":")),
            "values": json.dumps(malformed, separators=(",", ":")),
        },
    )
    check(status == 400, "malformed form values were accepted")
    negative += 1
    check(client.post("/cgi-bin/luci/admin/uci/revert", {"token": "0" * 32})[0] == 403, "revert CSRF was accepted")
    negative += 1
    assert_clean(client, ORIGINAL)

    check(save(client, form, "Atlas-Revert") == 200, "valid save failed")
    form = assert_review(client, "Atlas-Revert")
    observer = Client()
    observer.login()
    assert_clean(observer, ORIGINAL)
    status, _, _ = action(client, form, "revert")
    check(status == 200, f"revert returned HTTP {status}")
    form = assert_clean(client, ORIGINAL)
    assert_clean(observer, ORIGINAL)

    check(save(client, form, "Atlas-Confirmed") == 200, "confirmed save failed")
    form = assert_review(client, "Atlas-Confirmed")
    status, _, body = action(client, form, "apply_rollback")
    check(status == 200, f"checked apply returned HTTP {status}")
    try:
        capability = json.loads(body)["token"]
    except (json.JSONDecodeError, KeyError) as error:
        raise CheckError("checked apply returned no capability") from error
    check(HEX32.fullmatch(capability), "checked apply capability malformed")
    check(capability != "0" * 32, "checked apply capability repeated CSRF token")
    form = assert_clean(client, "Atlas-Confirmed")
    assert_clean(observer, "Atlas-Confirmed")
    check(action(client, form, "apply_rollback")[0] == 403, "overlapping checked apply was accepted")
    negative += 1
    check(client.post("/cgi-bin/luci/admin/uci/confirm", {"token": "0" * 32})[0] == 403, "wrong apply capability was accepted")
    negative += 1
    check(client.hostname() == "Atlas-Confirmed", "wrong capability cancelled applied change")
    check(client.post("/cgi-bin/luci/admin/uci/confirm", {"token": capability})[0] == 200, "correct confirm failed")
    check(client.post("/cgi-bin/luci/admin/uci/confirm", {"token": capability})[0] == 204, "duplicate confirm did not report no data")
    time.sleep(2)
    form = assert_clean(client, "Atlas-Confirmed")
    assert_clean(observer, "Atlas-Confirmed")

    check(save(client, form, "Atlas-Auto") == 200, "auto-rollback save failed")
    form = assert_review(client, "Atlas-Auto")
    status, _, body = action(client, form, "apply_rollback")
    check(status == 200, f"auto-rollback apply returned HTTP {status}")
    try:
        expired = json.loads(body)["token"]
    except (json.JSONDecodeError, KeyError) as error:
        raise CheckError("auto-rollback apply returned no capability") from error
    check(HEX32.fullmatch(expired), "auto-rollback capability malformed")
    started = time.monotonic()
    check(client.hostname() == "Atlas-Auto", "checked apply did not commit hostname")
    check(system_page(client).hostname == "Atlas-Auto", "form did not read committed hostname")
    committed = Client()
    committed.login()
    assert_clean(committed, "Atlas-Auto")
    deadline = started + 130
    rolled_back = False
    while time.monotonic() < deadline:
        time.sleep(2)
        try:
            # Applying commits the draft. Rollback restores the draft to this
            # session, so a nonempty journal is the observable timer signal.
            if client.changes() != {}:
                rolled_back = True
                break
        except (OSError, CheckError):
            continue
    check(rolled_back, "unconfirmed apply did not roll back within 130s")
    elapsed = time.monotonic() - started
    check(elapsed >= 80, f"auto rollback happened too early at {elapsed:.1f}s")
    form = assert_review(client, "Atlas-Auto")
    # A session created after the timer sees the restored committed file. The
    # original session keeps its draft so the operator can review and retry it.
    restored = Client()
    restored.login()
    assert_clean(restored, "Atlas-Confirmed")
    time.sleep(max(0.0, 92 - (time.monotonic() - started)))
    check(client.post("/cgi-bin/luci/admin/uci/confirm", {"token": expired})[0] == 204, "expired confirm did not report no data")
    assert_clean(restored, "Atlas-Confirmed")
    form = assert_review(client, "Atlas-Auto")
    status, _, _ = action(client, form, "revert")
    check(status == 200, f"post-rollback draft revert returned HTTP {status}")
    assert_clean(client, "Atlas-Confirmed")
    assert_clean(restored, "Atlas-Confirmed")
    print(
        "transaction: save/review/revert, checked apply/confirm, "
        f"{negative} rejected controls, independent business readback, "
        f"auto rollback at {elapsed:.1f}s (draft retained)"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True, help="experiment root with lab/guest.py and public ROM inputs")
    parser.add_argument("--overlay", type=Path, required=True, help="baseline or candidate staged LuCI overlay")
    parser.add_argument("--fixtures", type=Path, help="synthetic status-lab fixtures (default: discover under ROOT)")
    parser.add_argument("--keep-guest", action="store_true", help="leave only the port-18085 transaction guest running")
    args = parser.parse_args()
    started = False
    guest = None
    work = None
    try:
        root, guest, work, fixtures, overlay = prepare(args.root, args.overlay, args.fixtures)
        started = True
        output = run_guest(
            guest,
            "restart",
            "--work", str(work),
            "--fixtures", str(fixtures),
            "--port", str(PORT),
            "--overlay", str(overlay),
        )
        check("smoke=login:302,overview:200,chinese:True" in output, "guest smoke did not match")
        check_contract()
    finally:
        if started and not args.keep_guest:
            try:
                output = run_guest(guest, "stop", "--work", str(work), timeout=30)
                check(output.strip() == "stopped", "transaction guest did not stop cleanly")
                status = run_guest(guest, "status", "--work", str(work), timeout=30)
                check(status.startswith("not running"), "transaction guest still running")
                print("transaction guest stopped")
            except Exception as error:
                print(f"cleanup error: {error}", file=sys.stderr)
                raise


if __name__ == "__main__":
    try:
        main()
    except (CheckError, OSError, subprocess.TimeoutExpired) as error:
        print(f"transaction failed: {error}", file=sys.stderr)
        sys.exit(1)
