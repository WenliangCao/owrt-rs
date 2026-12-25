"""Cheap guard for changes that would invalidate the opt-in mutation runs."""
from pathlib import Path
import unittest

import mutate


class MutationSites(unittest.TestCase):
    def test_current_edits_still_apply_once(self):
        root = Path(__file__).resolve().parents[2]
        for crate, module, label, before, after, _ in mutate.cases(False) + mutate.boundary_cases():
            with self.subTest(label=label):
                path = mutate.location(root, crate) / "src" / module
                self.assertEqual(path.read_text().count(before), 1, path)
                self.assertNotEqual(before, after)
