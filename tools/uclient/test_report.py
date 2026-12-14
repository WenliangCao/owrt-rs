"""Independent falsifiers for the frozen pairing, resolution and noise gate."""

import unittest
from bench import ORDER, summarize


def observations(a, b):
    return [[[a if s == "A" else b] for s in order] for order in ORDER]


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
