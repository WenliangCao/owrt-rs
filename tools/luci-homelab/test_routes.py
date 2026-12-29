"""A successful HTTP response can still render a different LuCI page."""
from collections import Counter
import unittest

from routes import availability, canonical, capture, compare, parse_page


KERNEL = "admin/status/logs/dmesg"
ORIGINAL = ("logFacilitySelect", "invertLogFacilitySearch", "logSeveritySelect",
            "logSeveritySelect", "invertLogSeveritySearch")
FIXED = ("logFromTime", "invertLogRangeTime", "logToTime", "logSeveritySelect", "invertSeverity")


def sample(route, labels, controls=FIXED):
    signatures = Counter(canonical(["label", {"for": name}]) for name in labels)
    signatures.update(canonical(["input", {"id": name}]) for name in controls)
    page = {"status": 200, "truncated": False, "controls": list(signatures.items()), "texts": []}
    return {"routes": {route: page}, "login": {}, "menu": {}, "summary": {}}


class PageIdentity(unittest.TestCase):
    def test_routes_with_a_different_ip_provider_are_not_comparable(self):
        before = sample("admin/status/routes", ORIGINAL)
        after = {**before, "profiles": ["ip-tiny:index-a"]}
        self.assertFalse(compare(before, after)["pass"])
        self.assertFalse(compare(after, {**after, "profiles": ["ip-tiny:index-b"]})["pass"])
        self.assertTrue(compare(after, after)["pass"])

    def test_absent_fw3_returns_the_zones_page(self):
        path = "admin/network/firewall/custom"
        target = "admin/network/firewall/zones"
        parsed = parse_page(b'<body data-page="admin-network-firewall-zones">',
                            {target.replace("/", "-"): target})
        self.assertEqual(parsed["rendered_route"], target)
        self.assertEqual(availability(200, path, {target}, target), "other_page")
        self.assertEqual(availability(200, target, {target}, target), "reachable")
        self.assertEqual(availability(404, path, {target}, None), "dependency_or_hardware_unavailable")

    def test_only_known_unambiguous_body_markers_are_kept(self):
        path = "admin/system/package-manager"
        known = {path.replace("/", "-"): path}
        body = b'<body data-page="admin-system-package-manager">'
        self.assertEqual(parse_page(body, known)["rendered_route"], path)
        for raw in [b"", b'<div data-page="admin-system-package-manager">',
                    b'<body data-page="unknown-content" data-page="admin-system-package-manager">',
                    body + body, b'<body data-page="unknown-content">']:
            parsed = parse_page(raw, known)
            self.assertIsNone(parsed["rendered_route"])
            self.assertNotIn("unknown-content", str(parsed))
        with self.assertRaisesRegex(ValueError, "ambiguous"):
            capture(0, ["admin/a-b", "admin/a/b"])

    def test_changed_or_lost_identity_fails_even_with_identical_controls(self):
        before = sample(KERNEL, FIXED)
        after = sample(KERNEL, FIXED)
        after["routes"][KERNEL]["rendered_route"] = None
        self.assertFalse(compare(before, after)["pass"])
        after["routes"][KERNEL]["rendered_route"] = KERNEL
        self.assertEqual(compare(before, after)["changes"][0]["kind"], "baseline_without_page_identity")
        before["routes"][KERNEL]["rendered_route"] = KERNEL
        self.assertTrue(compare(before, after)["pass"])
        for target in [None, "admin/status/logs/syslog"]:
            after["routes"][KERNEL]["rendered_route"] = target
            self.assertFalse(compare(before, after)["pass"])
        del after["routes"][KERNEL]["rendered_route"]
        self.assertFalse(compare(before, after)["pass"])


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
