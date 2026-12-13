"""Check C RR filtering and, separately, completed UDP events vs released Rust.

Usage: python3 tools/audit/check_dns.py DNSMASQ_REFERENCE NEW_OUTPUT
Use build_reference.sh output, not the directory containing the source archives.
"""
import argparse
import hashlib
import itertools
import os
from pathlib import Path
import shutil
import struct
import subprocess as sp
import sys

from offline import HERE, cargo, snapshot

sys.path.insert(0, str(HERE.parent / "dnsmasq"))
import c_cache_diff as reference


def install_events(crate):
    # Mount a child in both archives, without changing the daemon's API.
    src = crate / "src/dns"
    shutil.copy(HERE / "dns_event_probe.rs", src)
    with (src / "daemon.rs").open("a") as f:
        f.write('\n#[path = "dns_event_probe.rs"] pub mod audit;\n')
    (crate / "examples").mkdir(exist_ok=True)
    for name in ("dns_event_time", "dns_event_heap"):
        shutil.copy(HERE / f"{name}.rs", crate / "examples")


def records():
    """IN A + optional CNAME, additional mixed records for an ANY question.
    Include owners pointing into an earlier answer and an additional owner
    pointing into the authority RDATA, so elision must either relocate the
    retained pointer or preserve a whole answer, not just adjust counts.
    """
    name = b"\x05reply\x04test\0"
    qptr = b"\xc0\x0c"

    def rr(owner, kind, body, cls=1):
        return owner + struct.pack("!HHIH", kind, cls, 60, len(body)) + body

    def word(n):
        return struct.pack("!H", n)

    def ptr(n):
        return word(n | 0xc000)

    for qtype, owner, count, cname, opt in itertools.product(
            (1, 255), (name, qptr), (1, 4, 20), (False, True), (False, True)):
        q = name + word(qtype) + word(1)
        answers = []
        if cname:
            target = b"\x05alias\x04test\0"
            ans = rr(owner, 5, target)
            owner = ptr(12 + len(q) + len(ans) - len(target))
            answers.append(ans)
        answers += [rr(owner, 1, bytes([192, 0, 2, i])) for i in range(1, count + 1)]
        if qtype == 255:
            answers += [
                rr(owner, 28, bytes(15) + b"\1"),
                rr(owner, 16, b"\x03abc"),
                rr(owner, 15, word(1) + qptr),
            ]
        authority = rr(b"\xc0\x12", 2, b"\x02ns\xc0\x12")
        start = 12 + len(q) + sum(map(len, answers))
        extra = rr(ptr(start + len(authority) - 5), 1, b"\xc0\x00\x02\x32")
        if opt:
            extra += b"\0" + word(41) + word(1232) + bytes(6)
        header = struct.pack("!6H", 18, 0x8180, 1, len(answers), 1, 1 + opt)
        packet = header + q + b"".join(answers) + authority + extra
        for kind in (0, 1, 28, 5, 15, 16, 2, 255):
            yield word(kind) + word(len(packet)) + packet


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("reference", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--candidate", default="HEAD")
    args = p.parse_args()
    ref, out = args.reference.resolve(), args.output.resolve()
    out.mkdir()
    hashes = {
        **reference.SOURCES,
        "rrfilter.c": "38f4c92a5529cf45c8011d35876214fc0a5a09b9d840c435f617f42a9e7d364d",
        "util.c": "33920165ef3e92f65d1cab75fe8da7772ad7389b37da79ba881957080f12f973",
    }
    for file, sha in hashes.items():
        if hashlib.sha256((ref / "dnsmasq" / file).read_bytes()).hexdigest() != sha:
            raise ValueError(file)
    target = os.environ.get("CARGO_BUILD_TARGET", "")
    runner = []
    driver = str(HERE / "dns_filter.c")
    if target:
        if target != "aarch64-unknown-linux-musl":
            raise ValueError(target)
        runner = [os.environ["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER"]]
        reference.build_sdk(ref, [driver], out)
    else:
        reference.build_c(ref, driver, out)
    cases = list(records())
    data = b"".join(cases)

    def run(exe):
        result = sp.check_output([*runner, exe], input=data, timeout=90)
        pos = 0
        counts = [0, 0, 0]
        for packet in cases:
            matches, size = struct.unpack_from("!HH", result, pos)
            pos += 4 + size
            if not (12 <= size <= len(packet) - 4):
                raise ValueError("invalid response length")
            counts[0 if not matches else 1 if size + 4 == len(packet) else 2] += 1
        if pos != len(result) or counts != [192, 48, 144]:
            raise ValueError((pos, len(result), counts))
        return result

    expected = run(out / "dns_filter")
    for label, rev in [("released", "v0.4.1"), ("new", args.candidate)]:
        tree = out / label
        print(snapshot(tree, rev, "components"))
        crate = tree / "components/dnsmasq"
        install_events(crate)
        shutil.copy(HERE / "dns_filter.rs", crate / "examples")
        cargo(crate, "build", "--quiet", "--release", "--example", "dns_filter",
              "--example", "dns_event_time")
        examples = crate / "target" / target / "release/examples"
        if run(examples / "dns_filter") != expected:
            raise ValueError(f"{label}: C/Rust filter transcript mismatch")
        transcript = sp.check_output([*runner, examples / "dns_event_time", "--verify"], timeout=90)
        if len(transcript.splitlines()) != 22 * 3 * 4 * 2:
            raise ValueError("incomplete UDP event comparison")
        (out / f"{label}.txt").write_bytes(transcript)
        if label == "released":
            baseline = transcript
        elif transcript != baseline:
            raise ValueError("UDP event mismatch: compare released.txt and new.txt")
    print(f"{len(cases)} C filters ({len(expected)} bytes), 528 Rust UDP event comparisons")


if __name__ == "__main__":
    main()
