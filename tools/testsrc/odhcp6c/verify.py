#!/usr/bin/env python3
"""Offline C/Rust conformance and batched process CPU measurements.

No network, interfaces, timers, hook execution, ubus peers or device required.
The C probes must only process these generated, well-formed examples.
"""
import argparse
import csv
import difflib
import hashlib
import json
import os
from pathlib import Path
import statistics
import subprocess as sp
import tempfile

import cases

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
MANIFEST = REPO / 'components/odhcp6c/Cargo.toml'
SOURCES = {
    'ubus-2026.06.28~24864e78.tar.zst': '33072c12e6d9a1fd59e3774f029575df61393b5a465486726609ff59314b8a84',
    'odhcp6c-2026.06.27~10a52220.tar.zst': '2194569b6899febaa70070e19b9849737952e2f96edf02d3bd504c6e76160ce4',
    'libubox-2026.06.19~7dd12784.tar.zst': '82f1a83069c0636722fc1c57d567a21f8b14d14904c8bf10059d2a467edd2a10',
}
TEST = 'client::oracle::offline_reference'
SCENARIOS = ['redundant', 'accepted', 'solicit', 'interval10', 'preference60', 'dns10']
TRIALS = 5
N = 500000


def digest(data):
    return hashlib.sha256(data).hexdigest()


def check(ok, detail):
    if not ok:
        raise SystemExit(detail)


def run(command, **kw):
    return sp.run(command, cwd=REPO, check=True, stdout=sp.PIPE, **kw).stdout


def load(root, directory):
    for name, sha in SOURCES.items():
        path = root / name
        check(digest(path.read_bytes()) == sha, f'Unexpected source: {name}')
        out = directory / name.split('-')[0]
        out.mkdir()
        run(['tar', '--zstd', '-xf', path, '-C', out, '--strip-components=1'])


def oracle(directory, cc, opt, extra=()):
    exe = directory / f'c-{opt}'
    source = directory / 'odhcp6c/src'
    run([cc, '-std=gnu11', '-D_GNU_SOURCE', '-O' + opt, '-ffunction-sections',
         '-fdata-sections', '-I', source, '-I', directory, '-I', directory / 'ubus',
         *[HERE / (name + '.c') for name in ['oracle', 'dhcp', 'router', 'hook', 'state']],
         directory / 'libubox/blob.c', directory / 'libubox/blobmsg.c',
         source / 'config.c', directory / 'libubox/md5.c',
         '-Wl,--gc-sections', *extra, '-lresolv', '-o', exe])
    return exe


def build(test):
    command = ['sh', 'tools/cargo.sh', 'test' if test else 'build', '--locked',
               '--release', '--manifest-path', MANIFEST, '--message-format=json-render-diagnostics']
    if test:
        command.append('--no-run')
    exe, = [a['executable'] for a in map(json.loads, run(command).splitlines())
            if a.get('executable') and a['target']['name'] == 'odhcp6c-rs']
    return Path(exe)


def rust(directory, command, source):
    out = directory / 'rust.out'
    out.unlink(missing_ok=True)
    env = dict(os.environ, ODHCP6C_CASES=str(source), ODHCP6C_RESULT=str(out))
    run([*command, '--ignored', '--exact', TEST, '--test-threads', '1'], env=env)
    return out.read_bytes()


def matching(a, b):
    if a != b:
        diff = difflib.unified_diff(a.decode().splitlines(), b.decode().splitlines(),
                                    fromfile='upstream', tofile='native', n=2)
        raise ValueError('\n'.join(line[:320] for line in list(diff)[:16]))


def reference_state(trace):
    """Apply exactly one documented RFC 7598 §4.3 departure to each MAP-T blob.

    Upstream ubus.c never fills the DMR after zeroing the address. Pin the
    original value, all padding, container framing, expected prefix, and
    number of conversions. All other bytes (including script MAPT) must match.
    """
    wrong = bytes.fromhex('8300000f0003646d720000003a3a0000')
    right = bytes.fromhex('830000160003646d7200000036343a666639623a3a000000')
    output = []
    changes = 0
    count = 0
    for line in trace.splitlines(keepends=True):
        if line.startswith(b'B '):
            count += 1
            blob = bytearray.fromhex(line[2:].decode())
            sequence = blob.find(b'\x00\x04MAPT\x00\x00')
            if sequence > 0:
                field = blob.index(wrong)
                offset = sequence-4
                for pos, kind in [(offset, 0x81), (offset+12, 0x82)]:
                    check(blob[pos] == kind, 'MAP-T framing changed')
                    size = int.from_bytes(blob[pos+1:pos+4], 'big')
                    check(pos < field < pos+size, 'DMR outside MAP-T')
                    blob[pos+1:pos+4] = (size + len(right) - len(wrong)).to_bytes(3, 'big')
                blob[field:field+len(wrong)] = right
                line = b'B ' + blob.hex().encode() + b'\n'
                changes += 1
        output.append(line)
    check(count == 259 and changes == 3, 'unexpected blob count or MAP-T changes')
    print(f'ubus: blobs={count} RFC7598 corrections={changes} upstream_sha256={digest(trace)}')
    return b''.join(output)


def differential(directory, c, r):
    def execute(rows):
        data = ('\n'.join(rows) + '\n').encode()
        source = directory / 'rows'
        source.write_bytes(data)
        return run(c, input=data), rust(directory, r, source)

    check(run([*c, 'overlap']) == b'2 1 bound\n', 'original delayed hook scheduling changed')
    print('upstream overlap: fork attempts=2 cancellations=1 resumed action=bound')
    equivalent = cases.cases()
    rows = [row for trace in equivalent.values() for row in trace]
    original, candidate = execute(rows)
    original = reference_state(original)
    matching(original, candidate)
    check(original.count(b'\nE ') == 259 and b'P 01' in original, 'empty/incomplete probe')
    for before, after in [(b'RA_ROUTES=', b'RA_ROUTE='), (b'P 01', b'P 11'),
                          (b'PREFIXES=', b'EXCLUDED=')]:
        try:
            matching(original, candidate.replace(before, after, 1))
        except ValueError:
            continue
        raise SystemExit('missed negative control ' + str(before))
    print(f'common: traces={len(equivalent)} rows={len(rows)} lines={len(original.splitlines())} '
          f'bytes={len(original)} sha256={digest(original)} negative_controls=3')

    traces = cases.transitions()
    previous, actual = execute(row for group in traces for row in group)
    check(len(traces) == 244 and digest(previous) ==
          '8a8d76df06a488c32fadef458d1819b54160f22c5c195654bcd430f4f5e1c7ea',
          'renewal/RA projection changed')
    matching(previous, actual)
    print(f'transitions: traces={len(traces)} bytes={len(actual)} sha256={digest(actual)}')

    withdrawn, projection = execute(cases.final_withdrawal())
    check(digest(withdrawn) == '6bcb612a22c4d04db8c2ba301736bd23638aa4fc019cf0a6357448d9ba3e1cd3',
          'last-withdrawal C projection changed')
    check(b'wan6 updated\nADDRESSES=\n' in withdrawn and
          b'PREFIXES=2001:db8:3400::/56,0,0,225,360,excluded=2001:db8:3400:ab::/64' in withdrawn,
          'missing last withdrawal')
    matching(withdrawn, projection)
    print(f'last withdrawal: bytes={len(withdrawn)} sha256={digest(withdrawn)}')

    def last(output):
        fields = output.decode().strip().split('\n')
        changed = [s for s in fields if s.startswith('R ')]
        routes = [s for s in fields if s.startswith('RA_ROUTES=')]
        check(len(changed) == len(routes) == 2, 'missing default route sample')
        return changed[-1], routes[-1].split('=', 1)[1]

    route = '::/0,fe80::1,'
    expected = {
        'short-life': (('R 0', route+'20,512'), ('R 1', route+'30,512')),
        'preference': (('R 0', route+'1790,512'), ('R 1', route+'1800,384')),
        'flags': (('R 1', route+'1790,512 '+route+'1800,512'), ('R 1', route+'1800,512')),
        'rio-zero': (('R 1', route+'900,640'), ('R 0', route+'890,640')),
    }
    check(expected.keys() == cases.differences().keys(), 'unassigned intentional difference')
    for name, trace in cases.differences().items():
        result = tuple(map(last, execute(trace)))
        check(result == expected[name], f'{name}: unexpected results {result}')
        print(f'{name}: upstream/native {result}')
    # Same M/O, autonomous /64 and 1800s route. A 5400s resolver
    # intentionally behaves differently only when capped under holdoff.
    resolver = cases.nd(25, b'\0\0' + (5400).to_bytes(4, 'big') + cases.ip('2001:db8::53'))
    for hold, cap, dns, expected in [
        (60, 1, resolver, (1, 0)), (60, 0, resolver, (0, 0)),
        (60, 1, b'', (0, 0)), (0, 1, resolver, (1, 1)),
    ]:
        packet = cases.advert(192, 1800, cases.prefix(192, 5400, 5400) + dns)
        outputs = execute([f'Z {hold} {cap}', f'R 4 {packet}', f'R 5 {packet}'])
        for output, change in zip(outputs, expected, strict=True):
            flags = [row for row in output.splitlines() if row.startswith(b'R ')]
            check(flags == [b'R 1', f'R {change}'.encode()], f'double RA: {flags}')
            value = b'RA_DNS=' + (b'2001:db8::53' if dns else b'')
            check(output.splitlines().count(value) == 2, 'missing resolver projection')
        if expected[0] == expected[1]:
            matching(*outputs)
        print(f'double RA: hold={hold} cap={cap} dns={bool(dns)} C/native={expected}')
    return projection


def benchmark(directory, c, fast, r, path):
    with path.open('w', newline='') as stream:
        writer = csv.writer(stream, lineterminator='\n')
        writer.writerow(['scenario', 'block', 'position', 'build', 'iterations', 'checksum', 'cpu_ns'])
        for index, name in enumerate(SCENARIOS):
            batches = {impl: [] for impl in ['Os', 'O3', 'Rust']}
            checksum = None
            for block in range(TRIALS):
                order = list(batches)
                start = block % len(order)
                order = order[start:] + order[:start]
                for pos, impl in enumerate(order + order[::-1]):
                    if impl == 'Rust':
                        data = rust(directory, r, f'bench:{index}:{N}')
                    else:
                        data = run([*(c if impl == 'Os' else fast), str(index), str(N)])
                    i, n, observed, elapsed = map(int, data.split())
                    check((i, n) == (index, N) and elapsed > 0, 'clock or iteration mismatch')
                    if checksum is None:
                        checksum = observed
                    check(observed == checksum, 'different work across variants')
                    batches[impl].append(elapsed/n)
                    writer.writerow([name, block, pos, impl, n, observed, elapsed])
            for impl, ns in batches.items():
                aa = [abs(a/b - 1) for a, b in zip(ns[::2], ns[1::2])]
                print(f'{name} {impl}: median_ns={statistics.median(ns):.2f} '
                      f'same_build_median_relative_delta={statistics.median(aa):.1%}')


def help_abi(prefix, root):
    def usage(command, env):
        result = sp.run([*command, '-h'], capture_output=True, env=env)
        check(result.returncode == 1 and not result.stdout, 'unexpected help exit status/channel')
        return result.stderr

    output = usage([*prefix, build(False)], os.environ)
    check(digest(output) == 'aca36826b68b1360f84e8d4feb1efe4d7f5a8ebed1fd93a6e5bce4ff99af3990',
          'published usage text changed')
    if root is not None:
        exe = root / 'usr/sbin/odhcp6c'
        check(digest(exe.read_bytes()) == 'efab1718a2b4038d1e2d9b150bec9c8ebc9df29d4af423e956a24530e06893f2',
              'expected AX3000T v0.4.1 odhcp6c')
        matching(usage([*prefix, '-L', root, '-E', f'LD_LIBRARY_PATH={root}/lib:{root}/usr/lib',
                        exe], os.environ), output)
    print(f'CLI: {len(output)} stderr bytes exit=1 sha256={digest(output)}')


def carrier_fixture(directory, cc, prefix, rust_test):
    exe = directory / 'carrier'
    source = directory / 'odhcp6c/src'
    run([cc, '-std=gnu11', '-D_GNU_SOURCE', '-Os', '-ffunction-sections',
         '-fdata-sections', '-I', source, '-I', directory, '-I', directory / 'ubus',
         HERE / 'carrier.c', source / 'config.c', '-Wl,--gc-sections', '-lresolv', '-o', exe])
    report = run([*prefix, exe])
    check(report == b'cycles=20 coalesced=10 draws=1 address_counts=1,1,1,0,1,0\n', 'carrier oracle changed')
    case = 'runtime::tests::carrier_cycles_retain_the_slaac_identity'
    check(b'1 passed' in run([*rust_test, '--exact', case]), 'missing Rust carrier test')
    print('carrier: ' + report.decode().strip())


def argument_fixture(directory, cc, prefix):
    exe = directory / 'cli'
    source = directory / 'odhcp6c/src'
    run([cc, '-std=gnu11', '-D_GNU_SOURCE', '-Os', '-ffunction-sections',
           '-fdata-sections', '-I', source, '-I', directory, '-I', directory / 'ubus',
           HERE / 'cli.c', HERE / 'dhcp.c',
           source / 'script.c', source / 'config.c', directory / 'libubox/md5.c',
           '-Wl,--gc-sections', '-lresolv', '-o', exe])
    records = []
    for flags in cases.CLI_FLAGS:
        argv = ['-s', '/lib/netifd/dhcpv6.script', *flags.split(), 'wan6']
        result = sp.run([*prefix, exe, *argv], capture_output=True, timeout=30)
        check(result.returncode == 0, f'{flags}: {result.stderr[:200]!r}')
        row = result.stdout.decode().rstrip('\n')
        check(row.count('\tP ') == 1, 'missing initial packet')
        records.append(' '.join(argv) + '\t' + row + '\n')
    output = ''.join(records).encode()
    matching((MANIFEST.parent / 'fixtures/cli.tsv').read_bytes(), output)
    print(f'upstream CLI: {len(cases.CLI_FLAGS)} argument vectors sha256={digest(output)}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('archives', type=Path)
    parser.add_argument('--target', action='store_true', help='use the Filogic SDK cross environment')
    parser.add_argument('--stock', type=Path, help='also run the AX3000T v0.4.1 -h under QEMU')
    parser.add_argument('--bench', type=Path, help='write host process CPU batches to this CSV')
    parser.add_argument('--withdrawal-output', type=Path,
                        help='export checked synthetic bound and last-withdrawal projections to a new file')
    args = parser.parse_args()
    if args.target:
        check(not args.bench, 'do not report emulator CPU as target performance')
        check(os.environ.get('CARGO_BUILD_TARGET') == 'aarch64-unknown-linux-musl', 'missing SDK target')
        cc = os.environ['CC_aarch64_unknown_linux_musl']
        prefix = [os.environ['CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER']]
    else:
        check(not args.stock and not os.environ.get('CARGO_BUILD_TARGET'), 'unexpected target')
        cc, prefix = os.environ.get('CC', 'cc'), []
    with tempfile.TemporaryDirectory(prefix='odhcp6c-') as tmp:
        directory = Path(tmp)
        load(args.archives.resolve(), directory)
        argument_fixture(directory, cc, prefix)
        c = [*prefix, oracle(directory, cc, 's')]
        r = [*prefix, build(True)]
        cli = run([*r, '--exact', 'client::oracle::netifd_argument_to_first_packet'])
        check(b'1 passed' in cli, 'missing Rust CLI-to-wire test')
        carrier_fixture(directory, cc, prefix, r)
        projection = differential(directory, c, r)
        if args.bench:
            fast = [*prefix, oracle(directory, cc, '3')]
            matching(projection, differential(directory, fast, r))
            benchmark(directory, c, fast, r, args.bench)
        help_abi(prefix, args.stock.resolve() if args.stock else None)
        if args.withdrawal_output:
            with args.withdrawal_output.open('xb') as out:
                out.write(projection)


if __name__ == '__main__':
    main()
