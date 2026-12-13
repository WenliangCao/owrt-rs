#!/usr/bin/env python3
"""Compare dynamic AArch64 instruction counts, NOT cycles or elapsed time.

Only runs the offline workload harnesses. Stream '-one-insn-per-tb' traces
through a pipe and count within their existing process-clock brackets.
"""
import csv
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile

from verify import SCENARIOS, TEST, build, check, load, oracle

# Two CLOCK_PROCESS_CPUTIME_ID syscalls around exactly nine instructions
# (including the second SVC). AArch64 Linux syscall ABI, no libc startup.
CONTROL = b"""
.global _start
_start:
    sub sp, sp, #16
    mov x8, #113
    mov x0, #2
    mov x1, sp
    svc #0
    mov x3, #3
1:  subs x3, x3, #1
    b.ne 1b
    mov x0, #2
    svc #0
    mov x8, #93
    mov x0, #0
    svc #0
"""
COUNTS = [6, 30, 54]


def trace(cmd, **env):
    qemu = os.environ['CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER']
    markers = count = 0
    threads = set()
    with tempfile.TemporaryFile() as output:
        with sp.Popen([qemu, '-one-insn-per-tb', '-d', 'exec,nochain,strace', *cmd],
                      stdout=output, stderr=sp.PIPE, env=dict(os.environ, **env)) as proc:
            for log in proc.stderr:
                if b' clock_gettime(CLOCK_PROCESS_CPUTIME_ID,' in log:
                    check(b') = 0 ' in log, log[:120])
                    markers += 1
                elif markers == 1 and log.startswith(b'Trace '):
                    count += 1
                    threads.add(log.split(b':', 1)[0])
            check(proc.wait() == 0, 'QEMU run failed')
        output.seek(0)
        data = output.read()
    check(markers == 2 and count and len(threads) == 1, 'missing, repeated or mixed markers')
    return count, data


def run(sources):
    check(os.environ.get('CARGO_BUILD_TARGET') == 'aarch64-unknown-linux-musl', 'missing SDK target')
    cc = os.environ['CC_aarch64_unknown_linux_musl']
    with tempfile.TemporaryDirectory(prefix='guest-') as tmp:
        base = Path(tmp)
        load(sources.resolve(), base)
        gate = base / 'gate'
        sp.run([cc, '-nostdlib', '-static', '-x', 'assembler', '-', '-o', gate],
               input=CONTROL, check=True)
        check(trace([gate])[0] == 9, 'wrong AArch64 loop calibration')
        c, rust, result = oracle(base, cc, 's'), build(True), base / 'out'
        out = csv.writer(sys.stdout, lineterminator='\n')
        out.writerow(['scenario', 'build', *[f'n{n}' for n in COUNTS], 'delta_24'])
        for i, label in enumerate(SCENARIOS):
            c_rows, r_rows = [], []
            for n in COUNTS:
                left, meta = trace([c, str(i), str(n)])
                result.unlink(missing_ok=True)
                right, _ = trace([rust, '--ignored', '--exact', TEST, '--test-threads', '1'],
                                 ODHCP6C_CASES=f'bench:{i}:{n}', ODHCP6C_RESULT=str(result))
                checksum = [0, n, 129*n, n//6, n, n//6][i]
                for data in [meta, result.read_bytes()]:
                    check(list(map(int, data.split()))[:3] == [i, n, checksum], 'wrong workload')
                c_rows.append(left)
                r_rows.append(right)
            for name, rows in [('Os', c_rows), ('Rust', r_rows)]:
                delta = rows[1] - rows[0]
                check(delta > 0 and rows[2] - rows[1] == delta, f'unstable {name} {label}: {rows}')
                out.writerow([label, name, *rows, delta])
                sys.stdout.flush()


if __name__ == '__main__':
    run(Path(sys.argv[1]))
