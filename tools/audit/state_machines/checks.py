"""Small offline negative controls for the optional audit utilities."""
from io import StringIO
import csv
import unittest

import evidence
import ledger


def inspect(sample):
    streams = [StringIO() for _ in range(3)]
    writers = [csv.writer(s, delimiter="\t") for s in streams]
    names = set()
    counts = ledger.inspect("mock.rs", sample, "rust", *writers, names)
    data = [list(csv.reader(s.getvalue().splitlines(), delimiter="\t")) for s in streams]
    return counts, names, *data


class Inventory(unittest.TestCase):
    def test_sites_stay_inside_their_function_and_guard(self):
        counts, names, sites, units, shapes = inspect(b"""
            mod m {
                struct Job { queued: bool, timer: Option<u32> }
                impl Job {
                    fn advance(&mut self) {
                        if self.queued && self.timer.is_some() {
                            self.timer.take();
                            self.queued = false;
                        }
                    }
                }
                #[test] fn checks() {}
            }
        """)
        self.assertEqual(names, {"advance", "checks"})
        self.assertEqual(counts["branch"], 2)
        self.assertEqual(shapes[0][5:7], ["queued", "timer"])
        self.assertEqual([u[4] for u in units if u[5] == "body"], ["source", "test"])
        guards = {s[2] for s in sites if s[6] == "branch"}
        changes = [s for s in sites if s[6] in ("mutation?", "write")]
        self.assertEqual([s[7] for s in changes], ["take", "self.queued"])
        self.assertTrue(all(s[5] in guards and s[1] == units[1][1] for s in changes))

    def test_parser_recovery_is_visible(self):
        self.assertGreater(inspect(b"fn unfinished( { return;")[0]["diagnostic"], 0)

    def test_ignored_is_not_a_pass_and_diagnostics_do_not_erase_a_test(self):
        summary = "test result: ok. 1 passed; 0 failed; 1 ignored;"
        sample = "test a ... diagnostic\nok\ntest b ... ignored, fixture absent\n" + summary
        self.assertEqual(evidence.cases(sample), [("a", False), ("b", True)])
        for broken in (sample.replace("1 passed", "2 passed"),
                       sample.replace("1 ignored", "0 ignored"),
                       sample.replace("0 failed", "1 failed"),
                       sample.replace(summary, "test result: FAILED.")):
            with self.assertRaises(ValueError):
                evidence.cases(broken)


if __name__ == "__main__":
    unittest.main()
