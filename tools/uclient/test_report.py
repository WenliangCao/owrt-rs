"""Independent falsifiers for the frozen pairing, resolution and noise gate."""

from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
import json
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from report import render
from differential import Matrix, early_c_rejection
from reproduce import cases
from bench import ORDER, summarize


def observations(a, b):
    return [[[a if s == "A" else b] for s in order] for order in ORDER]


class Control(unittest.TestCase):
    guest = (
        b"SSL verify error: certificate is self-signed or not signed by a trusted CA\n"
        b"Failed to send request: No error information\n"
    )

    def test_exact_c_backend_diagnostic_only(self):
        for guest, untrusted, detail in [
            (False, b"unable to get local issuer certificate", b"Unknown error -1"),
            (
                True,
                b"certificate is self-signed or not signed by a trusted CA",
                b"No error information",
            ),
        ]:
            for name in ("tls-expired", "tls-chain", "tls-missing-intermediate"):
                reason = b"certificate has expired" if name == "tls-expired" else untrusted
                text = (
                    b"SSL verify error: " + reason + b"\nFailed to send request: " + detail + b"\n"
                )
                proc = subprocess.CompletedProcess([], 4, stderr=text)
                args = [name, "control", guest, 5, proc]
                self.assertTrue(early_c_rejection(*args))
                wrong_case = "tls-chain" if name == "tls-expired" else "tls-expired"
                for i, bad in [
                    (0, wrong_case),
                    (0, "tls-name"),
                    (0, "tls-bad-store"),
                    (1, "native"),
                    (2, not guest),
                    (3, 4),
                ]:
                    changed = args.copy()
                    changed[i] = bad
                    self.assertFalse(early_c_rejection(*changed), changed)
                for stderr in (b"", text[:-1], text + b"\n", text.split(b"\n", 1)[1]):
                    proc.stderr = stderr
                    self.assertFalse(early_c_rejection(*args), stderr)
                proc.returncode, proc.stderr = 1, text
                self.assertFalse(early_c_rejection(*args))

    def test_early_c_rejection_still_enforces_native_and_side_effects(self):
        def replay(fault=None):
            peer = SimpleNamespace(log=[])

            def execute(label, directory, *_):
                if fault == (label, "file"):
                    (directory / "unexpected").write_bytes(b"")
                if fault == (label, "request"):
                    peer.log.append(None)
                out = b"x" if fault == (label, "stdout") else b""
                code = 4 if label == "control" or fault == (label, "code") else 5
                return subprocess.CompletedProcess([], code, stdout=out, stderr=self.guest)

            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                matrix = Matrix(root, root, root, qemu=True)
                matrix.execute = execute
                matrix.case("tls-missing-intermediate", [], peers=[peer], status=5, count=0)
                return matrix

        good = replay()
        self.assertEqual(good.rows[0]["status"], 5)
        self.assertEqual(
            good.early_rejections,
            [dict(name="tls-missing-intermediate", status=4, stderr=self.guest.decode())],
        )
        with self.assertRaisesRegex(AssertionError, "native: expected 5, got 4"):
            replay(("native", "code"))
        for label in ("control", "native"):
            for fault, message in [
                ("file", "wrong file"),
                ("request", "1 requests"),
                ("stdout", "wrong output"),
            ]:
                with self.assertRaisesRegex(AssertionError, f"{label}: {message}"):
                    replay((label, fault))

    def test_driver_only_excludes_verified_c_events_from_layout_parity(self):
        key = "tls-chain"
        row = dict(name=key, path="differential", status=5, requests=0, stderr=False)
        event = dict(name=key, status=4, stderr=self.guest.decode())
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)

            def write(arm, *events):
                (out / (arm + ".json")).write_text(
                    json.dumps(
                        dict(
                            cases=[row],
                            differential=1,
                            native_controls=0,
                            c_early_rejections=events,
                        )
                    )
                )

            for arm in ("host", "suite-host", "suite-guest"):
                write(arm)
            write("guest", event)
            with redirect_stdout(StringIO()) as log:
                cases(out)
            self.assertIn("guest: C rejected tls-chain", log.getvalue())
            self.assertIn("tls-chain\t5\t0\t", (out / "cases.tsv").read_text())
            for arm in ("host", "guest"):
                write(arm, event if arm == "host" else dict(event, stderr=""))
                with self.assertRaisesRegex(AssertionError, "unexpected certificate diagnostic"):
                    cases(out)
                write(arm)


class Resume(unittest.TestCase):
    def test_control_and_rust_file_contents_are_independently_required(self):
        def exercise(control, native):
            def execute(label, directory, *_):
                (directory / "file").write_bytes(control if label == "control" else native)
                return subprocess.CompletedProcess([], 0, stdout=b"", stderr=b"")

            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                matrix = Matrix(root, root, root)
                matrix.execute = execute
                matrix.case(
                    "truncate-200-O",
                    [],
                    files={"file": b"stale"},
                    written={"file": b"ok"},
                    control_written={"file": b"okale"},
                )
                return matrix.rows[0]["path"]

        self.assertEqual(exercise(b"okale", b"ok"), "differential-file-delta")
        with self.assertRaisesRegex(AssertionError, "control: wrong file bytes"):
            exercise(b"ok", b"ok")
        with self.assertRaisesRegex(AssertionError, "native: wrong file bytes"):
            exercise(b"okale", b"okale")


class Evidence(unittest.TestCase):
    def test_published_tables_match_raw_abba_and_package_rows(self):
        public = Path(__file__).resolve().parents[2] / "docs/reviews/native-uclient"
        self.assertEqual(render(public), (public / "MEASUREMENTS.md").read_text())

    def test_published_ack_sensitivity_is_a_complete_holdout(self):
        public = Path(__file__).resolve().parents[2] / "docs/reviews/native-uclient"
        data = json.loads((public / "edge-holdout.json").read_text())
        self.assertEqual(data.pop("pre_decision_tree"), "93a22d8d906c5866717c535b15d7ab0a1cbd6fb1")
        self.assertEqual(
            set(data),
            {
                "tls1.2 bytes=262144",
                "tls1.2 bytes=2097152",
                "tls1.3 bytes=4194304",
                "tls1.3 bytes=8388608",
            },
        )
        tails = {"boundary_0": [], "boundary_4": []}
        for report in data.values():
            self.assertEqual(report["intervals_us"][-1], "drain_close")
            for alignment in ("standard", "aligned"):
                for output in ("null", "file"):
                    row = report["results"][f"{alignment} nodelay=0 sink={output}"]
                    self.assertEqual(set(row), set(tails))
                    for key, samples in row.items():
                        self.assertEqual(len(samples), 7)
                        tails[key].extend(t for _, _, t in samples)
        self.assertEqual(
            {key: (len(v), sum(t >= 35_000 for t in v)) for key, v in tails.items()},
            {"boundary_0": (112, 31), "boundary_4": (112, 1)},
        )


class Pairing(unittest.TestCase):
    def test_require_every_pair_and_nonzero_resolution(self):
        for before, after in [(100, 50), (100, 120)]:
            data = observations(before, after)
            summary = summarize(data, 0)
            self.assertTrue(summary["resolved"])
            self.assertEqual(summary["delta"], after - before)
            self.assertEqual(summary["pct"], after - before)
            data[-1] = [[100], [100], [100], [100]]
            self.assertFalse(summarize(data, 0)["resolved"])
        data = observations(100, 50)
        data[0][1] = [0]
        self.assertFalse(summarize(data, 0)["resolved"])
        self.assertEqual(summarize(data, 0)["zero_readings"], 1)

    def test_noisy_or_small_is_not_a_signal(self):
        self.assertFalse(summarize(observations(100, 90), 0)["resolved"])
        data = observations(100, 70)
        for row, order in zip(data, ORDER, strict=True):
            row[order.index("B")] = [60]
            row[order.rindex("B")] = [80]
        summary = summarize(data, 0)
        self.assertEqual(summary["pct"], -30)
        self.assertFalse(summary["resolved"])

    def test_partial_round_is_not_a_result(self):
        with self.assertRaises(ValueError):
            summarize(observations(100, 70)[:-1], 0)
