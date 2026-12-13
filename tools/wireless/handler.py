#!/usr/bin/env python3
"""Independent host render measurements. Never starts netifd or operates a radio."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import re
import resource
import shutil
import statistics
import subprocess
import tempfile
import time

from build import source
from check import HERE, REPO, check_pins, compact, prepare, variants

ARCHIVE = "8c6f586f90e704827dc8736bf3726d15989a978c6a726a52d51e33f8019403b6"
CASES = ("floor", "base", "multi", "ap-sta", "transition", "unchanged")


def interpreter(archive, work, include):
    """Pinned ucode files, size-optimized ELF with host libjson-c and libmd."""
    assert hashlib.sha256(archive.read_bytes()).hexdigest() == ARCHIVE
    src = work/"source"
    src.mkdir()
    subprocess.run(["tar", "--zstd", "-xf", archive, "-C", src, "--strip-components=1"],
                   check=True)
    # Minimum declarations for systems that have the runtime but not libmd-dev.
    # No substitute implementation; call host libmd.so.0 for the real hashes.
    for header, functions in [("md5", ["MD5"]), ("sha1", ["SHA1"]),
                              ("sha2", ["SHA256", "SHA384", "SHA512"])]:
        lines = ["#include <stdint.h>", "#include <stddef.h>"]
        if header == "sha2":
            lines.append("#define SHA512_DIGEST_STRING_LENGTH 129")
        for func in functions:
            lines.extend([f"char *{func}Data(const uint8_t *,size_t,char *);",
                          f"char *{func}File(const char *,char *);"])
        (src/(header+".h")).write_text("\n".join(lines)+"\n")
    flags = ["cc", "-Os", "-DNDEBUG", "-D_GNU_SOURCE", "-ffunction-sections",
             "-fPIC", "-Wl,--gc-sections", "-DHAVE_PARSE_END", "-DHAVE_ARRAY_EXT",
             "-DHAVE_JSON_UINT64", '-DLIB_SEARCH_PATH="./*.so", "./*.uc"',
             "-Iinclude", "-I.", "-I"+str(include.resolve())]
    def cc(output, *extra):
        subprocess.run([*flags, "-o", work/output, *extra], cwd=src, check=True)
    cc("libucode.so", "-shared", "lexer.c", "lib.c", "vm.c", "chunk.c", "vallist.c",
       "compiler.c", "source.c", "types.c", "program.c", "platform.c", "-l:libjson-c.so.5", "-lm", "-ldl")
    cc("ucode", "main.c", "-L"+str(work), "-Wl,-rpath,$ORIGIN", "-lucode",
       "-l:libjson-c.so.5", "-lm", "-ldl")
    cc("fs.so", "-shared", "lib/fs.c")
    cc("digest.so", "-shared", "lib/digest.c", "-l:libmd.so.0")


MEM = r"""
import * as actual from 'fs';
function memory() {
    printf("MEM=%J\n",[actual.readfile("/proc/self/status"),actual.readfile("/proc/self/smaps_rollup")]);
}
"""


def host_adapter(work, root):
    prepare(root, work)
    # Three imports have no live calls outside the mocked OS boundaries.
    # Keep module loading deterministic and do not load host bus/rtnl modules.
    (work/"unused.uc").write_text("export const unused=0;\n")
    for p in list(work.glob("*.uc"))+list((work/"wifi").glob("*.uc")):
        s = re.sub(r"""from ['"](rtnl|ubus|uci)['"]""", "from 'unused'", p.read_text())
        if p.name == "fixturefs.uc":
            s = s.replace("actual.readfile(path)", f"actual.readfile({compact(str(root))}+path)")
        if p.name == "main.uc":
            s = s.splitlines(keepends=True)[0]+MEM+s.split("\n",1)[1].replace("exit(ret);", "memory();exit(ret);")
        p.write_text(s)
    (work/"floor.uc").write_text(MEM+'memory();\n')


def uc(work, case):
    argv = [work/"ucode", "-L", work]
    if case is None:
        return [*argv, work/"floor.uc"]
    return [*argv, "-D", "case_data="+compact(case), work/"main.uc",
            "mac80211", "setup", "radio0", compact(case["config"])]


def invoke(work, argv):
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    start = time.monotonic_ns()
    run = subprocess.run(argv, cwd=work, capture_output=True, timeout=30, text=True)
    elapsed = (time.monotonic_ns()-start)/1000
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    cpu = 1e6*(after.ru_utime+after.ru_stime-before.ru_utime-before.ru_stime)
    if run.returncode:
        raise RuntimeError(run.stderr[:1400])
    records = {k: json.loads(v) for line in run.stdout.splitlines()
               for k, _, v in [line.partition("=")] if k in {"RESULT", "MEM"}}
    stat, rollup = records["MEM"]
    def kib(s, key):
        return int(re.search("^"+key+r":\s+(\d+) kB", s, re.MULTILINE).group(1))
    return records.get("RESULT"), [round(cpu, 2), round(elapsed, 2), kib(stat, "VmHWM"),
                                   kib(rollup, "Rss"), kib(rollup, "Pss")]


def compare_interpreter(work, rows, controls):
    for case in variants():
        observed, _ = invoke(work, uc(work, case))
        if observed != rows[case["name"]]["expected"]:
            raise ValueError(f"{case['name']}: release and host interpreter disagree")
    for row in controls:
        case = next(variants())
        case["config"] = row["input"]
        observed, _ = invoke(work, uc(work, case))
        if observed != row["expected"]:
            raise ValueError(f"{row['name']}: capability override mismatch")
    print(f"{len(rows)} workload + {len(controls)} override interpreter traces match", flush=True)

def native(work, root):
    """Reuse test-only decoders without importing the fixtures in the image."""
    tree = work/"source-rs"
    tree.mkdir()
    source(tree, False)
    src = tree/"netifd/src"
    tests = (src/"wifi/tests.rs").read_text()
    helper = (tests[:tests.index("fn discovery(")]
              + tests[tests.index("#[derive(Default)]"):tests.index("/// Independent translation")]
              + tests[tests.index("/// Test-only decoder"):tests.index("fn teardown(")])
    (src/"wifi/measure.rs").write_text(helper+(HERE/"handler.rs").read_text())
    with (src/"wifi/mod.rs").open("a") as f:
        f.write("\npub(crate) mod measure;\n")
    main = src/"main.rs"
    s = main.read_text()
    assert s.count("fn main() {") == 1
    main.write_text(s.replace("fn main() {", "fn daemon_main() {") + """
fn main() {
    // Preserve the daemon text in the diagnostic binary but never call it.
    std::hint::black_box(daemon_main as fn());
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    assert_eq!(args[0], "--measure-only");
    wifi::measure::run(&args[1..]);
}
""")
    output = tree/"netifd/target/release/netifd-rs"
    subprocess.run([REPO/"tools/cargo.sh", "build", "--release", "--locked", "--bin",
                    "netifd-rs", "--features", "wireless-native",
                    "--manifest-path", tree/"netifd/Cargo.toml"], cwd=REPO, check=True)
    profile = work/"profile"
    for line in (HERE/"profile.sha256").read_text().splitlines():
        _, name = line.split()
        (profile/name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(root/name, profile/name)
    script = profile/"sbin/wifi"
    script.write_bytes(b"#!/sbin/netifd --wifi\n"+script.read_bytes().split(b"\n", 1)[1])
    return output, profile


def observe(work, rows, cases, binary, profile, stream, batch):
    wire = (cases/"wire.json").read_text()
    inputs = {r["name"]: r for r in variants()}
    out = csv.writer(stream, lineterminator="\n")
    out.writerow("case group arm cpu_us wall_us hwm_KiB rss_KiB pss_KiB".split())
    for name in CASES:
        case = inputs.get(name)
        assert bool(case) == (name != "floor")
        argv = {"A": uc(work, case), "B": [binary, "--measure-only"]}
        if case is not None:
            argv["B"].extend([profile, compact(case["config"]), wire,
                              case["country"], compact(case["mesh"])])
        measurements = {"A": [], "B": []}
        for idx, arm in enumerate("ABBA"*8):
            group = []
            for _ in range(batch):
                result, sample = invoke(work, argv[arm])
                if case is not None:
                    expected = rows[name]["expected"]
                    if arm == "B":
                        expected = dict(files=expected["files"],
                                        calls=[r for r in expected["calls"] if r[0] != "network.wireless"])
                    assert result == expected, (arm, name)
                else:
                    assert result is None
                out.writerow([name, idx//4, arm, *sample])
                stream.flush()
                group.append(sample[0])
            measurements[arm].append(statistics.mean(group))
        for arm, series in measurements.items():
            same = [abs(a/b - 1) for a, b in zip(series[::2], series[1::2])]
            print(name, arm, "CPU us", statistics.median(series), "same-code noise %",
                  round(100*statistics.median(same), 2), flush=True)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("release", type=Path)
    p.add_argument("cases", type=Path)
    p.add_argument("--archive", required=True, type=Path, help="published ucode tar.zst")
    p.add_argument("--include", type=Path, default=Path("/usr/include"), help="json-c headers root")
    p.add_argument("--out", type=Path, required=True, help="fresh CSV filename")
    p.add_argument("--batch", type=int, choices=(1, 8), default=1)
    args = p.parse_args()
    assert not os.environ.get("CARGO_BUILD_TARGET"), "host toolchain only"
    root = args.release.resolve()
    check_pins(root)
    rows = {r["name"]: r for r in json.loads((args.cases/"fixtures.json").read_bytes())}
    assert len(rows) == 128
    with tempfile.TemporaryDirectory(prefix="wifi-handler-") as directory:
        work = Path(directory).resolve()
        interpreter(args.archive.resolve(), work, args.include)
        host_adapter(work, root)
        controls = json.loads((args.cases/"controls.json").read_bytes())
        assert len(controls) == 64
        compare_interpreter(work, rows, controls)
        binary, profile = native(work, root)
        with args.out.open("x") as stream:
            observe(work, rows, args.cases, binary, profile, stream, args.batch)
