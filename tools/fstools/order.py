#!/usr/bin/env python3
"""Optional diagnostic for first-use effects in the refusal control.
Separate from the frozen comparison. Disposable guest images only.
"""
import json
from pathlib import Path
import statistics
import sys
import tempfile

import cost

ORDER = {"decline": 8, "twice": 16, "second": 8, "double": 16, "third": 8}


def layout(work, release, as_installed):
    import guest
    inputs = cost.inputs_for(release)
    # Modify only this copy of the test script. No changes to either applet.
    original = (guest.HERE / "guest-boot.sh").read_text()
    needle = '            cost twice 16 255 "$base/factoryreset"'
    if original.count(needle) != 1:
        raise ValueError("refusal boundary changed")
    extra = '\n'.join(f'            cost {key} {count} 255 "$base/factoryreset"'
                      for key, count in list(ORDER.items())[2:])
    script = work / "probe"
    script.write_text(original.replace(needle, f"{needle}\n{extra}\n            data\n            halt"))
    image = guest.make_root(work, additions=inputs, entry=script, link_same_source=as_installed)
    cost.check_inodes(image, as_installed)
    return image, inputs


def probe(work, release, as_installed):
    import guest
    image, inputs = layout(work, release, as_installed)
    (work / "ramdisk").write_bytes(guest.initramfs(image))
    guest.boot(work, "first", "c")
    guest.snapshot(work, "warm")
    groups = []
    for order in ["c rust", "rust c", "c rust", "rust c", "c rust"]:
        group = {}
        for language in order.split():
            guest.snapshot(work, "warm", True)
            rows = guest.boot(work, "cost-warm", language)
            batches = {}
            for row in rows:
                if row.startswith("FS:cost "):
                    _, name, *raw = row.split()
                    if name in ORDER:
                        batches[name] = dict(zip(cost.FIELDS, map(int, raw), strict=True))
            if (list(batches) != list(ORDER) or rows.count("FS:data") != 2 or
                    any(batches[key]["count"] != n for key, n in ORDER.items())):
                raise ValueError("incomplete refusal control")
            group[language] = batches
        groups.append(group)
    return {"rom": guest.digest(image), "inputs": {k: guest.digest(p) for k, p in inputs.items()},
            "groups": groups}


def evaluate(groups):
    def cpu(batch):
        return batch["user_us"] + batch["system_us"]

    summary = {}
    for language in ("c", "rust"):
        runs = [row[language] for row in groups]
        summary[language] = {
            "cpu_us": {key: statistics.median(cpu(r[key]) for r in runs) for key in ORDER},
            "first_gt_last": sum(cpu(r["decline"]) > cpu(r["third"]) for r in runs),
            "initial_control": sum(cpu(r["twice"]) >= 1.3 * cpu(r["decline"]) for r in runs),
            "warm_control": sum(cpu(r["double"]) >= 1.3 * cpu(r["second"]) for r in runs)}
    return summary


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as d:
        if sys.argv[2:] not in ([], ["--as-installed"]):
            raise SystemExit("order.py RELEASE [--as-installed]")
        result = probe(Path(d), Path(sys.argv[1]).absolute(), bool(sys.argv[2:]))
    print(json.dumps({**result, "summary": evaluate(result["groups"])}))
