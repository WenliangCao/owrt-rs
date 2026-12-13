"""Positive offline wire oracles. Requires host json-c 0.18 even in SDK mode.

python3 -B tools/audit/check_wire.py REF NEW_OUTPUT
REF contains libubox.tar.gz and ubox.tar.gz, pinned codeload sources.
"""
import argparse
import ctypes as ct
import json
import os
from pathlib import Path
import random
import subprocess as sp

from offline import HERE, cargo, snapshot, upstream

# The ubox ring implementation references its optional tracing support.
# No tracing or service initialization is part of the comparison.
UDEBUG = r'''
#include <stdbool.h>
#include "libubox/udebug.h"
struct udebug_ubus;
struct blob_attr;
struct udebug_ubus_ring {
    struct udebug_buf *buf;
    const struct udebug_buf_meta *meta;
    int default_entries, default_size;
};
#define udebug_ubus_apply_config(...) abort()
#define udebug_ubus_ring_init(...) abort()
'''

POLICY = r'''
#[test]
fn log_policy_fixture() {
    let mut data = include_bytes!("CASES").as_slice();
    for i in 0..1296 {
        let n = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
        let row = &data[4..4+n];
        data = &data[4+n..];
        let options = ReadOptions::parse(row);
        let text = std::str::from_utf8(write_event(row).unwrap_or(b"-")).unwrap();
        println!("CASE {} {} {} {} {}", i, options.lines.unwrap_or(-100),
                 options.stream as u8, options.oneshot as u8, text);
    }
    assert!(data.is_empty());
}
'''


def reference(ref, out, target):
    upstream(out / "libubox", ref / "libubox.tar.gz",
             "f4d6b5511e66b56027ba818d2a0e1dfe544077909d54921ad7a27b37abbb3719")
    upstream(out / "ubox", ref / "ubox.tar.gz",
             "7300ab5a1f27287a926e45615a5b23685fc599c58bab1cb04b1e36caa1967a43")
    (out / "udebug.h").write_text(UDEBUG)
    cc = [os.environ["CC_aarch64_unknown_linux_musl"], "-static"] if target else ["cc"]
    exe = out / "wire"
    sp.run([*cc, "-std=gnu11", "-O2", "-ffunction-sections", "-fdata-sections",
            "-I.", "-Ilibubox", HERE / "wire.c", "libubox/blob.c", "libubox/blobmsg.c",
            "libubox/utils.c", "libubox/md5.c", "-Wl,--gc-sections", "-o", exe],
           cwd=out, check=True)
    return exe


def json_inputs():
    rng = random.Random(44)
    for n in [0, 1, 7, 8, 15, 16, 31, 32, 33, 48, 63, 64, 65, 66, 95, 96, 97, 128, 255, 256, 512]:
        for mode in range(4):
            order = list(range(n))
            if mode == 1:
                order.reverse()
            if mode >= 2:
                rng.shuffle(order)
            fields = [f'"host{i}":{i}' for i in order]
            if mode == 3:
                fields += [rf'"\u0068ost{i}":[true,null,"héllo"]' for i in order[::3]]
            yield "{" + ",".join(fields) + "}"
    for n in [16, 17, 24, 25, 48, 49, 96, 97]:
        for order in (range(n), reversed(range(n))):
            fields = [f'"k{i:03}":{i}' for i in order]
            fields += [rf'"\u006b{n - 1:03}":false', '"k000":"updated"']
            yield "{" + ",".join(fields) + "}"
    for n in [*range(33), 63, 64, 65, 127, 255, 1024]:
        for value in [r'\uD83D\uDE00', r'\/\b\f\n\r\t\"\\', r'\u0000\u00ff', r'\u2603', 'aé/汉字']:
            yield '["' + 'x' * n + value + 'abc",{},true,1]'
    for n in [15, 16, 17, 18, 24, 25, 32, 63, 64, 65, 66, 96, 128, 255, 256, 512, 1024]:
        for prefix, suffix in [('network.interface.', '.dhcp.label-end'), ('', '-status'),
                               ('bridge-', ''), ('éç/', '名'),
                               ('network.interface.', '.dhcp.profile.address.options.client.config.label-end')]:
            for mode in range(3):
                order = list(range(n))
                if mode == 1:
                    order.reverse()
                if mode == 2:
                    rng.shuffle(order)
                names = [prefix + f"{i:04}" + suffix for i in order]
                fields = [json.dumps(name, ensure_ascii=False) + f":{i}"
                          for name, i in zip(names, order, strict=True)]
                fields += [json.dumps(name) + ':["update",true]' for name in names[::3]]
                yield "{" + ",".join(fields) + "}"


def typed(line):
    # Preserve order, object/array shape and the distinction between true and 1.
    return json.loads(line, object_pairs_hook=tuple, parse_int=lambda s: ("integer", s),
                      parse_float=lambda s: ("float", s))


def json_reference(rows):
    lib = ct.CDLL("libjson-c.so.5")

    def bind(name, result, *args):
        func = getattr(lib, name)
        func.restype, func.argtypes = result, list(args)
        return func

    if bind("json_c_version", ct.c_char_p)() != b"0.18":
        raise ValueError("expected json-c 0.18")
    parse = bind("json_tokener_parse", ct.c_void_p, ct.c_char_p)
    render = bind("json_object_to_json_string_ext", ct.c_char_p, ct.c_void_p, ct.c_int)
    release = bind("json_object_put", ct.c_int, ct.c_void_p)
    for row in rows:
        obj = parse(row)
        if not obj:
            raise ValueError("C did not accept a JSON fixture")
        try:
            yield typed(render(obj, 0))
        finally:
            release(obj)


def count_blobs(data):
    count = 0
    while data:
        n = int.from_bytes(data[:4], "big") & 0xffffff
        if not 4 <= n <= len(data):
            raise ValueError("bad C output length")
        data = data[n:]
        count += 1
    return count


def policy(tree, cases, expected, errors):
    src = tree / "components/logd/src"
    (src / "CASES").write_bytes(cases.read_bytes())
    with (src / "main.rs").open("a") as f:
        f.write(POLICY)
    run = cargo(src.parent, "test", "--bin", "logd-rs", "--", "--exact",
                "log_policy_fixture", "--nocapture", stdout=sp.PIPE)
    rows = [r.split(b"CASE ", 1)[1] for r in run.stdout.splitlines() if b"CASE " in r]
    wrong = sum(a != b for a, b in zip(expected, rows, strict=True))
    if len(rows) != 1296 or wrong != errors:
        raise ValueError((tree.name, len(rows), wrong))
    print(tree.name, len(rows), "policy rows,", wrong, "mismatches")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("reference", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--candidate", default="HEAD")
    # First extraction of logd options, before fixing duplicate semantics.
    p.add_argument("--before-policy", default="417b83b2")
    args = p.parse_args()
    target = os.environ.get("CARGO_BUILD_TARGET", "")
    if target not in ("", "aarch64-unknown-linux-musl"):
        raise ValueError(target)
    runner = [os.environ["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER"]] if target else []
    out = args.output.resolve()
    out.mkdir()
    c = reference(args.reference, out, target)

    def run(exe, *params, data=None):
        return sp.check_output([*runner, exe, *params], input=data, timeout=90)

    hashes, blobs = run(c, "digest"), run(c, "blob")
    if len(hashes) != 1034 * 16 or count_blobs(memoryview(blobs)) != 1320:
        raise ValueError("short reference output")
    cases = out / "cases.bin"
    expected = run(c, "policy", cases).splitlines()
    rows = [row.encode() for row in json_inputs()]
    values = list(json_reference(rows))
    def windows(exe):
        result = []
        for capacity, lines in [("2048", "35"), ("16384", "512"), ("16384", "1000")]:
            result.extend(run(exe, "history", capacity, lines).splitlines())
        # The 2 MiB migration and a historical retained boot count are
        # documented in v0.3.2. Also cover wrap with the mixed-width inputs.
        for lines in (653, 32768):
            final = run(exe, "history", "2097152", str(lines)).splitlines()
            if len(final) != 11 or not all(r.startswith(f"{lines - 1} ".encode()) for r in final):
                raise ValueError("incomplete large-ring comparison")
            result.extend(final)
        return result

    # R83 uses a 4 KiB ring with no live sources. Exercise its exact event
    # lengths, final suffix and IDs in memory, not its privileged launcher.
    def r83(exe):
        bodies = []
        for i in range(320):
            tail = ("L" * 900 if i % 17 == 0 else
                    "M" * 300 if i % 17 == 3 else "s" * (20 + i * 7 % 100))
            bodies.append(f"r{i}_{tail}".encode())
        records = run(exe, "r83", data=b"\n".join(bodies) + b"\n")
        full, limited = (row.split() for row in records.splitlines())
        expected = [f"{i}:{len(row) + 1}:".encode() + row for i, row in enumerate(bodies)]
        if (full[:2] != [b"319", b"0"] or limited[:2] != [b"319", b"5"]
                or len(full) < 7 or full[2:] != expected[-(len(full) - 2):]
                or limited[2:] != expected[-5:]):
            raise ValueError("wrong R83 fixture suffix")
        return full[2:]

    retained = r83(c)
    history = {}
    paths = ("components/ubus", "components/platform", "components/logd")
    snapshot(out / "before-policy", args.before_policy, *paths)
    policy(out / "before-policy", cases, expected, 976)
    for label, rev in [("old", "v0.4.1"), ("new", args.candidate)]:
        tree = out / label
        sha = snapshot(tree, rev, *paths)
        crate = tree / "components/ubus"
        code = (HERE / "wire.rs").read_text()
        if label == "old":
            code = code.replace("row.text_with_nul()", "row.text")
        (crate / "examples").mkdir(exist_ok=True)
        (crate / "examples/wire.rs").write_text(code)
        cargo(crate, "build", "--release", "--quiet", "--example", "wire")
        exe = crate / "target" / target / "release/examples/wire"
        if hashes != run(exe, "digest") or blobs != run(exe, "blob"):
            raise ValueError((sha, "MD5 or blob bytes"))
        output = run(exe, "json", data=b"\n".join(rows) + b"\n")
        if len(values) != 550 or list(map(typed, output.splitlines())) != values:
            raise ValueError((sha, "JSON type, value or order"))
        if label == "old":
            previous = output
        elif previous != output:
            raise ValueError("changed serialization bytes")
        print(sha, "1034 MD5, 1320 blob, 550 JSON")
        history[label] = windows(exe)
        if r83(exe) != retained:
            raise ValueError((label, 'R83 retained set differs from ubox'))
        if label == "new":
            policy(tree, cases, expected, 0)

    print("R83 mixed fixture:", len(retained), "retained; read five is the exact suffix")
    if len(history["old"]) != 3718 or history["new"] != history["old"]:
        raise ValueError("Rust window regression")
    c_rows = windows(c)
    diffs = [a for a, b in zip(c_rows, history["new"], strict=True) if a != b]
    if len(diffs) != 11 or any(not (r.startswith(b"814 ") and r.endswith(b" SENTINEL"))
                              for r in diffs):
        raise ValueError("unexpected ubox ring outcome")
    print("3718 Rust windows; 3707 also match ubox, 11 known C zero-size sentinels")


if __name__ == "__main__":
    main()
