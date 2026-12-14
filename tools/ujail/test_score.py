"""The cross-case check is additional; it must not change any per-case estimate."""
from itertools import combinations
from pathlib import Path
import unittest

from score import schedule, score

LOG = Path(__file__).resolve().parents[2] / "docs/reviews/ujail/evidence/lab.log"


class BatchOrder(unittest.TestCase):
    def test_orders(self):
        rows = [line for line in LOG.read_text().splitlines() if line.startswith("BENCH ")]
        self.assertEqual(len(rows), 72)
        values = score(rows)
        groups = [[line for line in rows if line.split()[1] == case]
                  for case in ("caps", "mount", "aliases")]
        contiguous = groups[0] + groups[1] + groups[2]
        cycle = ((0, 1, 2), (1, 2, 0), (2, 0, 1))
        rotated = [groups[i][j] for j in range(24) for i in cycle[j % 3]]
        for name, trial in (("contiguous", contiguous), ("rotated", rotated)):
            self.assertEqual(schedule(trial), name)
            self.assertEqual(score(trial), values)
            # Every one-row omission and every single transposition must fail.
            for i in range(len(trial)):
                with self.assertRaises(ValueError):
                    score(trial[:i] + trial[i + 1:])
            for a, b in combinations(range(len(trial)), 2):
                bad = trial.copy()
                bad[a], bad[b] = bad[b], bad[a]
                with self.assertRaises(ValueError):
                    score(bad)


if __name__ == "__main__":
    unittest.main()
