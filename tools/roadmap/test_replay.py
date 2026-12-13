"""Lightweight host controls for the configuration guard and evidence reduction."""
from fractions import Fraction
from pathlib import Path
import subprocess
import tempfile
import unittest

import summarize


ROOT = Path(__file__).resolve().parents[2]
DATA = ROOT / 'docs/reviews/roadmap-execution/data'
WANT = "'tx_queue_data2_aifs=4' 'tx_queue_data2_cwmin=31' 'tx_queue_data2_cwmax=255'"


class P1l(unittest.TestCase):
    def current(self, shown, *, action='', aifs='4'):
        text = (ROOT / 'packaging/image/mt7981b/owrt-s4.init').read_text()
        # Isolate only the read-only predicate, with no executable on PATH.
        guard = text[text.index('p1l_tail_current() {'):text.index('sync_config_files() {')]
        stub = """
uci() {
    case "$*" in
        '-q show wireless.radio1.hostapd_options')
            printf 'wireless.radio1.hostapd_options=%s\\n' "$LIST"
            [ "$FAIL" != show ] ;;
        '-q changes wireless')
            if [ "$FAIL" = pending ]; then printf '%s\\n' unrelated; fi
            [ "$FAIL" != changes ] ;;
        *) exit 33 ;;
    esac
}
P1L_CWMIN=31
P1L_CWMAX=255
p1l_tail_quiet radio1
"""
        result = subprocess.run(['/bin/sh', '-c', guard + stub], capture_output=True,
                                env={'LIST': shown, 'FAIL': action, 'P1L_AIFS': aifs,
                                     'PATH': '/nonexistent'}, timeout=5)
        self.assertEqual((result.stdout, result.stderr), (b'', b''))
        self.assertIn(result.returncode, (0, 1))
        return result.returncode == 0

    def test_only_exact_managed_tail_is_a_hit(self):
        for prefix in ['', "'keep=on' ", "'some words=x' ", "'$(exit 77)' "]:
            self.assertTrue(self.current(prefix + WANT))
        for value in (WANT.replace("' '", " "), WANT + " 'keep=on'", "'tx_queue_data2_other=1' " + WANT,
                      WANT + ' ' + WANT, "'*' " + WANT, "'?' " + WANT, "'[ab]' " + WANT,
                      ' '.join(reversed(WANT.split())), WANT.replace('31', '32')):
            self.assertFalse(self.current(value), value)

    def test_failures_and_pending_edits_fall_back(self):
        for action in ['show', 'changes', 'pending']:
            self.assertFalse(self.current(WANT, action=action))
        self.assertFalse(self.current(WANT.replace('aifs=4', 'aifs=*'), aifs='*'))

    def test_skip_requires_an_exact_match_after_burst(self):
        text = (ROOT / 'packaging/image/mt7981b/owrt-s4.init').read_text()
        sync = text[text.index('strip_txq_hostapd_opts() {'):text.index('find_active_5g_conf() {')]
        # One shared working directory lets the read subprocess see the marker
        # only after the writer returns. No real CLI, config or service.
        stub = r"""
find_5g_radio() { printf 'radio1\n'; }
cat() { printf 'mt7915e wed_enable=1\n'; }
uci() {
    printf '%s\n' "$*" >> calls
    case "$*" in
        '-q get firewall.'*) printf '1\n' ;;
        '-q show wireless.radio1.hostapd_options')
            if [ -e burst ]; then
                [ "$SCENARIO" != error ] || return 1
                [ "$SCENARIO" != drift ] || { printf "%s\n" "opts='extra=1'"; return; }
            fi
            printf 'opts=%s\n' "$LIST" ;;
        'set wireless.radio1.tx_queue_data2_burst=0') : >burst ;;
        '-q get wireless.radio1.hostapd_options') printf 'extra=1\n' ;;
        '-q changes wireless'|'commit firewall'|'commit wireless'|'add_list wireless.radio1.hostapd_options='*) ;;
        *) exit 44 ;;
    esac
}
P1L_AIFS=4 P1L_CWMIN=31 P1L_CWMAX=255 P1L_BURST=0
MOD_FILE=module ENABLED=1 EDCA_MODE=p1l
sync_config_files
"""
        for case in ('stable', 'drift', 'error'):
            with self.subTest(case=case), tempfile.TemporaryDirectory() as d:
                subprocess.run(['/bin/sh', '-c', sync + stub], cwd=d, check=True, timeout=5,
                               env={'PATH': '/nonexistent', 'SCENARIO': case, 'LIST': WANT})
                calls = (Path(d) / 'calls').read_text().splitlines()
                self.assertEqual(calls.count('commit firewall'), 1)
                self.assertEqual(calls.count('commit wireless'), 1)
                burst = calls.index('set wireless.radio1.tx_queue_data2_burst=0')
                tail = ['-q show wireless.radio1.hostapd_options']
                if case != 'stable':
                    tail.append('-q get wireless.radio1.hostapd_options')
                    tail.extend('add_list wireless.radio1.hostapd_options=' + opt.strip("'")
                                for opt in WANT.split())
                self.assertEqual(calls[burst + 1:], [*tail, 'commit wireless'])


class Blocks(unittest.TestCase):
    def test_no_rounding_or_majority_vote_at_floor(self):
        x = Fraction('0.40') - Fraction('0.10')
        y = Fraction('0.50') - Fraction('0.20')
        for sign, label in [(1, 'lower'), (-1, 'higher')]:
            self.assertEqual(summarize.verdict([sign*x, sign*2*x], [-y]), 'unresolved')
            self.assertEqual(summarize.verdict([sign*2*x, sign*3*x], [-y]), label)

    def test_rebuild_summary_and_reject_bad_blocks(self):
        import csv
        for folder in [DATA, DATA / 'repeat']:
            with (folder / 'summary.csv').open() as f:
                expected = list(csv.reader(f))
            actual = [list(map(str, row)) for row in summarize.summarize(folder)]
            self.assertEqual([summarize.HEADER, *actual], expected)
        rows = (DATA / 'routes.csv').read_text().splitlines(keepends=True)
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            for name in ['allocation.csv', 'resolver.csv']:
                (root / name).write_bytes((DATA / name).read_bytes())
            for bad in (rows[:-1], [*rows, rows[1]], [rows[0], rows[1].replace('ABBA', 'BAAB'), *rows[2:]]):
                (root / 'routes.csv').write_text(''.join(bad))
                with self.assertRaises(ValueError):
                    summarize.load(root)
