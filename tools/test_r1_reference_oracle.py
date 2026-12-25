"""Offline fixture, identity and result checks; no router, chroot or SDK."""
import json
import os
from pathlib import Path
import stat
import tempfile
import unittest
from unittest.mock import patch

import r1_candidate_check as candidate
import r1_reference_oracle as oracle


class RootCopyTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.source = self.root / "source"
        (self.source / "etc").mkdir(parents=True)
        self.release = self.source / "etc/openwrt_release"
        self.release.write_text("DISTRIB_RELEASE='25.12.6'\n")

    def test_release_maps_keep_the_original_pins_and_isolate_new_busybox(self):
        self.assertEqual(oracle.EXPECTED_ARTIFACTS["bin/busybox"], "54d4139265132254e5601cb65d8617a928d5d5867c044ef701d53b973daafe09")
        self.assertEqual(oracle.EXPECTED_RELEASE_ARTIFACTS["25.12.5"], oracle.EXPECTED_ARTIFACTS)
        new = oracle.EXPECTED_RELEASE_ARTIFACTS["25.12.6"]
        self.assertEqual(new["bin/busybox"], "aeeda86015e809106a5d247fd8504ac45e01bde0711f4d80af60fc2885ee923a")
        latest = oracle.EXPECTED_RELEASE_ARTIFACTS["25.12.7"]
        self.assertEqual(latest, {**new, "bin/busybox": "a600e118642b6b2cc1d137f06c81e7da32156b2452173145deb82a120ee8dc42"})
        self.assertEqual({key: value for key, value in new.items() if key != "bin/busybox"},
                         {key: value for key, value in oracle.EXPECTED_ARTIFACTS.items() if key != "bin/busybox"})

    def test_unknown_release_and_wrong_artifact_hash_fail_before_copy(self):
        with patch.object(oracle.subprocess, "run") as copy:
            self.release.write_text("DISTRIB_RELEASE='25.12.8'\n")
            with self.assertRaisesRegex(SystemExit, "unsupported rootfs release"):
                oracle.prepare_rootfs(self.source, self.root / "copy")
            self.release.write_text("DISTRIB_RELEASE='25.12.6'\n")
            with patch.object(oracle, "sha256_file", return_value="0" * 64), \
                    self.assertRaisesRegex(SystemExit, "identity gate failed"):
                oracle.prepare_rootfs(self.source, self.root / "copy")
            copy.assert_not_called()

    def test_private_copy_preserves_fifo_and_refuses_existing_destination(self):
        expected = {}
        for relative in oracle.EXPECTED_ARTIFACTS:
            path = self.source / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("fixture:" + relative)
            expected[relative] = oracle.sha256_file(path)
        os.mkfifo(self.source / "fifo", 0o600)
        destination = self.root / "copy"
        with patch.dict(oracle.EXPECTED_RELEASE_ARTIFACTS, {"25.12.6": expected}):
            self.assertEqual(oracle.prepare_rootfs(self.source, destination, delivery_adapter=False), expected)
            self.assertTrue(stat.S_ISFIFO((destination / "fifo").stat().st_mode))
            self.assertEqual((destination / "fifo").stat().st_mode & 0o777, 0o600)
            self.assertEqual((destination / "bin/ubus").read_bytes(), (self.source / "bin/ubus").read_bytes())
            with self.assertRaises(FileExistsError):
                oracle.prepare_rootfs(self.source, destination, delivery_adapter=False)


class GateTests(unittest.TestCase):
    """Use synthetic transcripts, never launch the privileged harness."""

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        (self.root / "var/run").mkdir(parents=True)
        self.cases = self.root / "cases"
        self.cases.mkdir()
        # Every test here must stay offline, even if the gate changes.
        guard = patch.object(oracle.subprocess, "run", side_effect=AssertionError("unexpected command"))
        self.command = guard.start()
        self.addCleanup(guard.stop)

    def test_case_identity_is_unique_and_checked_before_preparation(self):
        self.cases.joinpath("a.json").write_text(json.dumps({"id": "known", "given": {}}))
        with patch.object(oracle, "EXPECTED_CASE_IDS", {"known"}):
            for other in ({"id": "known"}, {"id": "extra"}, {}, {"id": []}):
                self.cases.joinpath("b.json").write_text(json.dumps(other))
                for harness in (oracle, candidate):
                    with self.subTest(other=other, harness=harness.__name__):
                        rows, problems = harness.run_reference_cases(self.root, self.cases)
                        self.assertFalse(rows)
                        self.assertIn("identity", problems[0])

    def test_agreement_alone_is_not_a_success_witness(self):
        case = {"id": "known", "evidence": "DEP",
                "given": {"baseline": {"a": "old"}, "etc_config": {"a": "new"}, "var_run_uci": {}},
                "expect": {"events": ["a"], "baseline": {"a": "new"}}}
        self.cases.joinpath("a.json").write_text(json.dumps(case))
        path = self.root / "var/run/config.md5"

        def run(*, baseline=None, status=0, reference_status=0, outcome="success",
                trace_status=0, count=1, reverse=False, different=False):
            baseline = {"a": "a" * 32} if baseline is None else baseline
            data = b"".join(f"{v}  /var/run/config.check/{k}\n".encode() for k, v in baseline.items())
            path.write_bytes(data)
            traces = [
                {"kind": "comparison", "compared_count": 1, "changed_entries": ["a"],
                 "new_baseline_count": count},
                {"kind": "delivery", "package": "a", "outcome": outcome, "status": trace_status},
                {"kind": "complete", "delivery_failures": 0, "baseline_rewritten": True},
            ]
            common = {"exit_status": 0, "baseline": baseline}
            ref = dict(common, deliveries=[{"package": "a", "status": reference_status}])
            rust = dict(common, deliveries=[{"package": "a", "status": status}], raw_events=[],
                        traces=traces[::-1] if reverse else traces,
                        baseline_bytes=data + (b"x" if different else b""))
            with patch.object(oracle, "EXPECTED_CASE_IDS", {"known"}), \
                    patch.object(oracle, "establish_baseline", return_value={"a": "b" * 32}), \
                    patch.object(candidate, "run_candidate", return_value=rust), \
                    patch.object(oracle, "run_exact", return_value=ref):
                rows, problems = candidate.run_reference_cases(self.root, self.cases)
            self.assertEqual(len(rows), 1)
            self.assertEqual(rows[0]["passed"], not problems)
            return rows[0]["passed"]

        self.assertTrue(run())
        for change in (dict(baseline={}), dict(baseline={"a": oracle.EMPTY_MD5}),
                       dict(status=1), dict(reference_status=1), dict(outcome="timeout"),
                       dict(trace_status=7), dict(count=0), dict(reverse=True), dict(different=True)):
            with self.subTest(change=change):
                self.assertFalse(run(**change))

    def test_dotted_tokens_may_be_empty_or_resolved(self):
        tokens = {"dhcp.bak-x": "<EMPTY>", "dhcp.state": "SECTION"}
        correct = {"dhcp.bak-x": oracle.EMPTY_MD5, "dhcp.state": "a" * 32}
        self.assertTrue(oracle.baseline_matches(tokens, correct))
        for name in tokens:
            flipped = oracle.EMPTY_MD5 if name == "dhcp.state" else "b" * 32
            self.assertFalse(oracle.baseline_matches(tokens, {**correct, name: flipped}))

    def test_lf_is_the_record_boundary_and_last_tab_precedes_status(self):
        name = b"raw-\xff\twith\rcontrols\v\xe2\x80\xa8"
        text = os.fsdecode(name)
        (self.root / "var/run/config.md5").write_bytes(
            b"a" * 32 + b"  /var/run/config.check/" + name + b"\n")
        self.assertEqual(oracle.parse_baseline(self.root), {text: "a" * 32})
        oracle.write_statuses(self.root, [])
        log = self.root / "tmp/r1-delivery.log"
        self.assertEqual(oracle.read_deliveries(self.root), [])
        log.write_bytes(name + b"\t0\nsecond\tpending\n")
        self.assertEqual(oracle.read_deliveries(self.root), [
            {"package": text, "status": 0, "outcome": "exited"},
            {"package": "second", "status": None, "outcome": "pending"},
        ])
        log.write_bytes(b"undelimited\n")
        with self.assertRaises(ValueError):
            oracle.read_deliveries(self.root)
        trace = {"schema": 1, "kind": "delivery", "package": "first\u2028second"}
        self.assertEqual(candidate.parse_traces(json.dumps(trace, ensure_ascii=False).encode()), [trace])

    def test_mismatched_receipts_fail_even_under_optimized_python(self):
        oracle.write_statuses(self.root, [])
        (self.root / "tmp/r1-delivery-ready").touch()
        (self.root / "var/run/config.md5").touch()
        self.command.side_effect = None
        self.command.return_value.stderr = b""
        self.command.return_value.returncode = 0
        with patch.object(candidate, "raw_events", return_value=[{"event": "receive", "package_hex": "41"}]):
            with self.assertRaisesRegex(ValueError, "raw protocol"):
                candidate.run_candidate(self.root, [])

    def test_legacy_size_comparison_is_observable_but_not_a_rejection(self):
        # Decision 0022 removed this verdict. Keep schema v1 reports comparable.
        out = self.root / "out.json"
        binary = self.root / "sample"
        binary.write_bytes(b"a" * (512 * 1024 + 1))
        args = ["r1", "--rootfs", str(self.root), "--candidate", str(binary),
                "--cases", str(self.cases), "--output", str(out),
                "--image-id", "offline", "--recorded-at", "fixture"]

        def prepare(_source, destination, **kwargs):
            (destination / "sbin").mkdir(parents=True)
            return {}

        case = dict(candidate_events=["a"], reference_events=["a"],
                    baseline_byte_equivalent=True, trace_delivery_equivalent=True)
        with patch("sys.argv", args), patch("builtins.print"), \
                patch.object(oracle, "prepare_rootfs", side_effect=prepare), \
                patch.object(candidate, "run_reference_cases", return_value=([case] * 11, [])), \
                patch.object(candidate, "run_fault_cases", return_value=([], [])), \
                patch.object(candidate, "run_f26_cases", return_value=([], [])):
            candidate.main()
        report = json.loads(out.read_text())
        self.assertEqual(report["candidate"]["size_bytes"], 524289)
        self.assertFalse(report["gate"]["within_size_budget"])
        self.assertFalse(report["method"]["size_budget_enforced"])
        self.assertTrue(report["gate"]["passed"])


if __name__ == "__main__":
    unittest.main()
