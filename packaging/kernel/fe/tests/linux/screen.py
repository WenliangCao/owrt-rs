#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Repeatability controls then paired ABBA with QEMU's fixed instruction clock."""
from pathlib import Path
import re
import statistics
import subprocess
import sys

boot = Path(__file__).with_name("boot.sh")
images = dict(zip("CR", sys.argv[1:], strict=True))
arms = "CCRRCRRC"
measurements = {}
digests = {}


def require(ok, label):
    if not ok:
        raise SystemExit("screen: " + label)


for i, arm in enumerate(arms):
    log = subprocess.check_output([boot, images[arm], "screen"], text=True)
    print(f"run={i + 1} arm={arm}", log, sep="\n", flush=True)
    markers = tuple(re.findall(r"fe-(?:direct|payload|qdma): [^\n]+", log))
    require(len(markers) == 3 and digests.setdefault("markers", markers) == markers, "callback mismatch")
    # Expected behavioral correction: the old shared attachment acts on
    # MAC1, the candidate does not. The common PASS/DROP payloads must match.
    xdp = re.search(r"fe-xdp-direct: status=0 pass=2 drop=3 other_delivered=(\d) "
                    r"other_drops=(\d) malformed=(\d) digest=([a-f0-9]{8})", log)
    require(xdp is not None, "missing direct XDP marker")
    expected = ("0", "1", "0") if arm == "C" else ("1", "0", "2")
    require(xdp.groups()[:3] == expected, "XDP owner/invalid-frame handling")
    require(digests.setdefault("xdp", xdp[4]) == xdp[4], "XDP common payload mismatch")
    kick = ("0", "0") if arm == "C" else ("1", "5")
    work = ("0", "0") if arm == "C" else ("2", "1")
    require(re.findall(r"fe-qdma-liveness: stop-kick=(\d) completed=(\d) queued=5", log)
            == [kick], "deferred QDMA doorbell")
    require(re.findall(r"fe-qdma-liveness: xdp-budget=2 first-return=(\d) "
                       r"still-complete=1 next-return=(\d)", log) == [work], "TX XDP budget")
    seen = set()
    for line in log.splitlines():
        if "fe-softbench: bytes_per_frame" not in line:
            continue
        row = dict(re.findall(r"(\w+)=([0-9a-f]+)", line))
        length = int(row["bytes_per_frame"])
        require(length not in seen and length in (64, 1500), "unexpected length")
        seen.add(length)
        for key, value in (("warm_batches", 128), ("batches", 1024), ("frames_per_batch", 4),
                           ("rx_frames", 4096), ("tx_frames", 4096), ("rx_bytes", length * 4096),
                           ("tx_bytes", length * 4096)):
            require(int(row[key]) == value, key)
        for key in ("tick_hz", "digest"):
            require(digests.setdefault((length, key), row[key]) == row[key], key + " mismatch")
        for stage in ("rx", "tx_submit", "tx_reclaim", "empty"):
            value = int(row[stage + "_ticks"]) / 4096
            require(value >= 0 if stage == "empty" else value > 0, stage + " invalid counter")
            measurements.setdefault((length, stage), []).append(value)
    require(seen == {64, 1500}, "incomplete frame sizes")


def difference(r, c):
    return 100 * (r - c) / c


for (length, stage), values in measurements.items():
    c1, c2, r1, r2, c3, r3, r4, c4 = values
    if stage == "empty":
        print(f"{length}B empty timer ticks/frame: {min(values):.4f}..{max(values):.4f}")
        continue
    floor = max(abs(difference(a, b)) for a, b in ((c1, c2), (r1, r2), (c3, c4), (r3, r4)))
    abba = (difference(r3, c3), difference(r4, c4))
    c = statistics.median((c3, c4))
    r = statistics.median((r3, r4))
    resolved = floor < 5 / 3 and abba[0] * abba[1] > 0 and min(map(abs, abba)) >= 5
    verdict = ("higher" if r > c else "lower") if resolved else "unresolved"
    print(f"{length}B {stage} ticks/frame C={c:.4f} Rust={r:.4f} "
          f"paired={abba[0]:+.2f}%/{abba[1]:+.2f}% floor={floor:.2f}% {verdict} (TCG only)")
