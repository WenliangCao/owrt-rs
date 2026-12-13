#!/usr/bin/env python3
"""Measure warmed allocation deltas separately from CPU timing.

Both process runs have the same setup, teardown and fixed-width count. Linker
wrappers scope counters between two explicit marker allocations. Verify their
sensitivity with a one-allocation-per-turn control on both implementations.
"""
import json
import os
from pathlib import Path
import subprocess as sp
import tempfile
import sys

import verify as v


def instrument(directory):
    cc = os.environ.get('CC', 'cc')
    obj = directory / 'alloc.o'
    v.run([cc, '-O2', '-std=c11', '-c', v.HERE / 'allocations.c', '-o', obj])
    args = [str(obj)] + ['-Wl,--wrap='+name for name in
                         ['malloc', 'calloc', 'realloc', 'posix_memalign', 'free']]
    c = v.oracle(directory, cc, 's', args)
    command = ['sh', 'tools/cargo.sh', 'rustc', '--release', '--tests', '--locked',
               '--manifest-path', v.MANIFEST, '--message-format=json-render-diagnostics',
               '--', *['-Clink-arg='+a for a in args]]
    rust, = [a['executable'] for a in map(json.loads, v.run(command).splitlines())
             if a.get('executable') and a['target']['name'] == 'odhcp6c-rs']
    return {'C-Os': c, 'Rust': rust}


def measure(directory, name, exe, scenario, count):
    if name == 'Rust':
        args = [exe, '--ignored', '--exact', v.TEST, '--test-threads', '1']
        out = directory / 'out'
        out.unlink(missing_ok=True)
        env = dict(os.environ, ODHCP6C_CASES=f'bench:{scenario}:{count}', ODHCP6C_RESULT=str(out))
    else:
        args = [exe, str(scenario), str(count)]
        env = os.environ
    result = sp.run(args, env=dict(env, ODHCP6C_ALLOCATIONS="1"), check=True, capture_output=True)
    data = out.read_bytes() if name == 'Rust' else result.stdout
    i, n, checksum, _ = map(int, data.split())
    v.check((i, n) == (scenario, count), 'unexpected test output')
    counters, = [line.split()[1:] for line in result.stderr.splitlines() if line.startswith(b'allocations ')]
    return checksum, tuple(map(int, counters))


def main():
    v.check(not os.environ.get('CARGO_BUILD_TARGET'), 'native Linux build only')
    with tempfile.TemporaryDirectory() as tmp:
        directory = Path(tmp)
        v.load(Path(sys.argv[1]).resolve(), directory)
        programs = instrument(directory)
        print('scenario,build,delta_iterations,requests,request_bytes,free_calls')
        for scenario, label in [(9, 'positive_control'), *enumerate(v.SCENARIOS)]:
            reference = None
            for name, exe in programs.items():
                observations = [measure(directory, name, exe, scenario, n) for n in [5000, 9000]]
                sums = [x[0] for x in observations]
                if reference is None:
                    reference = sums
                v.check(reference == sums, f'{label} checksum mismatch')
                delta = tuple(b-a for a, b in zip(observations[0][1], observations[1][1]))
                print(label, name, 4000, *delta, sep=',')
                if scenario == 9:
                    v.check(delta == (4000, 64000, 4000), f'instrumentation control failed: {delta}')


if __name__ == '__main__':
    main()
