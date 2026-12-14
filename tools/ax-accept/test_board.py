"""Offline checks. No SSH, router or real health file is used."""
import io
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import board


class Admission(unittest.TestCase):
    def snap(self, available, temperature=58120, phase='pre', tool='uhttpd'):
        # Exercise the actual shell up to the end of snap, with synthetic inputs.
        script = board.command('probe', tool + '-N', '', '', 1800)
        head = script.split('test "$(df -k')[0] if phase == 'pre' else script.split('for i in')[0]
        if phase != 'pre':
            head += next(line for line in script.splitlines() if line.startswith('snap ' + phase))
        with tempfile.TemporaryDirectory() as tmp:
            mem, temp = Path(tmp, 'mem'), Path(tmp, 'temp')
            mem.write_text(f'MemAvailable: {available} kB\nCached: 32000 kB\n')
            temp.write_text(str(temperature))
            head = head.replace('/proc/meminfo', str(mem)).replace('/sys/class/thermal/thermal_zone0/temp', str(temp))
            head = head.replace('/proc/buddyinfo', '/dev/null').replace('sleep 1', ':')
            return subprocess.run(['sh', '-c', head], capture_output=True, text=True)

    def test_short_http(self):
        for observed in (76464, 77372, 78460):
            r = self.snap(observed)
            self.assertEqual(r.returncode, 0, r)
            self.assertEqual(r.stdout.count('pre '), 3)
        self.assertEqual(self.snap(73620).returncode, 90)
        self.assertEqual(self.snap(73621).returncode, 0)
        self.assertEqual(self.snap(71820, phase='transfer').returncode, 90)
        self.assertEqual(self.snap(71821, phase='transfer').returncode, 0)
        self.assertEqual(self.snap(75776, tool='combo').returncode, 90)
        self.assertEqual(self.snap(75777, tool='combo').returncode, 0)

    def test_runtime_limits(self):
        for phase in ('done', 'clean'):
            r = self.snap(71680, phase=phase)
            self.assertEqual(r.returncode, 0)
            self.assertIn('warning memory', r.stdout)
            self.assertEqual(self.snap(65536, phase=phase).returncode, 90)
        for value in ('', -1, 60000):
            self.assertNotEqual(self.snap(80924, value).returncode, 0)
        self.assertNotEqual(self.snap('').returncode, 0)

    def test_identity_and_package(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ('watch64', 'combo64', 'ubusd', 'rpcd', 'uhttpd'):
                (root / name).write_bytes(name.encode())
            with self.assertRaises(ValueError):
                board.package(root, 'combo-N')
            with patch.object(board, 'GUARD', board.sha(b'watch64')), \
                 patch.object(board, 'CLIENT', board.sha(b'combo64')), \
                 patch.dict(board.SERVICES, N=(board.sha(b'ubusd'), board.sha(b'rpcd'))), \
                 patch.dict(board.HTTP, N=board.sha(b'uhttpd')):
                data, _, _, _ = board.package(root, 'combo-N')
                with tarfile.open(fileobj=io.BytesIO(data)) as archive:
                    self.assertCountEqual(archive.getnames(), ('cases.sh','lab.sh','watch','combo','ubusd','rpcd','uhttpd'))
                (root / 'rpcd').write_bytes(b'wrong')
                with self.assertRaises(ValueError):
                    board.package(root, 'combo-N')

    def test_health(self):
        with tempfile.TemporaryDirectory() as tmp:
            health = Path(tmp, 'health.csv')
            valid = 'kind,ok\nlan,1\ndns,1\nluci,1\nv4,1\nv6,1\n'
            for invalid in ('kind,ok\n', 'kind,ok\nlan,1\n', valid + 'lan,0\n'):
                health.write_text(invalid)
                with self.assertRaises(ValueError):
                    board.check_health(health)
            health.write_text(valid)
            board.check_health(health)
            with patch('time.time', return_value=health.stat().st_mtime + 16):
                with self.assertRaises(ValueError):
                    board.check_health(health)


if __name__ == '__main__':
    unittest.main()
