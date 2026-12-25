"""Pure transcript checks for c_cache_diff. No daemon or compiler needed."""
from contextlib import redirect_stdout
from io import StringIO
from itertools import cycle
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch
import unittest

from c_cache_diff import Comparison, RELEASES, main, verify_ptr_order


class ReferenceTests(unittest.TestCase):
    def test_mixed_release_sources_fail_before_build(self):
        self.assertEqual(RELEASES["25.12.6"].keys(), RELEASES["25.12.7"].keys())
        self.assertEqual({k for k, v in RELEASES["25.12.6"].items() if RELEASES["25.12.7"][k] != v},
                         {"cache.c", "rfc1035.c", "dnsmasq.h"})
        with TemporaryDirectory() as folder:
            ref = Path(folder)
            (ref / "dnsmasq").mkdir()
            (ref / "dnsmasq/cache.c").write_bytes(b"different source")
            for version in RELEASES:
                argv = ["diff", "--openwrt", version, "--reference", folder, "--out", str(ref / "output")]
                with patch("sys.argv", argv), self.assertRaisesRegex(SystemExit, version):
                    main()
                self.assertFalse((ref / "output").exists())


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


class BucketTests(unittest.TestCase):
    def test_collision_tie_reverses_only_on_import(self):
        notes = "CH HASH a 4\nCH HASH b 2\nCH HASH c 4"
        rows = [
            "CH A c:1 a:1 b:1 | 3 0", "CH T R4:c R4:a R4:b | 3 0",
            "P2 A a:1 c:1 b:1 | 3 0", "P2 T R4:a R4:c R4:b | 3 0",
        ]
        verify_ptr_order(rows, notes)
        for i, row in enumerate(rows):
            with self.subTest(row=i), self.assertRaises(SystemExit):
                copy = rows.copy()
                copy[i] = row.translate(str.maketrans("ac", "ca"))
                verify_ptr_order(copy, notes)
        with self.assertRaises(SystemExit):
            verify_ptr_order(rows, notes.replace("b 2", "b 5"))


if __name__ == "__main__":
    unittest.main()
