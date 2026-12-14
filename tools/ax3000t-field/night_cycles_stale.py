#!/usr/bin/env python3
"""D7 live DNS comparison inside ns_exec only. Use the D5 transport and decoder."""
import hashlib
import ipaddress
import os
from pathlib import Path
import socket
import subprocess
import sys
import time


def main(root, variant):
    if (os.getpid() != 2 or os.getenv('OWRT_BENCH_NAMESPACE') != '1'
            or socket.if_nameindex() != [(1, 'lo')] or not (root / 'proc/kmsg').is_fifo()
            or (root / 'dev/watchdog').exists() or any((root / 'etc/config').iterdir())):
        sys.exit(125)
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import fixture
    subprocess.run(['ip', 'link', 'set', 'lo', 'up'], check=True)
    service = {'V': '/usr/sbin/dnsmasq', 'H': '/tmp/test/frozen', 'M': '/tmp/test/dnsmasq-rs',
               'T': '/usr/libexec/owrt-stock/usr/sbin/dnsmasq'}[variant]
    args = ['chroot', str(root), service, '-k', '--conf-file=/dev/null', '--user=', '--group=',
            '--listen-address=127.0.0.1', '--bind-interfaces', '--pid-file=', '--log-facility=/tmp/debug',
            '--port=1053', '--no-resolv', '--no-hosts', '--server=127.0.0.1#1153', '--use-stale-cache=2']
    with subprocess.Popen(args, env=dict(os.environ, OWRT_DNSMASQ_RESILIENCE='0')) as process:
        try:
            time.sleep(0.4)
            assert process.poll() is None
            fixture.emit('start', 'stale', hashlib.sha256(Path(f'/proc/{process.pid}/exe').read_bytes()).hexdigest())
            f = fixture.Fixture()
            f.epoch = int(time.time()) + 1
            f.pump(f.epoch + 0.08 - time.time())
            names = {}
            for sec in range(2,7):
                for index in range(4):
                    label = 'ptr' if index >= 2 else 'a'
                    ordinal = sec * 4 + index
                    name = (ipaddress.IPv4Address(f'192.0.2.{ordinal}').reverse_pointer if index >= 2
                            else f'item{ordinal}.test')
                    names[sec,index] = (name,label)
                    f.ask('seed-'+label, name, tcp=not index % 2, settle=0.01)
            for sec in range(2,7):
                f.pump(f.epoch + sec + 0.12 - time.time())
                for index in range(4):
                    name, label = names[sec,index]
                    f.ask(f'{sec}-{label}', name, tcp=bool(index%2), settle=0.06)
                    f.ask('follow-'+label, name, tcp=not index % 2, settle=0.02)
        finally:
            before = time.monotonic()
            process.terminate()
            process.wait(timeout=2)
            fixture.emit('stop', 'stale', process.returncode, int((time.monotonic()-before)*1_000_000))


if __name__ == '__main__':
    main(Path(sys.argv[1]), sys.argv[2])
