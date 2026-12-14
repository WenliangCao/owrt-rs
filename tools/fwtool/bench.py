"""Frozen process-level A/A and ABBA controls. Raw rows preserve invocation order."""
from collections import Counter
import json
from pathlib import Path
import re
import statistics
import subprocess as sp
import sys
import tempfile

from lab import PROJECT, commands, digest, env_path, require, run, rust_build
from replay import metadata, record
from screen import copy_crate, replace


def observers(work, out):
    # Reuse the repository's small native wait4 parent. Its child writes -T
    # to the caller's /dev/null, not into the observer's result pipe.
    source = (PROJECT / "tools/uclient/wait4.c").read_text()
    source = replace(source, 'argv[1] = "wget";', 'argv[1] = "fwtool";')
    source = replace(source, "execv(path, argv + 1);",
                     "if (dup2(2, 1) < 0) _exit(126);\n        execv(path, argv + 1);")
    run(["cc", "-O2", "-x", "c", "-", "-o", out / "observe"], input=source.encode())

    # Separate diagnostic binaries, never used for timing. No preload.
    obj = out / "meter.o"
    run(["cc", "-O2", "-fPIC", "-c", PROJECT / "tools/udhcpc/meter.c", "-o", obj])
    link = [obj, "-Wl,--wrap=malloc,--wrap=calloc,--wrap=realloc"]
    run(["cc", "-O2", work / "control/fwtool.c", *link, "-o", out / "meter-c"])
    with tempfile.TemporaryDirectory(dir=out) as folder:
        repo = Path(folder)
        copy_crate(repo, "fwtool")
        rust_build(repo, out / "meter-r", link=link)


def score(blocks, index):
    # Input per block: [C,C,C,R,R,C] or [C,R,R,C,C,C]. Compare block means.
    c, r, change, noise = [], [], [], []
    for i, block in enumerate(blocks):
        v = [row[index] for row in block]
        if i % 2:
            v = v[-2:] + v[:-2]
        a, b, left, one, two, right = v
        c.append((left + right) / 2)
        r.append((one + two) / 2)
        if a and c[-1]:
            noise.append(abs((b / a - 1) * 100))
            change.append((r[-1] / c[-1] - 1) * 100)
    result = {"a": statistics.median(c), "b": statistics.median(r)}
    if len(change) == len(blocks):
        delta = statistics.median(change)
        p90 = statistics.quantiles(noise, n=10, method="inclusive")[8]
        same = sum(1 for value in change if value * delta > 0)
        result.update(change_pct=round(delta, 2), noise_pct=round(p90, 2), concordant=same,
                      clears_floor=abs(delta) > max(5, p90) and same >= 8)
    return result


def guest_io(command, args, folder, status):
    p = sp.run([command[0], "-strace", *command[1:], *args], cwd=folder, stdout=sp.DEVNULL,
               stderr=sp.PIPE, text=True, timeout=30)
    require(p.returncode == status, "strace status")
    counts = Counter(re.findall(r"^\d+ (\w+)\(", p.stderr, re.MULTILINE))
    require(counts["exit_group"] == 1, "qemu trace unavailable")
    return {name: counts[name] for name in (
        "read", "readv", "pread64", "write", "writev", "lseek", "fdatasync", "ftruncate")}


def guest_pcs(work, folder, arm, meta):
    """Count executed guest instructions, not cycles; discard trace lines."""
    results = {}
    for size in (4096, 65536):
        image = metadata(bytes(size), meta)
        for label, payload, expected in (("hit", image, 0), ("absent", bytes(size + len(meta) + 24), 1)):
            (folder / "fw").write_bytes(payload)
            row = []
            for command in [arm[0], arm[1], [arm[1][0], work / "scalar-arm/fwtool"]]:
                counts = []
                for _ in range(2):
                    argv = [command[0], "-cpu", "cortex-a53", "-one-insn-per-tb", "-d", "exec,nochain",
                            *command[1:], "-qi", "/dev/null", "fw"]
                    with sp.Popen(argv, cwd=folder, stdout=sp.DEVNULL, stderr=sp.PIPE) as p:
                        total = sum(line.startswith(b"Trace ") for line in p.stderr)
                        require(p.wait(timeout=45) == expected and total > 1000, "missing guest trace")
                        counts.append(total)
                row.append(counts)
            results[f"{label}-{size}"] = row
    return results


def same(stream, expected):
    """Check all bytes without retaining extra full images in the observer."""
    view = memoryview(expected)
    while view:
        part = stream.read(min(len(view), 65536))
        if not part or part != view[:len(part)]:
            return False
        view = view[len(part):]
    return not stream.read(1)


def benchmark(work, out):
    out.mkdir()
    observers(work, out)
    c, rust = commands(work)["host"]
    arm = commands(work)["aarch64"]
    image = (env_path("INPUTS") / "v041.bin").read_bytes()
    cert = (work / "control/tests/artifacts/key-build.ucert").read_bytes()
    meta = sp.check_output([*c, "-i", "-", "-"], input=image)
    plain = memoryview(image)[:-len(meta) - 24]
    require(metadata(bytes(plain), meta) == image, "release shape")
    signed = record(image, 0, cert)
    tests = {
        "small": (metadata(bytes(4096), meta), ["-qi", "/dev/null", "fw"], 0),
        "inspect": (image, ["-qi", "/dev/null", "fw"], 0),
        "absent": (plain, ["-qi", "/dev/null", "fw"], 1),
        "verifier-input": (signed, ["-qTs", "/dev/null", "fw"], 0),
        "strip-chain": (signed, ["-Ti", "/dev/null", "fw"], 0),
        "append": (plain, ["-I", "meta", "fw"], 0),
        "truncate": (signed, ["-ts", "/dev/null", "fw"], 0),
        "scalar-vs-four": (image, ["-qi", "/dev/null", "fw"], 0),
    }
    raw, report = {}, {}
    with tempfile.TemporaryDirectory(dir=out) as scratch:
        folder = Path(scratch)
        fw = folder / "fw"
        (folder / "meta").write_bytes(meta)

        def measured(binary, args, code):
            result = sp.check_output([out / "observe", binary, *args], cwd=folder,
                                     stderr=sp.DEVNULL, text=True, timeout=30)
            status, cpu, ns, peak = map(int, result.split())
            require(status == code, f"measurement exit {status} instead of {code}")
            return [cpu, ns, peak]

        fw.write_bytes(image)
        raw["read-reference"] = [measured("/bin/dd", ["if=fw", "of=/dev/null", "bs=32K",
                                                       "status=none"], 0) for _ in range(9)]
        for label, (payload, args, code) in tests.items():
            a, b = (work / "scalar/fwtool" if label == "scalar-vs-four" else c[0]), rust[0]
            expected = image if label in ("append", "truncate") else payload

            def prepare():
                fw.write_bytes(payload)

            def verify():
                with fw.open("rb") as source:
                    require(same(source, expected), label + ": unexpected mutation")

            # Warm both paths and verify the actual command, including output.
            for exe in (a, b):
                prepare()
                stdout = {"verifier-input": image, "strip-chain": plain}.get(label, b"")
                with tempfile.TemporaryFile(dir=folder) as sink:
                    p = sp.run([exe, *args], cwd=folder, stdout=sink, stderr=sp.PIPE, timeout=30)
                    sink.seek(0)
                    require(p.returncode == code and not p.stderr and same(sink, stdout), label)
                verify()
            blocks = []
            for i in range(9):
                block = []
                for exe in ([a, b, b, a, a, a] if i % 2 else [a, a, a, b, b, a]):
                    prepare()
                    block.append(measured(exe, args, code))
                    verify()
                blocks.append(block)
            raw[label] = blocks
            result = {"cpu_us": score(blocks, 0), "wall_ns": score(blocks, 1),
                      "wait4_maxrss_kib": score(blocks, 2)}
            if label != "scalar-vs-four":
                result["direct_alloc_calls_bytes_rss_pss_hwm_kib"] = []
                for meter in ("meter-c", "meter-r"):
                    prepare()
                    p = sp.run([out / meter, *args], cwd=folder, stdout=sp.DEVNULL,
                               stderr=sp.PIPE, timeout=30)
                    require(p.returncode == code and p.stderr.startswith(b"alloc "), "meter")
                    result["direct_alloc_calls_bytes_rss_pss_hwm_kib"].append(
                        list(map(int, p.stderr.split()[1:])))
                    verify()
                result["qemu_syscalls"] = []
                for command in arm:
                    prepare()
                    result["qemu_syscalls"].append(guest_io(command, args, folder, code))
                    verify()
            print(label, result["cpu_us"], file=sys.stderr, flush=True)
            report[label] = result
        pcs = guest_pcs(work, folder, arm, meta)
    return {"rows_cpu_us_wall_ns_wait4_maxrss_kib": raw, "summary": report,
            "guest_pcs_c_rust_scalar": pcs,
            "binaries": {str(p.relative_to(work)): digest(p) for p in (c[0], rust[0],
                         work / "scalar/fwtool", work / "arm/fwtool")}}


if __name__ == "__main__":
    print(json.dumps(benchmark(*map(lambda p: Path(p).resolve(), sys.argv[1:])), sort_keys=True))
