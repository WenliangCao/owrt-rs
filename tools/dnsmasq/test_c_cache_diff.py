"""Pure transcript checks for c_cache_diff. No daemon or compiler needed."""
from contextlib import redirect_stdout
from io import StringIO
from itertools import cycle
import unittest

from c_cache_diff import Comparison


class TranscriptTests(unittest.TestCase):
    # Two possible orders; counts and the ordering across steps are not free.
    a = ["CH A alpha beta | 2 0", "CH T alpha beta | 2 0"]
    b = ["CH A beta alpha | 2 0", "CH T beta alpha | 2 0"]

    def compare(self, result, *, label="multiple-ptr-export-order", other=None):
        runs = cycle([self.a, self.b if other is None else other])
        gate = Comparison("reverse-transfer")
        with redirect_stdout(StringIO()):
            gate.add(label, [], lambda: next(runs), result)
        return gate.different, gate.unstable

    def test_can_match_another_observed_run(self):
        self.assertEqual(self.compare(self.a), (0, 0))
        self.assertEqual(self.compare(self.b), (0, 2))

    def test_counters_cannot_be_permuted_with_the_records(self):
        self.assertGreater(self.compare(["CH A beta alpha | 0 2", self.b[1]])[0], 0)

    def test_cannot_splice_steps_from_different_runs(self):
        self.assertGreater(self.compare([self.a[0], self.b[1]])[0], 0)

    def test_unrelated_case_must_agree_on_the_first_run(self):
        self.assertGreater(self.compare(self.b, label="parent-abort-retains-removal")[0], 0)

    def test_bad_retry_length_is_not_a_witness(self):
        with self.assertRaises(SystemExit):
            self.compare(self.b, other=self.b + ["extra"])


if __name__ == "__main__":
    unittest.main()
