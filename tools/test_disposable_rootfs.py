# SPDX-License-Identifier: GPL-2.0-only
"""The caller may supply a link to a reference root shared by several tests."""
import os
from pathlib import Path
import stat
import tempfile
import unittest

from disposable_rootfs import copy_rootfs


class RootCopyTests(unittest.TestCase):
    def test_root_link_is_resolved_but_inner_links_and_fifos_survive(self):
        with tempfile.TemporaryDirectory() as work:
            base = Path(work)
            stock = base / "stock"
            stock.mkdir()
            (base / "rootfs").symlink_to("stock")
            os.mkfifo(stock / "events")
            (stock / "service").write_bytes(b"C")
            (stock / "link").symlink_to("service")
            root = base / "copy"
            copy_rootfs(base / "rootfs", root)
            self.assertFalse(root.is_symlink())
            self.assertTrue(stat.S_ISFIFO((root / "events").stat().st_mode))
            self.assertTrue((root / "link").is_symlink())
            (root / "service").write_bytes(b"candidate")
            self.assertEqual((stock / "service").read_bytes(), b"C")
            self.assertEqual((root / "link").read_bytes(), b"candidate")
            with self.assertRaises(FileExistsError):
                copy_rootfs(stock, root)
            broken = base / "broken"
            broken.symlink_to("missing")
            with self.assertRaises(FileExistsError):
                copy_rootfs(stock, broken)
