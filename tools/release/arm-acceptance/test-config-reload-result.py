#!/usr/bin/env python3
"""Exercise the acceptance parser on normal and contradictory test receipts."""
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

PARSER = Path(__file__).with_name('config-reload-result.py').resolve()
OK = 'initial=1 baseline_rc=0 notify_rc=0 auto=1 same_value=na explicit=na restored=1'
MANUAL = OK.replace('auto=1 same_value=na explicit=na', 'auto=0 same_value=0 explicit=1')


def accepted(records):
    with tempfile.TemporaryDirectory() as work:
        for label, rows in records.items():
            Path(work, label+'-matched.log').write_text(''.join(
                'OWRT-QUAL-CONFIG '+row+'\n' for row in rows))
        result = subprocess.run([sys.executable, PARSER, *records], cwd=work,
                                capture_output=True, text=True)
        return result.returncode == 0


class OrdinaryConfig(unittest.TestCase):
    def test_candidate_cannot_be_qualified_by_manual_or_unhealthy_controls(self):
        for bad in (MANUAL, OK.replace('initial=1','initial=0'),
                    OK.replace('baseline_rc=0','baseline_rc=1'),
                    OK.replace('notify_rc=0','notify_rc=1'),
                    OK.replace('restored=1','restored=0'),
                    OK.replace('explicit=na','explicit=1')):
            with self.subTest(bad=bad):
                self.assertFalse(accepted({'candidate':[bad], 'stock-25.12.7':[MANUAL]}))

    def test_previous_controls_keep_their_diagnostics(self):
        self.assertTrue(accepted({'stock-25.12.7':[MANUAL], 'candidate':[OK,OK]}))
        self.assertFalse(accepted({'candidate':[MANUAL,OK]}))
        self.assertFalse(accepted({'candidate':[]}))


if __name__ == '__main__':
    unittest.main()
