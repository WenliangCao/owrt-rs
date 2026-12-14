"""Lightweight CI replay; no host RNG, kernel configuration or ARM guest."""
from collections import Counter
import csv
import json
from pathlib import Path
import unittest

import metrics

REPORT = Path(__file__).resolve().parents[2] / "docs/reviews/native-entropy"
DATA = REPORT / "evidence"


def read(name):
    return json.loads((DATA / (name + ".json")).read_text())


class Receipt(unittest.TestCase):
    def test_guest_output_and_measurements(self):
        report = read("metrics")
        for name in ("dual", "health", "only", "baseline", "counts", "bench"):
            with self.subTest(name=name):
                rows = (DATA / (name + ".log")).read_text().splitlines()
                self.assertEqual(metrics.validate(rows, name), report[name])
        # Validation, not a byte-distribution test: exact byte accounting.
        old = metrics.validate((DATA / "pilot-counts.log").read_text().splitlines(), "counts")
        after = report["counts"]
        for unchanged in ("C", "Rust", "keep", "preinit"):
            self.assertEqual(after[unchanged], old[unchanged])
        self.assertEqual(old["create"][1] - after["create"][1], 4 * (8192 - 1024))

    def test_volume_control_checks_are_required(self):
        for mode in ("dual", "only", "health"):
            rows = (DATA / (mode + ".log")).read_text().splitlines()
            for probe, count in (("controls", 27), ("volume", 16)):
                label = f"{probe} {count}"
                i = rows.index(label)
                for replacement in ([], [f"{probe} {count - 1}"], [label] * 2):
                    with self.subTest(mode=mode, replacement=replacement):
                        with self.assertRaises(ValueError):
                            metrics.validate(rows[:i] + replacement + rows[i + 1:], mode)

    def test_overlay_lifecycle(self):
        runs = read("metrics")["pivot"]
        self.assertEqual(set(runs), {"baseline", "installed_stock", "native_only", "control_shared"})
        for mode, pair in runs.items():
            with self.subTest(mode=mode):
                self.assertEqual(set(pair), {"first", "warm"})
                for phase, rows in pair.items():
                    self.assertEqual(rows[:5], ["disk", "rom", mode, "source", "mounted"])
                    self.assertLess(rows.index("ready"), rows.index("durable"))
                    self.assertEqual(rows[-1], "complete")
                    if phase == "warm":
                        self.assertLess(rows.index("warm"), rows.index("ready"))
                        if mode != "baseline":
                            self.assertLess(rows.index("durable"), rows.index("pending_rejected"))
                            self.assertLess(rows.index("pending_rejected"), rows.index("reset_rejected"))
        self.assertIn("selected", runs["installed_stock"]["first"])
        self.assertIn("restored", runs["installed_stock"]["warm"])
        self.assertIn("shared_dispatch", runs["control_shared"]["warm"])

    def test_ledger_and_dependency_edges(self):
        with (REPORT / "source.tsv").open() as fp:
            items = list(csv.DictReader(fp, delimiter="\t"))
        origins = Counter(item["origin"].split("-")[0] for item in items)
        self.assertEqual(origins, {"urngd": 58, "ubox": 2, "libubox": 55, "v0.4.1": 10})
        self.assertEqual(len({(r["origin"], r["file"], r["line"]) for r in items}), len(items))
        doc = (REPORT / "coverage.md").read_text()
        for contract, n in Counter(item["contract"] for item in items).items():
            self.assertIn(f"{contract} ({n})", doc)
        layout = read("layout")
        edges = layout["inventory"]["getrandom_symbols"]
        self.assertTrue(edges["lib/libc.so"]["definition"])
        self.assertTrue(edges["usr/sbin/dropbear"]["import"])
        self.assertTrue(all(n > 0 for n in layout["inventory"]["other_needed"].values()))
        self.assertEqual(len(layout["lifecycle"]), 6)
        for group in ("fallback", "native-only"):
            self.assertEqual(len(layout["transactions"][group]), 4)
