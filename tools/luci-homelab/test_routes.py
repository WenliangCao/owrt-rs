"""Contract changes must identify every old and new kernel filter target."""
from collections import Counter
import unittest

from routes import canonical, compare


KERNEL = "admin/status/logs/dmesg"
ORIGINAL = ("logFacilitySelect", "invertLogFacilitySearch", "logSeveritySelect",
            "logSeveritySelect", "invertLogSeveritySearch")
FIXED = ("logFromTime", "invertLogRangeTime", "logToTime", "logSeveritySelect", "invertSeverity")


def sample(route, labels, controls=FIXED):
    signatures = Counter(canonical(["label", {"for": name}]) for name in labels)
    signatures.update(canonical(["input", {"id": name}]) for name in controls)
    page = {"status": 200, "truncated": False, "controls": list(signatures.items()), "texts": []}
    return {"routes": {route: page}, "login": {}, "menu": {}, "summary": {}}


class LabelChanges(unittest.TestCase):
    def test_kernel_change_is_reported_and_no_other_route_is_relaxed(self):
        result = compare(sample(KERNEL, ORIGINAL), sample(KERNEL, FIXED))
        self.assertTrue(result["pass"])
        self.assertEqual(result["changes"][0]["kind"], "corrected_label_targets")
        self.assertEqual(len(result["changes"][0]["mapping"]), 4)
        other = "admin/status/logs/syslog"
        self.assertFalse(compare(sample(other, ORIGINAL), sample(other, FIXED))["pass"])

    def test_missing_or_duplicated_binding_or_lost_input_still_fails(self):
        old = sample(KERNEL, ORIGINAL)
        for n in range(len(FIXED)):
            without = FIXED[:n] + FIXED[n+1:]
            with self.subTest(target=FIXED[n]):
                self.assertFalse(compare(old, sample(KERNEL, without))["pass"])
                self.assertFalse(compare(old, sample(KERNEL, FIXED + (FIXED[n],)))["pass"])
                self.assertFalse(compare(old, sample(KERNEL, FIXED, without))["pass"])


if __name__ == "__main__":
    unittest.main()
