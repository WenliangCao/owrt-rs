#!/usr/bin/env python3
"""Compare unmodified release applets, then separate linker instruments.

Only our disposable guest can invoke the applets. Cached guest ROM pages,
wait4 granularity, serial I/O and TCG translation all affect results.
"""
import json
import os
from pathlib import Path
import statistics
import subprocess as sp
import sys
import tempfile


FIELDS = ["count", "wall_us", "user_us", "system_us", "peak_kib", "voluntary",
          "involuntary", "minor", "major"]


def sample(work, language, meter=False):
    import guest
    mode = "meter" if meter else "cost"
    record = {}
    for part in ("first", "warm", "next"):
        if part != "next":
            guest.snapshot(work, part, True)
        rows = guest.boot(work, mode + "-" + part, language)
        key = None
        for line in rows:
            if line.startswith("FS:meter:"):
                key = line.split(":")[-1]
            elif line.startswith("DIRECT "):
                if key is None:
                    raise ValueError("unscoped counter")
                _, requests, total = line.split()
                record[key] = {"direct_calls": int(requests), "requested_bytes": int(total)}
                key = None
            elif line.startswith("FS:cost "):
                _, label, *values = line.split()
                metrics = dict(zip(FIELDS, map(int, values), strict=True))
                metrics["cpu_us"] = metrics["user_us"] + metrics["system_us"]
                record[label] = metrics
    require = {"first", "finish", "warm", "done", "decline", "reset", "after", "final"}
    if not meter:
        require.add("twice")
    if set(record) != require:
        raise ValueError("missing samples: " + str(require - record.keys()))
    if not meter:
        # Distinguish the mounted scheduling cost from the restart that
        # actually performs the sweep. Never credit deferral as a saving.
        record["reset-cycle"] = {
            k: sum(record[phase][k] for phase in ("reset", "after", "final"))
            for k in ("wall_us", "user_us", "system_us", "cpu_us", "minor", "major",
                      "voluntary", "involuntary")}
    return record


def evaluate(rounds):
    med = statistics.median
    output = {}
    for key in sorted(rounds[0]["c"]):
        columns = {}
        for counter in ("cpu_us", "wall_us", "peak_kib"):
            if counter not in rounds[0]["c"][key]:
                continue
            c = [row["c"][key][counter] for row in rounds]
            a = [row["again"][key][counter] for row in rounds]
            r = [row["rust"][key][counter] for row in rounds]
            detail = {"c": med(c), "rust": med(r), "again": med(a)}
            if min(c) > 0 and min(a) > 0:
                noise = med([abs(y / x - 1) for x, y in zip(c, a)])
                delta = med([y / x - 1 for x, y in zip(c, r)])
                stable = sum((y - x) * delta > 0 for x, y in zip(c, r))
                control = sum(row["c"]["twice"][counter] >=
                              1.3 * row["c"]["decline"][counter] for row in rounds)
                accepted = (len(c) == 5 and counter != "peak_kib" and stable >= 4
                            and abs(delta) >= 0.30 and noise <= 0.10 and control >= 4)
                detail.update(delta=round(delta, 5), aa=round(noise, 5), direction=stable,
                              positive=control, timing_threshold=accepted)
            columns[counter] = detail
        output[key] = columns
    return output


def inputs_for(release):
    import guest
    inputs = {"measure": release / "measure"}
    for language in ("C", "R"):
        for name in ("factoryreset", "mount_root"):
            source = (guest.STOCK / "sbin" / name if language == "C" else release / "fstools-rs")
            meter = release / ("meter-" + (name if language == "C" else "rust"))
            inputs[f"{language}/{name}"] = source
            inputs[f"meter/{language}/{name}"] = meter
    return inputs


def check_inodes(image, linked):
    """Check what the SDK extracts, not just the input directory."""
    tool = Path(os.environ["STAGING_DIR_HOST"]) / "bin/unsquashfs4"
    with tempfile.TemporaryDirectory() as d:
        tree = Path(d) / "tree"
        sp.run([tool, "-strict-errors", "-processors", "1", "-d", tree, image],
               stdout=sp.DEVNULL, check=True)
        for group in ("C", "R", "meter/C", "meter/R"):
            directory = tree / group
            same = (directory / "factoryreset").samefile(directory / "mount_root")
            if same != (linked and group.endswith("R")):
                raise ValueError(f"{group}: wrong measurement inode layout")


def compare(work, release, counters_only=False):
    import guest
    inputs = inputs_for(release)
    # Match the actual APK's single storage inode, not just its bytes.
    image = guest.make_root(work, additions=inputs, link_same_source=True)
    check_inodes(image, True)
    (work / "ramdisk").write_bytes(guest.initramfs(image))
    guest.boot(work, "provision", "c")
    disk = work / "ubi.img"
    guest.snapshot(work, "first")
    disk.unlink()
    guest.boot(work, "first", "c")
    guest.snapshot(work, "warm")
    if counters_only:
        return {lang: sample(work, lang, True) for lang in ("c", "rust")}
    # Each group restores the *same* fresh and warm virtual flash inputs.
    # Reverse the sample order across groups; the A/A duplicate is C.
    rounds = []
    for order in ["c rust again", "rust again c", "again c rust", "rust c again", "c again rust"]:
        row = {lang: sample(work, "rust" if lang == "rust" else "c") for lang in order.split()}
        print("FS:group", json.dumps(row, sort_keys=True), flush=True)
        rounds.append(row)
    allocations = {lang: sample(work, lang, True) for lang in ("c", "rust")}
    return {"rom": guest.digest(image), "inputs": {name: guest.digest(p) for name, p in inputs.items()},
            "allocations": allocations, "samples": rounds, "summary": evaluate(rounds)}


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        if sys.argv[2:] not in ([], ["--counters-only"]):
            raise SystemExit("cost.py RELEASE [--counters-only]")
        data = compare(Path(tmp), Path(sys.argv[1]), bool(sys.argv[2:]))
        print(json.dumps(data, sort_keys=True))
