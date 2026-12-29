#!/usr/bin/env python3
"""Regression tests for the HomeLab migration inventory checks."""
from __future__ import annotations

from pathlib import Path
import unittest

from inventory import is_production_source, route_literals


class ProductionSourceTests(unittest.TestCase):
    def test_test_only_file_names_are_excluded(self) -> None:
        for path in (
            Path("navigation_tests.rs"),
            Path("system/interfaces/tests.rs"),
            Path("services/tests.rs"),
        ):
            with self.subTest(path=path):
                self.assertFalse(is_production_source(path))

    def test_menu_prefix_excludes_only_the_trailing_slash(self) -> None:
        source = '"admin/system/admin/" "admin/system/admin" "admin/system/admin/new_add-on"'
        self.assertEqual(route_literals(source), {"admin/system/admin", "admin/system/admin/new_add-on"})

    def test_production_files_are_included(self) -> None:
        for path in (
            Path("navigation.rs"),
            Path("overview/dashboard.rs"),
            Path("system/interfaces/render.rs"),
        ):
            with self.subTest(path=path):
                self.assertTrue(is_production_source(path))


if __name__ == "__main__":
    unittest.main(verbosity=2)
