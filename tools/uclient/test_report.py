"""Independent falsifiers for the frozen pairing, resolution and noise gate."""

from pathlib import Path
import json
import subprocess
import unittest
from report import render
from differential import early_c_rejection
from bench import ORDER, summarize


def observations(a, b):
    return [[[a if s == "A" else b] for s in order] for order in ORDER]


class Control(unittest.TestCase):
    def test_only_the_specific_host_openssl_diagnostic(self):
        message = (
            b"SSL verify error: certificate has expired\nFailed to send request: Unknown error -1\n"
        )
        proc = subprocess.CompletedProcess([], 4, stderr=message)
        args = ["tls-expired", "control", False, 5, proc]
        self.assertTrue(early_c_rejection(*args))
        for i, bad in enumerate(
            ["tls-chain", "native", True, 4, subprocess.CompletedProcess([], 4, stderr=b"")]
        ):
            changed = args.copy()
            changed[i] = bad
            self.assertFalse(early_c_rejection(*changed))


class Evidence(unittest.TestCase):
    def test_published_tables_match_raw_abba_and_package_rows(self):
        public = Path(__file__).resolve().parents[2] / "docs/reviews/native-uclient"
        self.assertEqual(render(public), (public / "MEASUREMENTS.md").read_text())

    def test_published_ack_sensitivity_is_a_complete_holdout(self):
        public = Path(__file__).resolve().parents[2] / "docs/reviews/native-uclient"
        data = json.loads((public / "edge-holdout.json").read_text())
        self.assertEqual(data.pop("pre_decision_tree"), "93a22d8d906c5866717c535b15d7ab0a1cbd6fb1")
        self.assertEqual(
            set(data),
            {
                "tls1.2 bytes=262144",
                "tls1.2 bytes=2097152",
                "tls1.3 bytes=4194304",
                "tls1.3 bytes=8388608",
            },
        )
        tails = {"boundary_0": [], "boundary_4": []}
        for report in data.values():
            self.assertEqual(report["intervals_us"][-1], "drain_close")
            for alignment in ("standard", "aligned"):
                for output in ("null", "file"):
                    row = report["results"][f"{alignment} nodelay=0 sink={output}"]
                    self.assertEqual(set(row), set(tails))
                    for key, samples in row.items():
                        self.assertEqual(len(samples), 7)
                        tails[key].extend(t for _, _, t in samples)
        self.assertEqual(
            {key: (len(v), sum(t >= 35_000 for t in v)) for key, v in tails.items()},
            {"boundary_0": (112, 31), "boundary_4": (112, 1)},
        )


class Pairing(unittest.TestCase):
    def test_require_every_pair_and_nonzero_resolution(self):
        for before, after in [(100, 50), (100, 120)]:
            data = observations(before, after)
            summary = summarize(data, 0)
            self.assertTrue(summary["resolved"])
            self.assertEqual(summary["delta"], after - before)
            self.assertEqual(summary["pct"], after - before)
            data[-1] = [[100], [100], [100], [100]]
            self.assertFalse(summarize(data, 0)["resolved"])
        data = observations(100, 50)
        data[0][1] = [0]
        self.assertFalse(summarize(data, 0)["resolved"])
        self.assertEqual(summarize(data, 0)["zero_readings"], 1)

    def test_noisy_or_small_is_not_a_signal(self):
        self.assertFalse(summarize(observations(100, 90), 0)["resolved"])
        data = observations(100, 70)
        for row, order in zip(data, ORDER, strict=True):
            row[order.index("B")] = [60]
            row[order.rindex("B")] = [80]
        summary = summarize(data, 0)
        self.assertEqual(summary["pct"], -30)
        self.assertFalse(summary["resolved"])

    def test_partial_round_is_not_a_result(self):
        with self.assertRaises(ValueError):
            summarize(observations(100, 70)[:-1], 0)
