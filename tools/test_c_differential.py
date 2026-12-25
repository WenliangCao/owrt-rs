# SPDX-License-Identifier: GPL-2.0-only
"""Offline guards for image-specific C differentials."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import c_differential as diff
import odhcpd_baseline as dhcp
import odhcpd_compare as compare
import r1_reference_oracle as reload_oracle


class ReferenceTests(unittest.TestCase):
    def setUp(self):
        self.components = json.loads(diff.SPEC.read_text())["components"]

    def test_pins_and_image_ids_move_together(self):
        old = diff.reference_files(self.components, "25.12.6")
        new = diff.reference_files(self.components, "25.12.7")
        self.assertEqual({path for path in old if old[path] != new[path]}, {
            "usr/sbin/dnsmasq", "usr/sbin/odhcpd", "usr/sbin/uhttpd", "sbin/procd",
        })
        for path, digest in reload_oracle.EXPECTED_RELEASE_ARTIFACTS["25.12.7"].items():
            self.assertEqual(new[path], digest)
        with self.assertRaises(ValueError):
            diff.reference_files(self.components, "25.12.8")
        for version in ("25.12.6", "25.12.7"):
            binary = {name: Path(c["binary"]) for name, c in self.components.items()}
            gates = diff.gates(Path("inputs"), Path("out"), binary, version)
            self.assertEqual(gates.keys(), diff.WRONG.keys())
            for name in ("logd", "httpd", "reload-config"):
                command = gates[name][1]
                self.assertEqual(command[command.index("--image-id") + 1], "openwrt-" + version)

    def test_odhcpd_pins_verify_stock_before_replacing_daemon(self):
        for version, pin in (("25.12.6", dhcp.C_SHA), ("25.12.7", dhcp.C_SHA_7)):
            self.assertEqual(diff.reference_files(self.components, version)["usr/sbin/odhcpd"], pin)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            path = root / "usr/sbin/odhcpd"
            path.parent.mkdir(parents=True)
            path.write_bytes(b"old")
            release = root / "etc/openwrt_release"
            release.parent.mkdir()
            with patch.object(dhcp, "C_SHA", diff.sha256(path)):
                for version in ("25.12.5", "25.12.6"):
                    release.write_text(f"DISTRIB_RELEASE='{version}'\n")
                    self.assertEqual(dhcp.stock_identity(root), diff.sha256(path))
                release.write_text("DISTRIB_RELEASE='25.12.7'\n")
                with self.assertRaisesRegex(RuntimeError, "identity mismatch"):
                    dhcp.stock_identity(root)
                path.write_bytes(b"new")
                with patch.object(dhcp, "C_SHA_7", diff.sha256(path)):
                    self.assertEqual(dhcp.stock_identity(root), diff.sha256(path))
                    for invalid in ("", "DISTRIB_RELEASE='25.12.8'\n", release.read_text() * 2):
                        release.write_text(invalid)
                        with self.assertRaisesRegex(RuntimeError, "unsupported OpenWrt release"):
                            dhcp.stock_identity(root)

    def test_missing_duplicate_and_extra_pins_fail(self):
        rows = diff.STOCK_7.read_text().splitlines(keepends=True)
        for invalid in (rows[1:], rows + rows[:1], rows + ["0" * 64 + "  unexpected\n"]):
            with patch.object(diff, "STOCK_7") as manifest:
                manifest.read_text.return_value = "".join(invalid)
                with self.assertRaises(ValueError):
                    diff.reference_files(self.components, "25.12.7")

    def test_bad_bytes_symlinks_and_missing_references_before_copy(self):
        with tempfile.TemporaryDirectory() as tmp:
            inputs = Path(tmp)
            root = inputs / "stock"
            root.mkdir()
            (inputs / "rootfs").symlink_to(root)
            path = root / "program"
            path.write_bytes(b"stock")
            expected = {"program": diff.sha256(path)}
            self.assertEqual(diff.check_reference(inputs, expected, []), [])
            path.rename(root / "copy")
            self.assertTrue(diff.check_reference(inputs, expected, []))
            path.symlink_to("copy")
            self.assertTrue(diff.check_reference(inputs, expected, []))
            path.unlink()
            path.write_bytes(b"wrong")
            self.assertTrue(diff.check_reference(inputs, expected, []))


class PrefixExpiryTests(unittest.TestCase):
    @staticmethod
    def sample(*, pin=dhcp.C_SHA_7, legacy=False):
        def packet(prefix):
            item = {"prefix": prefix, "length": 62, "valid": 50}
            return {"decoded": {"options": [{"code": 25, "items": [item]}]}}

        def route(prefix):
            return {"dst": prefix + "/62", "dev": "br-lan", "gateway": "fe80::2"}

        a, b = "fd12:3456:789a:4::", "fd12:3456:789a:8::"
        if legacy:
            a, b = "fd12:3456:789a:8::", "fd12:3456:789a:c::"
        stale = [route(f"2001:db8:1:{suffix}::") for suffix in ("8", "c")] if legacy else []
        extra = [route(f"2001:db8:2:{suffix}::") for suffix in ("8", "c")] if legacy else []
        return {"events": {
            "identity": {"sha256": pin, "reference_sha256": pin},
            "finite_rebound": packet(a), "pd_prefix_race": packet(b),
            "before_expiry": {"routes": [route(a), route(b), *extra, *stale]},
            "after_expiry_before_packet": {"routes": stale},
        }, "enhancements": {"expiry_no_old_pd_route": not legacy}}

    def test_exception_applies_only_to_the_old_reference(self):
        key = "enhancements/expiry_no_old_pd_route"
        old = compare.expected_differences("finite", self.sample(pin=dhcp.C_SHA, legacy=True),
                                           self.sample(pin=dhcp.C_SHA))
        self.assertEqual(old[key], (False, True))
        self.assertNotIn(key, compare.expected_differences("finite", self.sample(), self.sample()))
        with self.assertRaisesRegex(ValueError, "reference identity"):
            compare.expected_differences("finite", self.sample(), self.sample(pin=dhcp.C_SHA))
        with self.assertRaisesRegex(ValueError, "delegated routes"):
            compare.expected_differences("finite", self.sample(pin=dhcp.C_SHA), self.sample(pin=dhcp.C_SHA))

    def test_absent_wrong_duplicate_or_expired_routes_fail_on_either_side(self):
        for idx in (0, 1):
            for mutation in ("missing", "duplicate", "extra", "device", "stale", "flag"):
                pair = [self.sample(), self.sample()]
                side = pair[idx]
                before = side["events"]["before_expiry"]["routes"]
                if mutation == "missing":
                    before.clear()
                elif mutation == "duplicate":
                    before[1] = before[0]
                elif mutation == "extra":
                    before.append(before[0])
                elif mutation == "device":
                    before[1]["dev"] = "wan0"
                elif mutation == "stale":
                    side["events"]["after_expiry_before_packet"]["routes"] = before
                else:
                    side["enhancements"]["expiry_no_old_pd_route"] = False
                with self.subTest(idx=idx, mutation=mutation), self.assertRaises(ValueError):
                    compare.expected_differences("finite", *pair)

    def test_legacy_exception_is_limited_to_the_two_known_stale_routes(self):
        candidate = self.sample(pin=dhcp.C_SHA)
        for snapshot in ("before_expiry", "after_expiry_before_packet"):
            old = self.sample(pin=dhcp.C_SHA, legacy=True)
            old["events"][snapshot]["routes"].pop()
            with self.subTest(snapshot=snapshot), self.assertRaises(ValueError):
                compare.expected_differences("finite", old, candidate)

    def test_packet_missing_from_both_runs_cannot_pass_as_a_match(self):
        case = self.sample()
        case["checks"] = {}
        case["events"]["only"] = {"sent_ns": 1, "timeout": True}
        with self.assertRaisesRegex(ValueError, "expected 19"):
            compare.compare("baseline", case, case)
