"""The declared noise floor and paired direction gate must actually reject nulls."""
import unittest

from bench import score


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
