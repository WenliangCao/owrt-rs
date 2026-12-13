"""Offline shell regressions: syntax discovery and lossless evidence compaction.

Only power_archive.sh is executed. It accepts an explicit fixture directory;
its global sync is replaced with a no-op. No rootfs, privileges, network or Rust.
"""

import gzip
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


TOOLS = Path(__file__).resolve().parent
NAMES = ("snapshots.log", "netlink.hex", "wan.pcap", "events.log")
PAYLOAD = b"retained evidence\x00\x01\xff\n" * 20


class ScratchTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="host-scripts-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.env = {"PATH": f"{self.bin}:{os.defpath}", "LC_ALL": "C",
                    "TMPDIR": str(self.root)}
        for name in ("ssh", "scp", "curl", "wget", "cargo", "sudo", "reboot", "mount"):
            self.stub(name, 'echo "forbidden command: $0" >&2; exit 99\n')

    def stub(self, name, body):
        path = self.bin / name
        path.write_text("#!/bin/sh\n" + body)
        path.chmod(0o755)
        return path

    def run_script(self, argv):
        return subprocess.run(argv, cwd=self.root, env=self.env, text=True,
                              capture_output=True, timeout=15)


class ShellSyntax(ScratchTest):
    def setUp(self):
        super().setUp()
        (self.root / "tools/deep directory/child").mkdir(parents=True)
        (self.root / "packaging/image/nested").mkdir(parents=True)

    def source(self, relative, text):
        path = self.root / relative
        path.write_text(text)
        return path

    def check(self):
        return self.run_script([sys.executable, "-B", TOOLS / "check_host_scripts.py", self.root])

    def test_nested_sources_and_shebang_dialects(self):
        # Bodies and rc.common arguments must never execute; executable bits
        # are deliberately absent. Extensionless init/hotplug files count.
        self.source("tools/deep directory/child/plain.sh", "echo broken > should-not-exist\n")
        self.source("tools/deep directory/child/bash.sh", "#!/bin/bash\ncat <<< hello\n")
        self.source("packaging/image/nested/hook", "#!/bin/sh /etc/rc.common\nexit 91\n")
        self.source("packaging/image/nested/env-bash", "#!/usr/bin/env -S bash\ncat <(echo ok)\n")
        self.source("packaging/image/nested/not-shell", "#!/usr/bin/python3\nthis is not shell (\n")
        self.source("tools/notes.txt", "these notes are not shell (\n")
        marker = self.root / "startup-ran"
        startup = self.source("startup", f"echo bad > '{marker}'\n")
        self.env.update(BASH_ENV=str(startup), ENV=str(startup))
        result = self.check()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("(4 files)", result.stdout)
        self.assertFalse((self.root / "should-not-exist").exists())
        self.assertFalse(marker.exists())

    def test_rejects_nested_syntax_errors(self):
        for relative, body in (
            ("tools/deep directory/child/bad.sh", "#!/bin/sh\nif then\n"),
            ("packaging/image/nested/hook", "#!/bin/sh /etc/rc.common\nif then\n"),
            ("tools/deep directory/child/bash.sh", "#!/usr/bin/env bash\nif then\n"),
        ):
            with self.subTest(path=relative):
                path = self.source(relative, body)
                result = self.check()
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(relative, result.stderr)
                path.unlink()

    def test_missing_source_tree_fails(self):
        (self.root / "packaging/image/nested").rmdir()
        (self.root / "packaging/image").rmdir()
        (self.root / "packaging").rmdir()
        result = self.check()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing source directory", result.stderr)


class PowerArchive(ScratchTest):
    def setUp(self):
        super().setUp()
        # Host behavior test only: avoid flushing the oracle host's filesystems.
        self.stub("sync", "exit 0\n")
        self.base = self.root / "evidence with spaces"
        self.current = self.base / "boots/current"
        self.old = self.base / "boots/old"
        self.current.mkdir(parents=True)
        self.old.mkdir()
        for name in NAMES:
            (self.current / name).write_bytes(PAYLOAD)
            (self.old / name).write_bytes(PAYLOAD)

    def archive(self):
        return self.run_script(["sh", TOOLS / "power_archive.sh", self.base, "current"])

    def assert_current(self):
        self.assertEqual(sorted(p.name for p in self.current.iterdir()), sorted(NAMES))
        for name in NAMES:
            self.assertEqual((self.current / name).read_bytes(), PAYLOAD)

    def test_round_trip_current_boot_and_repeat(self):
        for _ in range(2):
            result = self.archive()
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assert_current()
            for name in NAMES:
                self.assertFalse((self.old / name).exists())
                self.assertEqual(gzip.decompress((self.old / f"{name}.gz").read_bytes()), PAYLOAD)
        manifest = (self.old / "compressed.sha256").read_text().splitlines()
        self.assertEqual(len(manifest), len(NAMES))

    def test_interrupted_partial_and_completed_copy_resume(self):
        (self.old / "wan.pcap.gz.partial").write_bytes(b"interrupted")
        (self.old / "events.log.gz").write_bytes(gzip.compress(PAYLOAD))
        result = self.archive()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_current()
        self.assertFalse((self.old / "wan.pcap.gz.partial").exists())
        for name in NAMES:
            self.assertFalse((self.old / name).exists())
            self.assertEqual(gzip.decompress((self.old / f"{name}.gz").read_bytes()), PAYLOAD)

    def test_corrupt_or_mismatched_copy_preserves_source(self):
        for packed in (b"not gzip", gzip.compress(b"different valid payload")):
            with self.subTest(packed=packed):
                (self.old / "snapshots.log.gz").write_bytes(packed)
                result = self.archive()
                self.assertNotEqual(result.returncode, 0)
                for name in NAMES:
                    self.assertEqual((self.old / name).read_bytes(), PAYLOAD)
                self.assert_current()

    def test_compressor_failure_preserves_source(self):
        self.stub("gzip", "printf partial; exit 23\n")
        result = self.archive()
        self.assertNotEqual(result.returncode, 0)
        for name in NAMES:
            self.assertEqual((self.old / name).read_bytes(), PAYLOAD)
            self.assertFalse((self.old / f"{name}.gz").exists())
        self.assert_current()

    def test_symlink_boot_and_source_are_skipped(self):
        outside = self.root / "outside"
        outside.mkdir()
        (outside / "events.log").write_bytes(PAYLOAD)
        (self.base / "boots/linked").symlink_to(outside, target_is_directory=True)
        (self.old / "events.log").unlink()
        (self.old / "events.log").symlink_to(outside / "events.log")
        result = self.archive()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(list(outside.iterdir()), [outside / "events.log"])
        self.assertEqual((outside / "events.log").read_bytes(), PAYLOAD)
        self.assertTrue((self.old / "events.log").is_symlink())
        self.assert_current()

    def test_no_boots_is_a_noop(self):
        self.base = self.root / "absent"
        result = self.archive()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(self.base.exists())


if __name__ == "__main__":
    unittest.main()
