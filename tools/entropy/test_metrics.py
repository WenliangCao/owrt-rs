"""Counterexamples to accepting plausible but incomplete guest output."""
import unittest

from metrics import SLOTS, costs, validate


class Gates(unittest.TestCase):
    def schedule(self, native):
        rows = []
        for v, block, slot, case in SLOTS:
            time = native[block] if v else 100
            rows.append(f"cost {v} {block} {slot} {case} {time} 200 300 1 2 3")
        return rows

    def test_schedule(self):
        rows = self.schedule([50, 50, 50])
        self.assertEqual(costs(rows)["preinit"]["cpu_us"]["direction"], "lower")
        for i in range(len(rows)):
            for bad in (rows[:i] + rows[i+1:], rows[:i] + [rows[i]] + rows[i:],
                        rows[:i] + [rows[i-1]] + rows[i+1:]):
                with self.assertRaises(ValueError):
                    costs(bad)
        with self.assertRaises(ValueError):
            costs([rows[0][:-1] + "-1", *rows[1:]])

    def test_noise_and_reversal(self):
        for native, want in (([95] * 3, "unresolved"), ([50, 50, 150], "unresolved"),
                             ([60, 75, 90], "unresolved"), ([120] * 3, "higher")):
            measured = costs(self.schedule(native))["rotate_create"]["cpu_us"]
            self.assertEqual(measured["direction"], want)

    def test_approval_is_not_a_marker(self):
        rows = ["sys", "dev", "disk", "ready", "fs", "mounted", "frequency 24000000",
                "cli 0 24", "normal 0 13", "idle 0 900 -1 900 0 0 3000 0", "service 0 TERM 0",
                "service 0 INT 0", "procd 0", "accepted"]
        validate(rows, "baseline")
        for i in range(len(rows)):
            with self.assertRaises(ValueError):
                validate(rows[:i] + rows[i+1:], "baseline")
        for scenario in ("dual", "only", "health", "counts", "bench"):
            with self.assertRaises(ValueError):
                validate(rows, scenario)


if __name__ == "__main__":
    unittest.main()
