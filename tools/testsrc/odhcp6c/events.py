#!/usr/bin/env python3
"""Optional offline check of actual producer projections against #30 and stock.
Use only the clean pinned checkout, release and disposable observer described
in docs/reviews/odhcp6c. No live broker, network or system configuration.
"""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile

CONSUMER = 'fe303505521cd3e75e19c18f076c99200042c306'
PROJECTION = '6bcb612a22c4d04db8c2ba301736bd23638aa4fc019cf0a6357448d9ba3e1cd3'
EXPECTED = {
    'bound': ([84, 620], '006de7b212f35d5a878bdec241ca1b24afa8f716e0c11b046a7eb45392f596c6'),
    'updated': ([344], '92f13dec3d8d4c9566be09f8b3d56dea6e8b5cfd635f3a3ec19b15b049092c09'),
}


def compare(replay, root, observer, oracle, projection):
    class Lab(replay.Lab):
        # The client emits wan6. Never silently substitute the consumer
        # lab's default device, including in its relocated sysctl tree.
        def command(self, *args, **kwargs):
            cmd = super().command(*args, **kwargs)
            return ['wan6' if item == 'fixture0' else item for item in cmd]

        def setup(self, directory, *args, **kwargs):
            env = super().setup(directory, *args, **kwargs)
            for group in ('conf', 'neigh'):
                path = directory / 'proc/sys/net/ipv6' / group / 'fixture0'
                path.rename(path.with_name('wan6'))
            return env

    replay.guard()
    data = projection.read_bytes()
    assert hashlib.sha256(data).hexdigest() == PROJECTION
    lab = Lab(root, replay.REPO, observer, oracle)
    events = data.decode().split('E /lib/netifd/dhcpv6.script wan6 ')[1:]
    for expected, group in zip(EXPECTED, events, strict=True):
        action, *rows = group.split('\n.\n', 1)[0].splitlines()
        fields = dict(row.split('=', 1) for row in rows)
        assert action == expected and len(fields) == len(rows) == 22
        fields.update(FAKE_ROUTES='1', DYNAMIC='1')
        baseline, err, _, calls = lab.replay(6, action, fields, 'release')
        # No tunnel plugin or dynamic publication. In this exact case the
        # release probes fw3 once; #30 intentionally removes that unused call.
        assert not err and not baseline[0] and calls == 1
        assert all(target == replay.NOTIFY for target, _ in baseline[4])
        for impl in ('host', 'arm'):
            result, err, fallback, count = lab.replay(6, action, fields, impl)
            assert not err and not fallback and count == 0 and result == baseline, (action, impl)
        wire = [frame for _, frame in baseline[4]]
        sizes = list(map(len, wire))
        digest = hashlib.sha256(b''.join(wire)).hexdigest()
        assert (sizes, digest) == EXPECTED[action]
        print(action, sizes, digest)


def main():
    if not (__debug__ and sys.flags.isolated and os.geteuid() and sys.platform == 'linux'):
        sys.exit('Requires unprivileged Linux CI and python3 -IB')
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('consumer', 'release', 'libubox', 'staging', 'projection'):
        parser.add_argument('--' + key, type=Path, required=True)
    args = parser.parse_args()
    tree = args.consumer.resolve(strict=True)
    assert sp.check_output(['git', 'rev-parse', 'HEAD'], cwd=tree).decode().strip() == CONSUMER
    assert not sp.check_output(['git', 'status', '--porcelain'], cwd=tree)
    sys.path.insert(0, str(tree / 'tools/wan-events'))
    import run
    run.replay.guard()
    root = args.release.resolve(strict=True)
    run.validate(root)
    gcc = run.configure(args.staging.resolve(strict=True))
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        run.helpers(gcc, args.libubox.resolve(strict=True), None, work)
        run.replay.patched_build(work / 'observer')
        compare(run.replay, root, work / 'observer', work / 'blob_oracle', args.projection)


if __name__ == '__main__':
    main()
