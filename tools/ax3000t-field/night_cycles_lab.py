#!/usr/bin/env python3
"""Build a private copy of the Oracle launcher. Original lab files remain untouched."""
from pathlib import Path
import sys


source = Path(__file__).with_name('night_lab.sh').read_text()
if sys.argv[1] == 'dns':
    original = 'exec chroot . /bin/sh /tmp/inside.sh "$scenario" "$variant"'
    replacement = 'exec python3 -IB "$bundle/night_cycles_dns.py" "$root" "$variant"'
else:
    assert sys.argv[1] == 'lease'
    source = source.replace('if [ "$variant" = B ] || [ "$variant" = E ] || [ "$variant" = T ]; then', 'if false; then')
    assert 'if false; then' in source
    original = next(line for line in source.splitlines() if '--dhcp-range=' in line)
    replacement = '''        case "$variant" in
            V) service=/usr/sbin/dnsmasq;;
            H) service=/tmp/test/frozen;;
            M) service=/tmp/test/dnsmasq-rs;;
            T) service=/usr/libexec/owrt-stock/usr/sbin/dnsmasq;;
            *) exit 2;;
        esac
        echo '192.0.2.13 witness.test' >"$root/tmp/custom"
''' + original.replace('/usr/sbin/dnsmasq', '"$service"').replace(
        '--address=/night.test/192.0.2.1', '--domain=test --addn-hosts=/tmp/custom') + '\n        export DNS_PEER=$peer'
assert source.count(original) == 1
print(source.replace(original, replacement), end='')
