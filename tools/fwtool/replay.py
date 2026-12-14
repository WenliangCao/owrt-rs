"""C <-> Rust command tests on temporary files, plus Rust-only I/O failures."""
from collections import Counter
import fcntl
import json
import os
from pathlib import Path
import random
import resource
import selectors
import struct
import subprocess as sp
import sys
import tempfile
import time
import zlib

from lab import commands, env_path, require, sha

BLOCK = 32768


def record(base, kind, body, pad=b"\0" * 3):
    prefix = base + body
    return prefix + struct.pack(">4sIB3sI", b"FWx0", ~zlib.crc32(prefix) & 0xffffffff,
                                kind, pad, len(body) + 16)


def metadata(base, payload):
    return record(base, 1, bytes(8) + payload)


def observation(cmd, directory, args, image, stdin, payload):
    fw = directory / "image"
    out = directory / "out"
    fw.write_bytes(image)
    (directory / "in").write_bytes(payload)
    out.unlink(missing_ok=True)
    if "out" in args:
        out.write_bytes(b"stale" * 300)
    before = fw.stat().st_ino
    p = sp.run([*cmd, *args], cwd=directory, input=stdin, capture_output=True, timeout=30)
    require(fw.stat().st_ino == before, "changed firmware inode")
    require(p.returncode in (0, 1), f"unexpected status {p.returncode} {args}")
    return (p.returncode, p.stdout, p.stderr.replace(os.fsencode(cmd[-1]), b"fwtool"),
            fw.read_bytes(), out.read_bytes() if out.exists() else b"")


def summary(result):
    return [result[0], *((len(b), sha(b)[:16]) for b in result[1:])]


def compatible(work, pair, root):
    rng = random.Random(0x46577830)
    counts = Counter()

    def compare(group, args, image, stdin=b"", payload=b"", code=0):
        c, r = (observation(cmd, root, args, image, stdin, payload) for cmd in pair)
        require(c == r and c[0] == code,
                f"{group} {args} length={len(image)} C:{summary(c)} Rust:{summary(r)} "
                f"diagnostics={c[2][:100]!r}/{r[2][:100]!r}")
        counts[group] += 1
        return r

    assets = work / "control/tests/artifacts"
    cert = (assets / "key-build.ucert").read_bytes()
    meta = (assets / "metadata.json").read_bytes()
    plain = rng.randbytes(3 * BLOCK + 11)
    info = metadata(plain, meta)
    full = record(info, 0, cert)
    for args in ([], ["-q"], ["image"], ["-i"], ["-h"], ["-i", "-", "-s", "-", "image"],
                 ["-i", "-", "-i", "-", "image"], ["-I", "-", "-s", "-", "image"],
                 ["-i", "-", "-s", "-"], ["-i", "-", "-s", "-", "-q", "image"],
                 ["-qi", "-", "-S", "-", "image"], ["-s", "-", "missing"],
                 ["-S", "missing", "image"], ["-I", "-", "missing"], ["-ti", "-", "-"]):
        compare("cli-error", args, full, code=1)

    for args in (["-iout", "image"], ["-Tti-", "--", "image"], ["-qqs-", "image", "extra"],
                 ["-q", "-T", "-s", "/dev/null", "image"], ["-i", "-", "image"],
                 ["-s", "out", "-t", "image"], ["-tT", "-S", "in", "image"]):
        compare("cli", args, full, payload=cert)
    for posix in (False, True):
        outputs = []
        for cmd in pair:
            env = dict(os.environ)
            if posix:
                env["POSIXLY_CORRECT"] = "1"
            else:
                env.pop("POSIXLY_CORRECT", None)
            (root / "image").write_bytes(full)
            p = sp.run([*cmd, "image", "-i", "-"], cwd=root, env=env, capture_output=True, timeout=15)
            outputs.append((p.returncode, p.stdout, p.stderr.replace(os.fsencode(cmd[-1]), b"fwtool")))
        require(outputs[0] == outputs[1], "GNU vs POSIX option parsing")
        counts["operand-order"] += 1
    for cmd in pair:
        (root / "-").write_bytes(plain)
        p = sp.run([*cmd, "-I", "-", "-"], cwd=root, input=meta, capture_output=True, timeout=15)
        require(p.returncode == 0 and not p.stdout and not p.stderr and
                (root / "-").read_bytes() == info, "append to literal dash")
    counts["literal-dash"] += 1
    for name in (b"payload-\xff", b"image with spaces"):
        (root / os.fsdecode(name)).write_bytes(meta)
        compare("byte-path", ["-I", name, "image"], plain)

    for raw in (b"", b"x", bytes(15), bytes(16), bytes(17), plain, record(plain, 0, cert),
                record(plain, 7, b"other"), record(plain, 1, b"\1" + bytes(7) + b"future"),
                record(b"", 1, bytes(8) + b"meta"), info[:-1], b"X" + full[1:]):
        for flags in ("-Ti", "-qti"):
            compare("absent-or-corrupt", [flags, "out", "image"], raw, code=1)
    compare("metadata-barrier", ["-Ts", "-", "-"], b"", info, code=1)
    future = record(record(full, 1, b"\1" * 8 + meta), 255, b"future")
    compare("metadata-barrier", ["-Ts", "-", "image"], future, code=1)
    for raw in (future, record(info, 0, b"", b"\1\2\3"),
                record(info, 19, b"ignored"), record(plain, 1, bytes(4) + b"flag" + meta)):
        require(compare("extension", ["-ti", "out", "image"], raw)[4] == meta, "version handling")

    # Round trips are explicit in both directions. The independent Python
    # encoding is a third oracle, not simply comparing two successful statuses.
    for size in (1, 15, 16, 17, 512, 32751, 32752, 32767, 32768, 32769, 65535, 65536,
                 65537, 98304, 131093, 524288):
        base = rng.randbytes(size)
        for payload, tag, body in ((meta, "I", bytes(8) + meta), (cert, "S", cert)):
            for writer, reader in (pair, pair[::-1]):
                expected = record(base, int(tag == "I"), body)
                encoded = observation(writer, root, ["-" + tag, "-", "image"], base, payload, b"")
                require(encoded == (0, b"", b"", expected, b""), "writer mismatch")
                decoded = observation(reader, root, ["-tT" + tag.lower(), "out", "image"],
                                      encoded[3], b"", b"")
                require(decoded == (0, base, b"", base, payload), "reader mismatch")
                counts["C-to-Rust" if writer == pair[0] else "Rust-to-C"] += 1

    # The reader is (deliberately) more permissive than the writer.
    for flag, limit in (("i", 30721), ("i", 32760), ("s", 1025), ("s", BLOCK)):
        body = rng.randbytes(limit)
        base = rng.randbytes(4113)
        encoded = metadata(base, body) if flag == "i" else record(base, 0, body)
        require(compare("historic", ["-tT" + flag, "out", "image"], encoded)[1:]
                == (base, b"", base, body), "historical read bound")

    # Repeat the complete published two-stage Cram round trip without
    # valgrind, strings or MD5: check every byte at each step instead.
    large = rng.randbytes(524288)
    require(compare("cram", ["-Ti", "/dev/null", "image"], large, code=1)[1] == large,
            "unannotated image stream")
    one = compare("cram", ["-I", "in", "image"], large, payload=meta)[3]
    two = compare("cram", ["-S", "in", "image"], one, payload=cert)[3]
    require(two == record(metadata(large, meta), 0, cert), "cram insertion")
    require(compare("cram", ["-ts", "out", "image"], two)[3:] == (one, cert), "cram signature")
    require(compare("cram", ["-ti", "out", "image"], one)[3:] == (large, meta), "cram metadata")

    # Place the full chain's end and the inner header around all block edges.
    for i, size in enumerate([BLOCK * n + delta for n in (1, 2, 3, 5)
                              for delta in (-17, -1, 0, 1, 7, 15, 16, 24)]):
        m = rng.randbytes([0, 1, 511, 512, 513, 30719, 30720][i % 7])
        s = rng.randbytes([0, 1, 1023, 1024][i % 4])
        base = rng.randbytes(size - len(m) - len(s) - 40)
        annotated = metadata(base, m)
        signed = record(annotated, 0, s)
        require(compare("insert", ["-I", "in", "image"], base, payload=m)[3] == annotated,
                "metadata bytes")
        require(compare("insert", ["-S", "in", "image"], annotated, payload=s)[3] == signed,
                "signature bytes")
        require(compare("signature-input", ["-qTs", "/dev/null", "-"], b"", signed)[1] == annotated,
                "certificate verifier would see different bytes")
        require(compare("stripped-input", ["-i", "/dev/null", "-T", "-"], b"", signed)[1] == base,
                "stripped bytes")
        compare("payload-and-stream", ["-Ti", "-", "image"], signed)
        require(compare("nested-truncate", ["-ti", "out", "image"], signed)[3:] == (base, m),
                "nested truncation")

    observed = {}
    for image in ("stock.bin", "v041.bin"):
        raw = (env_path("INPUTS") / image).read_bytes()
        stripped, payload = compare("official", ["-ti", "out", "image"], raw)[3:]
        rebuilt = compare("official", ["-I", "-", "image"], stripped, payload)[3]
        require(rebuilt == raw, "release round trip")
        require(compare("official", ["-qi", "-", "-"], b"", rebuilt)[1] == payload,
                "release stdin")
        observed[image] = {"metadata_sha256": sha(payload), "length": len(payload),
                           "restored_sha256": sha(rebuilt)}
    return {"by_group": dict(counts), "comparisons": sum(counts.values()), "official": observed}


def failures(cmd, root, host):
    """Only our Rust binary sees malformed length words or injected I/O faults."""
    path = root / "image"
    alias = root / "alias"
    original = metadata(b"i" * (3 * BLOCK), b"payload")
    checks = []

    def refuse(label, args, base=original, data=b"", stdout=sp.PIPE, setup=None):
        path.write_bytes(base)
        p = sp.run([*cmd, *args], cwd=root, input=data, stderr=sp.PIPE, stdout=stdout,
                   timeout=15, preexec_fn=setup)
        require(p.returncode == 1 and path.read_bytes() == base,
                f"{label} mutated input or status {p.returncode}: {p.stderr[:80]!r}")
        checks.append(label)

    def cut():
        limit = len(original) + 7
        resource.setrlimit(resource.RLIMIT_FSIZE, (limit, limit))

    refuse("unknown-flag", ["-X", "-I", "-", "image"], data=b"not published")
    refuse("missing-argument", ["-I", "in", "-s"])
    refuse("empty-image", ["-I", "-", "image"], base=b"", data=b"meta")
    refuse("metadata-limit", ["-I", "-", "image"], data=bytes(30721))
    refuse("signature-limit", ["-S", "-", "image"], data=bytes(1025))
    refuse("partial-append", ["-S", "-", "image"], data=bytes(1024), setup=cut)
    refuse("partial-output", ["-ti", "out", "image"],
           setup=lambda: resource.setrlimit(resource.RLIMIT_FSIZE, (3, 3)))
    refuse("payload-full", ["-ti", "/dev/full", "image"])
    with open("/dev/full", "wb") as fd:
        refuse("prefix-full", ["-tTi", "out", "image"], stdout=fd)
    alias.hardlink_to(path)
    refuse("alias-payload", ["-ti", "alias", "image"])
    refuse("alias-input", ["-I", "alias", "image"])
    with (root / "out").open("rb+") as f:
        refuse("aliased-outputs", ["-tTi", "out", "image"], stdout=f)
    missing = b"unannotated image"
    path.write_bytes(missing)
    with path.open("ab") as f:
        result = sp.run([*cmd, "-ti", "out", "image"], cwd=root, stderr=f, timeout=15)
    require(result.returncode == 1 and path.read_bytes() == missing, "diagnostic wrote image")
    checks.append("aliased-stderr")
    with path.open("rb+") as f:
        refuse("alias-stdout", ["-tTi", "out", "image"], stdout=f)
        fcntl.flock(f, fcntl.LOCK_EX)
        refuse("locked", ["-ti", "out", "image"])
    refuse("read-error", ["-S", ".", "image"])
    if host:
        refuse("closed-stdout", ["-ti", "-", "image"], setup=lambda: os.close(1))
        refuse("descriptors", ["-ti", "out", "image"],
               setup=lambda: resource.setrlimit(resource.RLIMIT_NOFILE, (4, 4)))
    for size in (0, 15, 16, 23, BLOCK + 17, 0xffffffff):
        refuse(f"length-{size}", ["-ti", "out", "image"], original[:-4] + size.to_bytes(4, "big"))

    # No sleep-based ordering. Synchronize on the actual mutation lock;
    # neither EOF nor the entire payload has been delivered.
    for interrupt in (True, False):
        path.write_bytes(original)
        with sp.Popen([*cmd, "-S", "-", "image"], cwd=root, stdin=sp.PIPE,
                      stderr=sp.PIPE) as p:
            p.stdin.write(b"partial")
            p.stdin.flush()
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline and p.poll() is None:
                try:
                    if any("FLOCK" in entry.read_text()
                           for entry in Path(f"/proc/{p.pid}/fdinfo").iterdir()):
                        break
                except FileNotFoundError:
                    continue
            else:
                p.kill()
                raise RuntimeError("no mutation lock")
            if interrupt:
                p.kill()
                p.wait(timeout=10)
                require(path.read_bytes() == original, "published incomplete input")
                checks.append("interrupt-before-eof")
            else:
                changed = original + b"other"
                path.write_bytes(changed)
                p.communicate(timeout=10)
                require(p.returncode == 1 and path.read_bytes() == changed, "overwrote external edit")
                checks.append("changed-file")

    # A true stream must deliver a block without waiting for EOF.
    with sp.Popen([*cmd, "-Ti", "/dev/null", "-"], cwd=root, stdin=sp.PIPE,
                  stdout=sp.PIPE, stderr=sp.PIPE) as p, selectors.DefaultSelector() as sel:
        p.stdin.write(original[:2 * BLOCK])
        p.stdin.flush()
        sel.register(p.stdout, selectors.EVENT_READ)
        if not sel.select(timeout=10):
            p.kill()
            raise RuntimeError("no bounded streaming progress")
        first = os.read(p.stdout.fileno(), 1)
        rest, err = p.communicate(original[2 * BLOCK:], timeout=15)
        require(p.returncode == 0 and not err and first + rest == original[:3 * BLOCK],
                "streaming bytes")
        checks.append("before-eof")
    return checks


def replay(work):
    results = {}
    for arch, pair in commands(work).items():
        with tempfile.TemporaryDirectory(dir=work) as folder:
            root = Path(folder)
            results[arch] = compatible(work, pair, root)
            results[arch]["fault_checks"] = failures(pair[1], root, arch == "host")
    return results


if __name__ == "__main__":
    print(json.dumps(replay(Path(sys.argv[1]).resolve()), indent=2))
