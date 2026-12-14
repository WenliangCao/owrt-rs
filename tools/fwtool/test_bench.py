"""The declared noise floor and paired direction gate must actually reject nulls."""
import io
import json
from pathlib import Path
import unittest

from bench import same, score


def sample(a, b, control=100):
    blocks = []
    for i, n in enumerate(b):
        pair = [100, control]
        comparison = [a, n, n, a]
        blocks.append([[x] for x in (comparison + pair if i % 2 else pair + comparison)])
    return score(blocks, 0)


class PairedTiming(unittest.TestCase):
    def test_interleaving_and_thresholds(self):
        positive = sample(200, [130] * 8 + [240])
        self.assertEqual(positive["change_pct"], -35)
        self.assertTrue(positive["clears_floor"])
        self.assertFalse(sample(200, [130] * 7 + [240] * 2)["clears_floor"])
        self.assertFalse(sample(200, [195] * 9)["clears_floor"])
        self.assertFalse(sample(200, [170] * 9, 130)["clears_floor"])
        self.assertTrue(sample(200, [240] * 9)["clears_floor"])
        self.assertNotIn("change_pct", sample(0, [0] * 9))

    def test_observer_checks_full_output_and_eof(self):
        image = b"x" * 70000
        self.assertTrue(same(io.BytesIO(image), memoryview(image)))
        self.assertFalse(same(io.BytesIO(image + b"!"), image))
        self.assertFalse(same(io.BytesIO(image[:-1]), image))
        self.assertFalse(same(io.BytesIO(image[:-1] + b"!"), image))

    def test_published_statistics_replay_all_rows(self):
        data = Path(__file__).resolve().parents[2] / "docs/research/fwtool/data"
        raw = json.loads((data / "raw.json").read_text())
        report = json.loads((data / "measurements.json").read_text())["summary"]
        self.assertEqual(len(raw.pop("read-reference")), 9)
        self.assertEqual(raw.keys(), report.keys())
        for label, blocks in raw.items():
            with self.subTest(case=label):
                self.assertEqual(len(blocks), 9)
                for block in blocks:
                    self.assertEqual(len(block), 6)
                    self.assertTrue(all(len(row) == 3 and min(row) >= 0 for row in block))
                for i, unit in enumerate(("cpu_us", "wall_ns", "wait4_maxrss_kib")):
                    self.assertEqual(score(blocks, i), report[label][unit])
