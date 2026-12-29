#!/usr/bin/env python3
"""Capture authenticated GET page contracts in the disposable RAM guest.

This is a read-only semantic regression check. It launches its own guest with
the supplied overlay, logs in with the synthetic RAM-guest account, compares
the public menu and actual navigation DOM, and records controls/forms/options
inside #maincontent and #modal_overlay. It never stores cookies, credentials,
input values or tokens. --profile adds an opt-in public synthetic configuration
overlay without changing ACLs or claiming missing hardware is present.
"""

from __future__ import annotations

import argparse
from collections import Counter
from contextlib import contextmanager
import hashlib
from html.parser import HTMLParser
import http.client
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from urllib.parse import urlsplit, urlunsplit, parse_qsl, urlencode


SCOPES = {"maincontent", "modal_overlay"}
NAV_SCOPES = {"topmenu", "rail", "bar", "modules", "sections", "palette"}
VOID = {
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link",
    "meta", "param", "source", "track", "wbr",
}
SEMANTIC_TAGS = {
    "a", "button", "details", "dialog", "fieldset", "form", "input",
    "label", "option", "optgroup", "select", "summary", "textarea",
}
STATE = {"checked", "disabled", "multiple", "open", "readonly", "required", "selected"}
VOLATILE_DATA = {
    "data-clock", "data-csrf", "data-on", "data-off", "data-time", "data-token",
    "data-zone", "data-hour", "data-style",
}
VIEW_FIELD_ATTRS = {
    "data-channel",
    "data-edit",
    "data-edited",
    "data-name",
    "data-op",
    "data-radio",
    "data-section-id",
    "data-sid",
    "data-widget",
    "data-wireless",
}
MAX_BODY = 16 * 1024 * 1024


class PageParser(HTMLParser):
    """Collect a stable, value-free semantic contract from selected scopes."""

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.stack: list[str] = []
        self.scopes: list[tuple[str, int]] = []
        self.controls: Counter[str] = Counter()
        self.texts: Counter[str] = Counter()
        self.fields: Counter[str] = Counter()
        self.text_stack: list[tuple[str, list[str]]] = []
        self.page_ids: list[str | None] = []

    @property
    def scope(self) -> str | None:
        return self.scopes[-1][0] if self.scopes else None

    def handle_starttag(self, tag, attrs):
        if tag == "body":
            markers = [value for key, value in attrs if key == "data-page"]
            self.page_ids.append(markers[0] if len(markers) == 1 else None)
        attrs = dict(attrs)
        if tag in VOID:
            if self.scope and tag in SEMANTIC_TAGS:
                self.controls[self.signature(tag, attrs)] += 1
            if self.scope:
                self.collect_fields(tag, attrs)
            return
        self.stack.append(tag)
        if attrs.get("id") in SCOPES:
            self.scopes.append((attrs["id"], len(self.stack)))
        if self.scope and tag in {"label", "button"}:
            self.text_stack.append((tag, []))
        if self.scope and tag in SEMANTIC_TAGS:
            self.controls[self.signature(tag, attrs)] += 1
        if self.scope:
            self.collect_fields(tag, attrs)

    def handle_startendtag(self, tag, attrs):
        # XHTML-ish self-closing tags never open a structural scope.
        attrs = dict(attrs)
        if self.scope and tag in SEMANTIC_TAGS:
            self.controls[self.signature(tag, attrs)] += 1
        if self.scope:
            self.collect_fields(tag, attrs)

    def collect_fields(self, tag, attrs):
        for key in sorted(VIEW_FIELD_ATTRS):
            if key not in attrs:
                continue
            value = attrs[key]
            if value is None:
                value = True
            else:
                value = " ".join(value.split())
                if key == "data-channel":
                    try:
                        value = canonical(json.loads(value))
                    except json.JSONDecodeError:
                        pass
                elif re.fullmatch(r"[0-9a-fA-F]{24,}", value) or len(value) > 240:
                    value = f"<{len(value)} bytes>"
            self.fields[json.dumps([tag, key, value], ensure_ascii=False, separators=(",", ":"))] += 1

    def handle_endtag(self, tag):
        if tag in VOID:
            return
        if tag in {"label", "button"} and self.text_stack:
            text_tag, chunks = self.text_stack.pop()
            if text_tag == tag:
                text = " ".join("".join(chunks).split())
                if text:
                    self.texts[f"{tag}:{text[:240]}"] += 1
        # Ignore stray closing tags. Real server templates are balanced; the
        # nearest matching opener is safer than assuming a perfect tree.
        if tag in self.stack:
            while self.stack:
                closed = self.stack.pop()
                if closed == tag:
                    break
        while self.scopes and self.scopes[-1][1] > len(self.stack):
            self.scopes.pop()

    def handle_data(self, data):
        if self.scope and self.text_stack:
            self.text_stack[-1][1].append(data)

    def signature(self, tag, attrs):
        # Values of text/password/hidden fields can carry credentials, CSRF
        # tokens or transient state. They are deliberately not part of the
        # report. Checkbox/radio/button values are stable choice semantics.
        keep = {"action", "form", "for", "id", "method", "name", "role", "type"}
        data = {}
        for key, value in sorted(attrs.items()):
            if key in keep and value is not None:
                data[key] = normalize_attr(key, value)
            elif key.startswith("data-") and key not in VOLATILE_DATA and value is not None:
                data[key] = normalize_attr(key, value)
            elif key in STATE and value is None:
                data[key] = True
        kind = attrs.get("type", "text").lower()
        if tag == "input" and kind in {"checkbox", "radio", "submit", "button"}:
            data["value"] = normalize_attr("value", attrs.get("value", ""))
        if tag == "option" and "value" in attrs:
            data["value"] = normalize_attr("value", attrs["value"])
        if tag == "a" and attrs.get("href") is not None:
            data["href"] = normalize_url(attrs["href"])
        return json.dumps([tag, data], ensure_ascii=False, sort_keys=True, separators=(",", ":"))


class NavigationParser(HTMLParser):
    """Capture hrefs in navigation chrome, including closed search dialogs."""

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.stack: list[str] = []
        self.scopes: list[tuple[str, int]] = []
        self.links: dict[str, set[str]] = {name: set() for name in NAV_SCOPES}

    @property
    def scope(self) -> str | None:
        return self.scopes[-1][0] if self.scopes else None

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag in VOID:
            return
        self.stack.append(tag)
        if attrs.get("id") in NAV_SCOPES:
            self.scopes.append((attrs["id"], len(self.stack)))
        if tag == "a" and self.scope and attrs.get("href") is not None:
            href = normalize_url(attrs["href"])
            prefix = "/cgi-bin/luci/"
            if href.startswith(prefix):
                route = href[len(prefix):]
                if route and not route.startswith(("static/", "admin/translations/")):
                    self.links[self.scope].add(route)

    def handle_startendtag(self, tag, attrs):
        return

    def handle_endtag(self, tag):
        if tag in VOID:
            return
        if tag in self.stack:
            while self.stack:
                closed = self.stack.pop()
                if closed == tag:
                    break
        while self.scopes and self.scopes[-1][1] > len(self.stack):
            self.scopes.pop()


def normalize_attr(key: str, value: str) -> str:
    value = " ".join(value.split())
    # Never persist opaque token-looking values, even in a data attribute.
    if re.fullmatch(r"[0-9a-fA-F]{24,}", value) or len(value) > 240:
        return f"<{len(value)} bytes>"
    return value


def normalize_url(raw: str) -> str:
    raw = raw.strip()
    if raw.startswith(("javascript:", "data:", "mailto:")):
        return raw.split(":", 1)[0] + ":<opaque>"
    parts = urlsplit(raw)
    query = []
    for key, value in parse_qsl(parts.query, keep_blank_values=True):
        if key.lower() in {"token", "csrf", "session", "sid"} or re.fullmatch(
            r"[0-9a-fA-F]{24,}", value
        ):
            continue
        query.append((key, normalize_attr(key, value)))
    return urlunsplit(("", "", parts.path, urlencode(query), parts.fragment))


class GuestClient:
    def __init__(self, port: int):
        self.port = port
        self.cookie = ""

    def request(self, method: str, path: str, body: str | None = None, auth: bool = True):
        headers = {"Accept-Language": "zh-CN,zh;q=0.9", "Connection": "close"}
        if auth and self.cookie:
            headers["Cookie"] = self.cookie
        if body is not None:
            headers["Content-Type"] = "application/x-www-form-urlencoded"
            headers["Content-Length"] = str(len(body.encode()))
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=30)
        try:
            connection.request(method, path, body=body, headers=headers)
            response = connection.getresponse()
            for name, value in response.getheaders():
                if name.lower() == "set-cookie":
                    cookie = value.split(";", 1)[0]
                    if "=" in cookie:
                        self.cookie = cookie
            data = response.read(MAX_BODY + 1)
            return response.status, response.getheader("Location"), data
        finally:
            connection.close()

    def login(self):
        anonymous, _, login = self.request("GET", "/cgi-bin/luci/", auth=False)
        status, location, _ = self.request(
            "POST", "/cgi-bin/luci/", "luci_username=root&luci_password=", auth=False
        )
        overview, _, _ = self.request("GET", "/cgi-bin/luci/admin/status/overview")
        return {
            "anonymous_login": anonymous,
            "login_status": status,
            "login_location": normalize_url(location or ""),
            "login_form": bool(self.cookie) and b"login-form" in login,
            "overview_after_login": overview,
        }


def canonical(value) -> str:
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def digest(value) -> str:
    return hashlib.sha256(canonical(value).encode()).hexdigest()


def parse_page(body: bytes, page_ids: dict[str, str]):
    text = body.decode("utf-8", "replace")
    parser = PageParser()
    parser.feed(text)
    parser.close()
    # A missing scope is itself a contract fact; report zero rather than fail.
    controls = sorted(parser.controls.items())
    texts = sorted(parser.texts.items())
    fields = sorted(parser.fields.items())
    return {
        # Only report a known route. Never persist an arbitrary body attribute.
        "rendered_route": page_ids.get(parser.page_ids[0]) if len(parser.page_ids) == 1 else None,
        "controls": controls,
        "texts": texts,
        "view_fields": fields,
        "control_count": sum(parser.controls.values()),
        "text_count": sum(parser.texts.values()),
        "view_field_count": sum(parser.fields.values()),
        "semantic_digest": digest({"controls": controls, "texts": texts, "view_fields": fields}),
    }


def parse_menu(raw: bytes):
    try:
        menu = json.loads(raw)
    except (UnicodeDecodeError, json.JSONDecodeError):
        return None
    return menu if isinstance(menu, dict) else None


def menu_index(menu: dict) -> dict[str, dict]:
    nodes: dict[str, dict] = {}

    def walk(children, prefix=""):
        for name, child in sorted(children.items()):
            if not isinstance(child, dict):
                continue
            path = f"{prefix}/{name}" if prefix else name
            nodes[path] = child
            descendants = child.get("children")
            if isinstance(descendants, dict):
                walk(descendants, path)

    walk(menu.get("children", {}))
    return nodes


def resolve_menu_path(nodes: dict[str, dict], path: str) -> str | None:
    """Resolve aliases and firstchild the way the Rust dispatcher does."""
    seen: set[str] = set()

    def firstchild(parent: str, nested: set[str]) -> str | None:
        prefix = parent + "/"
        children = [
            (candidate, node)
            for candidate, node in nodes.items()
            if candidate.startswith(prefix)
            and "/" not in candidate[len(prefix):]
            and node.get("satisfied") is not False
            and node.get("title")
            and node.get("firstchild_ineligible") is not True
        ]

        def order(item):
            _, node = item
            value = node.get("order")
            base = value if isinstance(value, int) else 9999
            auth = node.get("auth")
            return base + (10000 if isinstance(auth, dict) and auth.get("login") is True else 0)

        for candidate, node in sorted(children, key=order):
            if candidate in nested:
                continue
            action = node.get("action") or {}
            kind = action.get("type") if isinstance(action, dict) else None
            if kind == "firstchild":
                found = firstchild(candidate, nested | {candidate})
                if found is not None:
                    return found
            elif kind:
                return candidate
        return None

    while path not in seen:
        seen.add(path)
        node = nodes.get(path)
        if node is None:
            return path
        action = node.get("action") or {}
        if not isinstance(action, dict):
            return path
        kind = action.get("type")
        if kind == "alias":
            target = action.get("path")
            if not isinstance(target, str) or not target:
                return None
            path = target
        elif kind == "firstchild":
            target = firstchild(path, {path})
            if target is None:
                return None
            path = target
        else:
            return path
    return None


def menu_contract(raw: bytes):
    menu = parse_menu(raw)
    if menu is None:
        return {
            "valid": False,
            "digest": digest(raw.decode("utf-8", "replace")),
            "visible_routes": [],
            "navigation_routes": [],
        }
    visible: list[str] = []

    def walk(node, prefix=""):
        for name, child in sorted(node.items()):
            if not isinstance(child, dict):
                continue
            path = f"{prefix}/{name}" if prefix else name
            if child.get("satisfied") is not False:
                action = child.get("action") or {}
                kind = action.get("type") if isinstance(action, dict) else None
                if kind in {"view", "template", "call", "function", "cform"} and "*" not in path:
                    visible.append(path)
            children = child.get("children")
            if isinstance(children, dict):
                walk(children, path)

    # The dispatcher serializes the root itself as an object with children.
    walk(menu.get("children", {}) if isinstance(menu, dict) else {}, "")
    nodes = menu_index(menu)
    expected: set[str] = set()

    def navigation(path: str, inherited_visible: bool = True):
        node = nodes.get(path)
        if node is None or not inherited_visible or not node.get("title"):
            return
        if node.get("satisfied") is False:
            return
        action = node.get("action") or {}
        kind = action.get("type") if isinstance(action, dict) else None
        if kind and kind not in {"alias", "firstchild"} and "*" not in path:
            target = resolve_menu_path(nodes, path)
            if target:
                expected.add(target)
        prefix = path + "/"
        for candidate in sorted(nodes):
            if candidate.startswith(prefix) and "/" not in candidate[len(prefix):]:
                navigation(candidate)

    for name in sorted(menu.get("children", {})):
        navigation(name)
    return {
        "valid": True,
        "digest": digest(menu),
        "visible_routes": sorted(set(visible)),
        "navigation_routes": sorted(expected),
    }


def navigation_contract(raw: bytes, menu: dict | None):
    parser = NavigationParser()
    parser.feed(raw.decode("utf-8", "replace"))
    parser.close()
    nodes = menu_index(menu) if menu is not None else {}
    return {
        scope: sorted({
            target
            for path in parser.links[scope]
            for target in [resolve_menu_path(nodes, path) or path]
        })
        for scope in sorted(NAV_SCOPES)
    }


def capture(port: int, routes: list[str], profiles: list[str] | None = None) -> dict:
    # Page::head escapes slashes as hyphens, but names can contain hyphens too.
    page_ids = {path.replace("/", "-"): path for path in routes}
    if len(page_ids) != len(routes):
        raise ValueError("ambiguous ledger page identifiers")
    client = GuestClient(port)
    login = client.login()
    status, _, body = client.request("GET", "/cgi-bin/luci/admin/menu")
    tree = parse_menu(body) if status == 200 else None
    menu = (
        menu_contract(body)
        if status == 200
        else {"valid": False, "http_status": status, "visible_routes": [], "navigation_routes": []}
    )
    pages = {}
    menu_routes = set(menu.get("visible_routes", []))
    for route in routes:
        # The console draws the overview in the browser. Its server-rendered
        # counterpart to the original page is the details view.
        view = "?view=details" if route == "admin/status/overview" else ""
        status, location, body = client.request("GET", f"/cgi-bin/luci/{route}{view}")
        parsed = parse_page(body, page_ids)
        pages[route] = {
            "status": status,
            "location": normalize_url(location or ""),
            "bytes": len(body),
            "truncated": len(body) > MAX_BODY,
            "availability": availability(status, route, menu_routes, parsed["rendered_route"]),
            "navigation": navigation_contract(body, tree),
            **parsed,
        }
    return {
        "schema": 1,
        "profiles": sorted(set(profiles or [])),
        "login": login,
        "menu": menu,
        "routes": pages,
        "summary": {
            "routes": len(routes),
            "http_200": sum(p["status"] == 200 for p in pages.values()),
            "visible_menu_actions": len(menu.get("visible_routes", [])),
            "ledger_routes_visible_in_menu": sum(r in menu_routes for r in routes),
            "availability": dict(Counter(p["availability"] for p in pages.values())),
        },
    }


def availability(status: int, route: str, menu_routes: set[str], rendered: str | None) -> str:
    """Separate absent dependencies from implemented routes that fail."""
    if status == 200:
        if rendered is None:
            return "unidentified_page"
        return "reachable" if route == rendered else "other_page"
    if status == 404 and route not in menu_routes:
        return "dependency_or_hardware_unavailable"
    if status == 404:
        return "route_missing_despite_menu"
    if status == 501:
        return "unimplemented"
    if status == 403:
        return "denied"
    return "http_error"


def kernel_label_changes(before: Counter, after: Counter) -> dict[str, str]:
    """Recognize only the four incorrect v0.4.1 kernel filter bindings.

    The two original 'logSeveritySelect' labels count separately. One must
    remain and the other must point to the upper time bound. All control
    signatures (including the targets themselves) are checked independently.
    """
    corrected = {
        "invertLogFacilitySearch": "invertLogRangeTime",
        "logFacilitySelect": "logFromTime",
        "logSeveritySelect": "logToTime",
        "invertLogSeveritySearch": "invertSeverity",
    }
    for old, new in corrected.items():
        prev = canonical(["label", {"for": old}])
        dest = canonical(["label", {"for": new}])
        expected = 2 if old == "logSeveritySelect" else 1
        if (before[prev], after[prev], before[dest], after[dest]) != (expected, expected - 1, 0, 1):
            return {}
    return corrected


def compare(before: dict, after: dict) -> dict:
    failures: list[dict] = []
    changes: list[dict] = []
    if before.get("profiles", []) != after.get("profiles", []):
        failures.append({
            "kind": "profile_mismatch",
            "before": before.get("profiles", []),
            "after": after.get("profiles", []),
        })
    if before["login"] != after["login"]:
        failures.append({"kind": "login_contract", "before": before["login"], "after": after["login"]})
    bm, am = before["menu"], after["menu"]
    if bm.get("visible_routes") != am.get("visible_routes"):
        failures.append({
            "kind": "menu_routes",
            "missing": sorted(set(bm.get("visible_routes", [])) - set(am.get("visible_routes", []))),
            "added": sorted(set(am.get("visible_routes", [])) - set(bm.get("visible_routes", []))),
        })
    elif bm.get("digest") != am.get("digest"):
        changes.append({"kind": "menu_metadata", "note": "visible route set unchanged; menu metadata differs"})

    missing_controls = []
    missing_texts = []
    status_changes = []
    route_additions = []
    navigation_missing = []
    missing_view_fields = []
    expected_navigation = set(bm.get("navigation_routes", []))
    unchecked = []
    for route, b in sorted(before["routes"].items()):
        a = after["routes"].get(route)
        if a is None:
            failures.append({"kind": "missing_route", "route": route})
            continue
        if a["status"] != b["status"]:
            item = {
                "route": route,
                "before": b["status"],
                "after": a["status"],
                "before_availability": b.get("availability"),
                "after_availability": a.get("availability"),
            }
            status_changes.append(item)
            if b["status"] == 200 and a["status"] != 200:
                failures.append({"kind": "route_regression", **item})
        if a["status"] == b["status"] == 200:
            if "rendered_route" in a and a["rendered_route"] is None:
                failures.append({"kind": "unidentified_page", "route": route})
            elif "rendered_route" not in b:
                # Old captures only checked the response status and control set.
                unchecked.append(route)
            elif not b["rendered_route"] or not a.get("rendered_route"):
                failures.append({"kind": "unidentified_page", "route": route})
            elif b["rendered_route"] != a["rendered_route"]:
                failures.append({"kind": "rendered_route_changed", "route": route,
                                 "before": b["rendered_route"], "after": a["rendered_route"]})
        if b["truncated"] or a["truncated"]:
            failures.append({"kind": "response_truncated", "route": route})
        if "navigation" in a and "navigation" in b:
            actual_links = set().union(*a["navigation"].values())
            old_topmenu = set(b["navigation"].get("topmenu", []))
            missing_links = sorted((old_topmenu | expected_navigation) - actual_links)
            if missing_links:
                navigation_missing.append({"route": route, "items": missing_links[:80], "total": len(missing_links)})
        bc, ac = Counter(dict(b["controls"])), Counter(dict(a["controls"]))
        if route == "admin/status/logs/dmesg" and (corrected := kernel_label_changes(bc, ac)):
            changes.append({"kind": "corrected_label_targets", "route": route, "mapping": corrected})
            for old, new in corrected.items():
                bc[canonical(["label", {"for": old}])] -= 1
                bc[canonical(["label", {"for": new}])] += 1
        missing = bc - ac
        added = ac - bc
        if missing:
            items = []
            for signature, count in sorted(missing.items()):
                tag, attrs = json.loads(signature)
                summary = {"tag": tag, "missing_count": count}
                for key in ("id", "name", "type", "action", "href", "data-action", "data-command"):
                    if key in attrs:
                        summary[key] = attrs[key]
                items.append(summary)
            missing_controls.append({"route": route, "items": items[:40], "total": sum(missing.values())})
        if added:
            route_additions.append({"route": route, "total": sum(added.values())})
        bf, af = Counter(dict(b.get("view_fields", []))), Counter(dict(a.get("view_fields", [])))
        missing_fields = bf - af
        if missing_fields:
            missing_view_fields.append({
                "route": route,
                "items": [field for field, _ in sorted(missing_fields.items())[:80]],
                "total": sum(missing_fields.values()),
            })
        bt, at = Counter(dict(b["texts"])), Counter(dict(a["texts"]))
        missing_text = bt - at
        if missing_text:
            missing_texts.append({
                "route": route,
                "items": [text for text, _ in sorted(missing_text.items())[:40]],
                "total": sum(missing_text.values()),
            })
    if missing_controls:
        failures.append({"kind": "missing_controls", "routes": missing_controls})
    if unchecked:
        changes.append({"kind": "baseline_without_page_identity", "routes": unchecked})
    if navigation_missing:
        failures.append({
            "kind": "navigation_entries_missing",
            "note": "resolved old topmenu entries or visible menu leaf routes absent from candidate navigation DOM",
            "routes": navigation_missing,
        })
    if missing_view_fields:
        failures.append({"kind": "missing_view_fields", "routes": missing_view_fields})
    if missing_texts:
        # Labels and button captions may intentionally change with the visual
        # system, so keep these visible without misclassifying them as lost
        # functionality. Field/action signatures above are the hard contract.
        changes.append({"kind": "presentation_text", "routes": missing_texts})
    if status_changes:
        changes.append({"kind": "status_changes", "routes": status_changes})
    if route_additions:
        changes.append({"kind": "added_controls", "routes": route_additions})
    return {
        "schema": 1,
        "pass": not failures,
        "before_summary": before["summary"],
        "after_summary": after["summary"],
        "failures": failures,
        "changes": changes,
    }


@contextmanager
def profile_layers(args):
    if not args.profile:
        yield []
        return
    from profiles import materialize

    with tempfile.TemporaryDirectory(prefix="profile-", dir=args.work) as directory:
        overlay = Path(directory) / "overlay"
        for name in args.profile:
            try:
                materialize(name, overlay)
            except ValueError as error:
                raise SystemExit(str(error)) from error
        yield [overlay]


@contextmanager
def guest(args, extra_overlays=()):
    command = [
        sys.executable, str(args.guest), "restart", "--work", str(args.work),
        "--fixtures", str(args.fixtures), "--port", str(args.port),
    ]
    for overlay in args.overlay:
        command += ["--overlay", str(overlay)]
    for overlay in extra_overlays:
        command += ["--overlay", str(overlay)]
    if args.ip_tiny_repo:
        command += ["--ip-tiny-repo", str(args.ip_tiny_repo)]
    ready = False
    try:
        result = subprocess.run(command, text=True, capture_output=True)
        if result.returncode:
            # Do not include a wrapper's stdout in reports.
            raise SystemExit(f"guest start failed ({result.returncode}): {result.stderr.strip()[-2000:]}")
        ready = True
        yield
    finally:
        if not ready or not args.keep:
            subprocess.run(
                [sys.executable, str(args.guest), "stop", "--work", str(args.work)],
                text=True, capture_output=True, check=False,
            )


def load_routes(path: Path) -> list[str]:
    ledger = json.loads(path.read_text())
    routes = [page["luci_route"] for page in ledger["pages"]]
    if len(routes) != 42 or len(set(routes)) != 42:
        raise SystemExit(f"expected 42 unique concrete LuCI routes, got {len(routes)}")
    if any(not re.fullmatch(r"admin/[a-z0-9_/-]+", route) for route in routes):
        raise SystemExit("ledger contains a non-concrete route")
    return routes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--guest", type=Path, default=Path(__file__).with_name("guest.py"))
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--fixtures", type=Path, required=True)
    parser.add_argument("--overlay", type=Path, action="append", default=[])
    parser.add_argument("--ip-tiny-repo", type=Path, help="use the guest's offline ip-tiny provider")
    parser.add_argument(
        "--profile",
        action="append",
        default=[],
        help="opt-in public synthetic config overlay (see profiles.py --list)",
    )
    parser.add_argument("--port", type=int, default=18087)
    parser.add_argument("--ledger", type=Path, default=Path(__file__).resolve().parents[2] / "docs/reviews/homelab/ledger.json")
    parser.add_argument("--report", type=Path, help="write the current capture as JSON")
    parser.add_argument("--compare", type=Path, help="compare current capture against this earlier report")
    parser.add_argument("--keep", action="store_true", help="leave the disposable guest running")
    args = parser.parse_args()
    routes = load_routes(args.ledger)
    with profile_layers(args) as extra_overlays:
        with guest(args, extra_overlays):
            profiles = list(args.profile)
            if args.ip_tiny_repo:
                meta = json.loads((args.work / "current.json").read_text())
                profiles.append("ip-tiny:" + meta["ip_tiny_index"])
            current = capture(args.port, routes, profiles)
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(json.dumps(current, ensure_ascii=False, indent=2) + "\n")
    if args.ip_tiny_repo and current["routes"]["admin/status/routesj"]["availability"] != "reachable":
        raise SystemExit("ip-tiny guest did not render admin/status/routesj")
    if args.compare:
        baseline = json.loads(args.compare.read_text())
        result = compare(baseline, current)
        print(json.dumps(result, ensure_ascii=False, indent=2))
        if not result["pass"]:
            raise SystemExit(1)
    else:
        print(json.dumps(current["summary"], ensure_ascii=False))
    if args.keep:
        print(f"kept guest on 127.0.0.1:{args.port}", file=sys.stderr)


if __name__ == "__main__":
    main()
