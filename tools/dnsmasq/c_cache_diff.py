#!/usr/bin/env python3
"""Compare the cache of dnsmasq-rs with the C cache, step by step.

Four C drivers link the unmodified cache.c and rfc1035.c of dnsmasq 2.93 with
OpenWrt's patches; five ignored Rust tests run the same commands through the
production cache. Both sides get the same frozen clock, so every answer, TTL,
counter and record order has to agree. No socket is opened.

Usage (Linux): c_cache_diff.py [--openwrt 25.12.7] --reference DIR --out NEWDIR [--sdk] [suite ...]
--sdk builds both sides for AArch64 musl. See tools/audit/README.md.
DIR is the output of build_reference.sh; docs/C_DIFFERENTIALS.md has the steps.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys

import c_cache_corpus as corpus

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]  # cargo runs here, where rust-toolchain.toml applies
SOURCES = {  # dnsmasq 2.93 with the two patches of OpenWrt 25.12.6
    "cache.c": "51379b75a3dcc80b629a3d92a5710b43b2a6c04fd13f4d7f56d01f5e7836255c",
    "rfc1035.c": "231f0b4989039ff4963f3916df22871dd13025dde65769465b2b3052ad807222",
    "dnsmasq.h": "318942419598f037a97611efbdea5aebba1e384b9a1ba5f7eded091c86e0e228",
    "config.h": "dacbe1f8d0e03d93e53a81901956b07ab7a5059d1e5db3225150a9688a1122da",
}
SOURCES_7 = {  # 2.93-r6, all 38 patches from OpenWrt 25.12.7
    "cache.c": "bc37897aa2372f9ee5fdc88e1e028bc05345f67b2d9f56156bf3ac59d3ca2c30",
    "rfc1035.c": "f8571cc5c6f0a2807204569b8a7a47e84255c605bf43f5d13b10238fed2c5aec",
    "dnsmasq.h": "1c32b7b09d6d16f3dc0ef58f83608bbe5c4f2f46bb3101b20df19d9a17f88b48",
    "config.h": SOURCES["config.h"],
}
RELEASES = {"25.12.6": SOURCES, "25.12.7": SOURCES_7}
COPTS = ["-DHAVE_UBUS", "-DHAVE_POLL_H", "-DNO_DHCP6", "-DNO_AUTH", "-DNO_IPSET", "-DNO_ID"]


def dns_name(packet: bytes, offset: int) -> tuple[str, int]:
    labels: list[bytes] = []
    seen: set[int] = set()
    cursor = offset
    resume: int | None = None
    for _ in range(256):
        if cursor >= len(packet) or cursor in seen:
            raise ValueError("DNS name pointer loop/truncation")
        seen.add(cursor)
        length = packet[cursor]
        cursor += 1
        if length == 0:
            return b".".join(labels).decode("ascii", errors="backslashreplace").lower(), resume or cursor
        if length & 0xC0 == 0xC0:
            if cursor >= len(packet):
                raise ValueError("truncated DNS pointer")
            target = ((length & 0x3F) << 8) | packet[cursor]
            cursor += 1
            resume = resume or cursor
            cursor = target
            continue
        if length > 63 or cursor + length > len(packet):
            raise ValueError("invalid DNS label")
        labels.append(packet[cursor : cursor + length])
        cursor += length
    raise ValueError("DNS name hop limit")


def rdata_semantics(packet: bytes, rrtype: int, start: int, end: int) -> object:
    data = packet[start:end]
    try:
        if rrtype in (2, 3, 4, 5, 7, 8, 9, 12, 39):
            name, consumed = dns_name(packet, start)
            if consumed == end:
                return [name]
        elif rrtype in (15, 18, 21, 36) and len(data) >= 2:
            name, consumed = dns_name(packet, start + 2)
            if consumed == end:
                return [data[:2].hex(), name]
        elif rrtype == 33 and len(data) >= 6:
            name, consumed = dns_name(packet, start + 6)
            if consumed == end:
                return [data[:6].hex(), name]
        elif rrtype == 6:
            first, consumed = dns_name(packet, start)
            second, consumed = dns_name(packet, consumed)
            if consumed + 20 == end:
                return [first, second, packet[consumed:end].hex()]
        elif rrtype == 35 and len(data) >= 4:
            cursor = start + 4
            fields: list[str] = []
            for _ in range(3):
                length = packet[cursor]
                cursor += 1
                fields.append(packet[cursor : cursor + length].hex())
                cursor += length
            replacement, consumed = dns_name(packet, cursor)
            if consumed == end:
                return [data[:4].hex(), *fields, replacement]
    except (IndexError, ValueError):
        pass
    return data.hex()


def dns_semantics(row: str) -> object:
    """A packet without its compression and letter case; everything else counts."""
    if row == "NONE":
        return None
    packet = bytes.fromhex(row)
    if len(packet) < 12:
        raise ValueError("short DNS packet")
    ident, flags, qd, an, ns, ar = struct.unpack_from("!6H", packet)
    pos = 12
    questions = []
    for _ in range(qd):
        name, pos = dns_name(packet, pos)
        if pos + 4 > len(packet):
            raise ValueError("truncated question")
        qtype, qclass = struct.unpack_from("!HH", packet, pos)
        pos += 4
        questions.append([name, qtype, qclass])
    sections = []
    for section, count in (("answer", an), ("authority", ns), ("additional", ar)):
        records = []
        for _ in range(count):
            owner, pos = dns_name(packet, pos)
            if pos + 10 > len(packet):
                raise ValueError("truncated RR header")
            rrtype, rrclass, ttl, rdlength = struct.unpack_from("!HHIH", packet, pos)
            start = pos + 10
            end = start + rdlength
            if end > len(packet):
                raise ValueError("truncated RR data")
            records.append([owner, rrtype, rrclass, ttl, rdata_semantics(packet, rrtype, start, end)])
            pos = end
        sections.append([section, records])
    return {"id": ident, "flags": flags, "questions": questions, "sections": sections}


def c_flags(reference):
    # Assertion paths otherwise shift the pointer-bearing typestr table and
    # change bucket and alias outcomes just by moving the checkout.
    return [*COPTS, '-DVERSION="2.93"', "-O2",
            f"-ffile-prefix-map={REPO}=/src", f"-ffile-prefix-map={reference}=/ref"]


def build_c(reference, driver, out):
    objects = reference / "dnsmasq"
    renamed = out / "dnsmasq-renamed.o"
    if not renamed.exists():
        subprocess.run(["objcopy", "--redefine-sym", "main=reference_main", objects / "dnsmasq.o", renamed], check=True)
    parts = [p for p in sorted(objects.glob("*.o")) if p.name != "dnsmasq.o"]
    if "cache_" in driver and "transfer" in driver:
        # These two include cache.c themselves to reach its static functions.
        parts = [p for p in parts if p.name != "cache.o"]
    deps, binary = reference / "deps", out / Path(driver).stem
    subprocess.run(["cc", *c_flags(reference), "-Wall", "-Wextra", "-Werror", f"-I{objects}",
                    f"-I{deps / 'include'}", HERE / driver, *parts, renamed, f"-L{deps / 'lib'}",
                    f"-Wl,-rpath,{deps / 'lib'}", "-lubus", "-lubox", "-o", binary], check=True)


def build_sdk(reference, drivers, out):
    """Recompile the reference source set. Never link host objects into an SDK test."""
    cc = os.environ["CC_aarch64_unknown_linux_musl"]
    objects = reference / "dnsmasq"
    flags = [cc, *c_flags(reference), "-ffunction-sections", "-fdata-sections",
             f"-I{objects}", f"-I{reference / 'deps/include'}"]
    parts = []
    for native in sorted(objects.glob("*.o")):
        target = out / native.name
        rename = ["-Dmain=reference_main"] if native.name == "dnsmasq.o" else []
        subprocess.run([*flags, *rename, "-c", native.with_suffix(".c"), "-o", target], check=True)
        parts.append(target)
    # The drivers enter cache code directly, not the service entry point. Link
    # only reachable sections. Any missing dependency is a hard linker error.
    for driver in drivers:
        inputs = [obj for obj in parts if obj.name != "cache.o" or "transfer" not in driver]
        subprocess.run([*flags, "-Wall", "-Wextra", "-Werror", HERE / driver, *inputs,
                        "-static", "-Wl,--gc-sections", "-o", out / Path(driver).stem], check=True)


def build_rust():
    version = subprocess.run(["cargo", "-V"], cwd=REPO, check=True, capture_output=True, text=True).stdout
    if "huacnlee/cargo" not in version:
        raise SystemExit("this repository needs huacnlee/cargo: " + version)
    build = subprocess.run(["cargo", "test", "--locked", "--manifest-path", "components/dnsmasq/Cargo.toml", "--lib", "--no-run",
                            "--message-format=json-render-diagnostics"], cwd=REPO, check=True, stdout=subprocess.PIPE, text=True).stdout
    tests = [row["executable"] for row in map(json.loads, build.splitlines())
             if row.get("executable") and row["profile"]["test"]]
    if len(tests) != 1:
        raise SystemExit(f"expected one test executable, cargo named {tests}")
    return tests[0]


def verify_ptr_order(rows, diagnostics):
    """Independently check the three-PTR fixture, not an equivalence waiver.

    cache_find_by_addr scans buckets upward and promotes to the LRU head.
    In a collision, distinct names are prepended. Child commit processes the
    pending chain backwards; importing its output reverses the order again.
    The mixer includes pointer bytes, so use each process's reported buckets.
    """
    pairs = [line.split()[2:] for line in diagnostics.splitlines() if line.startswith("CH HASH ")]
    if len(pairs) != 3 or len({name for name, _ in pairs}) != 3:
        raise SystemExit("expected three distinct PTR bucket observations")
    for stage, pending in [("CH", reversed(pairs)), ("P2", pairs)]:
        expected = [name for name, _ in sorted(pending, key=lambda p: -int(p[1]))]
        # The command immediately after lookup dumps the promoted LRU.
        hits = [i for i, line in enumerate(rows) if line.startswith(stage + " A ")]
        if len(hits) != 1 or hits[0] + 1 >= len(rows):
            raise SystemExit(f"{stage}: missing address lookup or LRU")
        for i, op, field in [(hits[0], "A", 0), (hits[0] + 1, "T", 1)]:
            words = rows[i].split(" | ")[0].split()
            if words[:2] != [stage, op] or [w.split(":")[field] for w in words[2:]] != expected:
                raise SystemExit(f"{stage} {op}: expected {expected} from {pairs}, got {rows[i]}")


def run_rust(binary, test, prefix, env, *, ordering=False):
    result = subprocess.run([*binary, test, "--ignored", "--exact", "--nocapture", "--test-threads=1"],
                            env={**os.environ, **{k: str(v) for k, v in env.items()}}, capture_output=True, text=True)
    if result.returncode or "test result: ok. 1 passed" not in result.stdout:
        raise SystemExit(f"{test} did not run and pass:\n{result.stdout[-2000:]}{result.stderr[-2000:]}")
    # libtest puts its own words in front of the first line of the test.
    lines = [line.removeprefix(f"test {test} ... ") for line in result.stdout.splitlines()]
    rows = [line for line in lines if line.startswith(prefix)]
    if ordering:
        verify_ptr_order(rows, result.stderr)
    return rows


def run_c(binary, arguments, text="", *, ordering=False):
    result = subprocess.run([*binary, *arguments], input=text, capture_output=True, text=True, check=True)
    rows = result.stdout.splitlines()
    if ordering:
        verify_ptr_order(rows, result.stderr)
    return rows


def meaning(command, line):
    """What a driver's line says: packets decoded, everything else verbatim."""
    if command.startswith("Q "):
        return dns_semantics(line)
    if command.startswith("T "):
        tag, stale, filtered, reply = line.split(" ", 3)
        return [tag, stale, filtered, dns_semantics(reply)]
    return line


class Comparison:
    def __init__(self, suite):
        self.suite, self.steps, self.different, self.unstable = suite, 0, 0, 0

    def add(self, label, commands, run_again, rust):
        """Require one complete C execution to witness the Rust transcript.

        The two known process-dependent families can vary with hash buckets.
        Individual steps from different runs, sorted words and shuffled counters
        are not a witness for the state transitions in one execution.
        """
        first = run_again()
        n = len(first)
        if n != len(rust) or (commands and len(commands) != n) or not n:
            raise SystemExit(f"{self.suite} {label}: {len(commands)} commands, {n} C and {len(rust)} Rust lines")
        self.steps += n

        def differences(rows):
            if len(rows) != n:
                raise SystemExit(f"{self.suite} {label}: retry length changed from {n} to {len(rows)}")
            return [i for i, (actual, expected) in enumerate(zip(rows, rust))
                    if meaning(commands[i] if commands else "", actual) !=
                    meaning(commands[i] if commands else "", expected)]

        changed = differences(first)
        if not changed:
            return
        if ((self.suite == "reverse-transfer" and label == "multiple-ptr-export-order") or
                (self.suite == "lease-insert" and label.startswith("fqdn-short-republication-"))):
            for _ in range(32):
                if not differences(run_again()):
                    self.unstable += len(changed)
                    return

        self.different += len(changed)
        for i in changed:
            command = commands[i] if commands else ""
            print(f"DIFF {self.suite} {label} step {i} {command[:60]}")
            print(f"     C    {first[i]}\n     Rust {rust[i]}")


def stream_suite(compare, label, config, commands, oracle, rust, test, marker, variables, folder):
    """Commands on standard input for C, in a file for Rust."""
    folder.mkdir(parents=True)
    conf, source = folder / "config", folder / "commands"
    conf.write_text(config)
    source.write_text("\n".join(commands) + "\n")
    paths = {"config": conf, "commands": source}
    got = run_rust(rust, test, marker, {name: paths[what] for name, what in variables.items()})
    compare.add(label, commands, lambda: run_c(oracle, ["-C", conf], source.read_text()),
                [line.removeprefix(marker) for line in got])


def answers(compare, oracle, rust, out):
    rows = [command for _, command in corpus.answers()]
    rows += ["RESET"]
    for index in range(160):
        host = f"pressure{index}.test"
        rows.append(f"P 100 512 {corpus.packet(host, 1, 0x8180, [(host, 1, 120, bytes([192, 0, 2, 1]))]).hex()}")
    rows += [f"Q 100 512 {corpus.packet(f'pressure{index}.test', 1).hex()}" for index in range(145, 160)] + ["RESET"]
    rows = [entry for row in rows for entry in (row, "M")]  # the counters after every step
    stream_suite(compare, "all", "no-hosts\nno-resolv\ncache-size=150\nneg-ttl=30\n", rows, oracle, rust,
                 "dns::daemon::cache_tests::exact_c_oracle_driver", "CACHE_ORACLE ",
                 {"DNSMASQ_CACHE_ORACLE_INPUT": "commands"}, out / "all")


def stale(compare, oracle, rust, out):
    for profile in corpus.stale_profiles():
        config = (f"no-hosts\nno-resolv\ncache-size={profile['cache_size']}\nneg-ttl={profile['negative_ttl']}\n"
                  f"min-cache-ttl={profile['min_cache_ttl']}\nmax-cache-ttl={profile['max_cache_ttl']}\n"
                  f"max-ttl={profile['max_reply_ttl']}\n")
        if profile["stale_seconds"] is not None:
            config += f"use-stale-cache={profile['stale_seconds']}\n"
        stream_suite(compare, profile["label"], config, [row["command"] for row in corpus.stale(profile)], oracle, rust,
                     "dns::daemon::stale_tests::exact_c_stale_driver", "STALE_ORACLE ",
                     {"DNSMASQ_STALE_CONFIG": "config", "DNSMASQ_STALE_INPUT": "commands"}, out / profile["label"])


def lease_insert(compare, oracle, rust, out):
    for label, extra, commands in corpus.lease_insert():
        config = "no-hosts\nno-resolv\nno-round-robin\ncache-size=64\nneg-ttl=60\nlocal-ttl=37\n" + extra
        stream_suite(compare, label, config, commands, oracle, rust,
                     "dns::daemon::lease_cache_tests::exact_c_lease_cache_driver",
                     "LEASE_CACHE_ORACLE ", {"DNSMASQ_LEASE_CACHE_CONFIG": "config", "DNSMASQ_LEASE_CACHE_INPUT": "commands"},
                     out / label)


def transfers(cases, test, variable):
    """A child fills its cache and sends it to the parent through a pipe."""
    def suite(compare, oracle, rust, out):
        for case in cases():
            folder = out / case["label"]
            folder.mkdir(parents=True)
            stages = ["pre", "child", "between", "after"]
            (folder / "config").write_text(f"no-hosts\nno-resolv\ncache-size={case['capacity']}\n{case['config']}")
            for stage in stages:
                (folder / stage).write_text("".join(line + "\n" for line in case[stage]))
            arguments = [*(folder / name for name in ["config", *stages]), str(case["now"])]
            ordering = case.get("ordering", False)
            got = run_rust(rust, test, ("P0 ", "P1 ", "R ", "CH ", "P2 "),
                           {variable + "_CASE": folder, variable + "_NOW": case["now"]},
                           ordering=ordering)
            compare.add(case["label"], [], lambda: run_c(oracle, arguments, ordering=ordering), got)
            if ordering:
                print("ORDER: both bucket and LRU checks passed; cross-process comparison is separate")
    return suite


SUITES = {  # name: (C driver, comparison)
    "answers": ("cache_answer_driver.c", answers),
    "stale": ("cache_answer_driver.c", stale),
    "lease-insert": ("lease_names_driver.c", lease_insert),
    "transfer": ("cache_transfer_driver.c", transfers(
        corpus.transfer, "dns::cache::transfer_tests::exact_c_transfer_probe", "DNSMASQ_CACHE_TRANSFER")),
    "reverse-transfer": ("cache_reverse_transfer_driver.c", transfers(
        corpus.reverse_transfer, "dns::cache::reverse_transfer_tests::exact_c_reverse_transfer_probe",
        "DNSMASQ_REVERSE_TRANSFER")),
}


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--openwrt", choices=RELEASES, default="25.12.6")
    p.add_argument("--reference", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--sdk", action="store_true")
    p.add_argument("suites", nargs="*", default=list(SUITES))
    a = p.parse_args()
    reference, out = a.reference.resolve(), a.out.resolve()
    if unknown := set(a.suites) - set(SUITES):
        p.error("unknown suite: " + " ".join(sorted(unknown)))
    for name, expected in RELEASES[a.openwrt].items():
        if hashlib.sha256((reference / "dnsmasq" / name).read_bytes()).hexdigest() != expected:
            raise SystemExit(f"{reference}/dnsmasq/{name} is not the OpenWrt {a.openwrt} source")
    print(f"OpenWrt {a.openwrt} reference checked")
    # The Rust tests insist that their input lies below a directory `private`.
    work = out / "private"
    work.mkdir(parents=True)
    drivers = sorted({SUITES[name][0] for name in a.suites})
    if a.sdk:
        if os.environ.get("CARGO_BUILD_TARGET") != "aarch64-unknown-linux-musl":
            p.error("--sdk requires CARGO_BUILD_TARGET=aarch64-unknown-linux-musl")
        runner = [os.environ["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER"]]
        build_sdk(reference, drivers, out)
    else:
        runner = []
        for driver in drivers:
            build_c(reference, driver, out)
    for driver in drivers:
        binary = out / Path(driver).stem
        print(f"{binary.name} sha256={hashlib.sha256(binary.read_bytes()).hexdigest()}")
    rust = [*runner, build_rust()]
    failed = False
    for name in a.suites:
        driver, suite = SUITES[name]
        compare = Comparison(name)
        suite(compare, [*runner, out / Path(driver).stem], rust, work / name)
        failed |= compare.different > 0
        print(f"{name}: {compare.steps} steps, {compare.different} differ, "
              f"{compare.unstable} where C varies between runs")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
