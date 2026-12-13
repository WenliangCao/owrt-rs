"""Offline ubusd comparison for Linux CI: Python 3.10+, cc, json-c 0.18.

Run from repo root: python3 tools/audit/check_ubusd_acl.py REF NEW_OUTPUT
REF contains codeload tar.gz archives of openwrt/{libubox,ubus} at
7dd12784 and 24864e78 named libubox.tar.gz and ubus.tar.gz.
C runs on the host; cargo run honors the Rust target and runner environment.
"""
import argparse
import itertools
import json
from pathlib import Path
import shlex
import shutil
import subprocess as sp

from offline import HERE, cargo, snapshot, upstream


def build_reference(source, out):
    upstream(out / "libubox", source / "libubox.tar.gz",
             "f4d6b5511e66b56027ba818d2a0e1dfe544077909d54921ad7a27b37abbb3719")
    upstream(out / "ubus", source / "ubus.tar.gz",
             "2593c373bc43d7c7417d3585935913df0b375430a4365cec9f60a929e006b3af")
    flags = sp.check_output(
        ["pkg-config", "--static", "--cflags", "--libs", "json-c = 0.18"], text=True)
    units = "avl avl-cmp blob blobmsg blobmsg_json utils vlist safe_list".split()
    exe = out / "oracle"
    sp.run([
        "cc", "-std=gnu11", "-O2", "-ffunction-sections", "-fdata-sections", "-I.",
        "-DUBUS_MAX_MSGLEN=1048576", '-DUBUS_UNIX_SOCKET="unused"',
        HERE / "ubusd_acl.c", "ubus/ubusd_id.c", *(f"libubox/{u}.c" for u in units),
        *shlex.split(flags), "-Wl,--gc-sections", "-o", exe,
    ], cwd=out, check=True)
    return exe


def expose_parser(crate):
    # Only the released copy: factor the identical parser at the file I/O
    # boundary, supplying synthetic name resolution instead of invoking NSS.
    path = crate / "src/acl.rs"
    text = path.read_text()
    for old, new in [
        ("let doc = json::parse(&text)", """parse_document(&text, crate::sys::user_id, crate::sys::group_id)
}
pub(crate) fn parse_document(text: &str, user_id: fn(&str)->Option<u32>,
    group_id: fn(&str)->Option<u32>) -> io::Result<Vec<AclEntry>> {
    let doc = json::parse(text)"""),
        ("crate::sys::user_id(u)", "user_id(u)"),
        ("crate::sys::group_id(g)", "group_id(g)"),
    ]:
        if text.count(old) != 1:
            raise ValueError("unexpected released ACL parser")
        text = text.replace(old, new)
    path.write_text(text)


def cases(dnsmasq):
    def table(key, i):
        return key, {
            "methods": ["status", "list"] if i % 2 else ["*"],
            "acl": {"enabled": bool(i % 2), "order": i, "nested": {"mode": ["read", "list"]}},
        }

    user_keys = ["service.*", "service.a", "service.b", "service.z.list", "radio.query"]
    group_keys = ["service*", "service.b", "service.ba*", "radio.query"]
    user = {
        "user": "network", "group": "staff", "publish": ["hostapd.*", "service.a"],
        "subscribe": ["radio"], "send": ["update"], "listen": ["state.*"],
        "access": dict(table(k, i) for i, k in enumerate(user_keys)),
    }
    group = {
        "group": "staff", "subscribe": ["service.*"],
        "access": dict(table(k, i + 10) for i, k in enumerate(group_keys)),
    }
    group["access"]["service"] = {"tags": ["admin"]}
    docs = [dnsmasq, user, group]
    yield from ((doc,) for doc in docs)
    yield from itertools.permutations(docs)
    yield (group, user) * 4


def compare(oracle, crate, dnsmasq):
    paths = ["dnsmasq", "dnsmasq.dns", "hotplug.dhcp", "hotplug.neigh", "hotplug.tftp",
             "hostapd.wlan0", "hostapd.wlan1", "hostapd", "radio", "radio.query",
             "state.changed", "update", "other"]
    paths += ["service" + a + b for a in ("", ".a", ".b", ".ba", ".z")
              for b in ("", ".read", ".list", ".detail", ".x")]
    grants = queries = nonempty = wire = allocs = reallocs = 0
    for index, docs in enumerate(cases(dnsmasq)):
        lines = [json.dumps(doc, separators=(",", ":")) for doc in docs]
        data = "\n".join([*lines, "", *paths, ""]).encode()
        expected = sp.check_output([oracle], input=data).splitlines()
        actual = cargo(crate, "run", "--release", "--quiet", "--example", "projection",
                       input=data, stdout=sp.PIPE).stdout.splitlines()
        for path, c, rust in zip(paths, expected, actual, strict=True):
            row, a, r = rust.rsplit(b" ", 2)
            checks, payload = c.split(b" ")
            if row != c or len(checks) != 40:
                raise ValueError(f"projection mismatch: case={index} path={path}")
            grants += checks.count(b"1")
            queries += 1
            nonempty += bool(payload)
            wire += len(bytes.fromhex(payload.decode()))
            allocs += int(a)
            reallocs += int(r)
    if not (queries == 380 and 0 < grants < 40 * queries and nonempty > 0):
        raise ValueError("incomplete projection fixture")
    print(f"{40 * queries} checks ({grants} granted), {queries} query payloads "
          f"({nonempty} nonempty, {wire} bytes); warm alloc/realloc: {allocs}/{reallocs}")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("reference", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--candidate", default="HEAD")
    args = p.parse_args()
    out = args.output.resolve()
    out.mkdir()
    oracle = build_reference(args.reference, out)
    fixture = "packaging/openwrt/owrt-dnsmasq/files/dnsmasq_acl.json"
    paths = ("components/platform", "components/ubus", "components/ubusd", fixture)
    tree = out / "candidate"
    previous = out / "released"
    before = snapshot(previous, "v0.4.1", *paths)
    after = snapshot(tree, args.candidate, *paths)
    old = previous / "components/ubusd"
    crate = tree / "components/ubusd"
    expose_parser(old)
    example = "examples/acl_memory.rs"
    shutil.copy(crate / example, old / example)
    for sha, copy in [(before, old), (after, crate)]:
        print(sha, flush=True)
        cargo(copy, "run", "--release", "--quiet", "--example", "acl_memory")

    # Mount the observer only in the archived candidate, not in the daemon.
    shutil.copy(HERE / "ubusd_acl.rs", crate / "src/observer.rs")
    observer = crate / "src/acl_observed.rs"
    shutil.copy(crate / "src/acl.rs", observer)
    with observer.open("a") as f:
        f.write('\n#[path = "observer.rs"] pub(crate) mod observer;\n')
    source = (crate / "examples/acl_memory.rs").read_text().split("fn document(", 1)[0]
    source = source.replace("../src/acl.rs", "../src/acl_observed.rs")
    (crate / "examples/projection.rs").write_text(source + "fn main() { acl::observer::observe() }\n")
    compare(oracle, crate, json.loads((tree / fixture).read_text()))


if __name__ == "__main__":
    main()
