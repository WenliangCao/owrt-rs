"""One short isolated window. Recovery and client health must be verified first."""
import argparse
import csv
import hashlib
import io
import os
from pathlib import Path
import subprocess
import tarfile
import time

# KiB. One budget per workload, shared by all sides. See MEMORY.md.
RESERVE = 64 * 1024
WARNING = 70 * 1024
EXTRA = {'empty': 6200, 'pad': 6750, 'uci': 6100, 'validate_data': 6300,
         'fwtool': 6000, 'uhttpd': 8084, 'combo': 10240}
GUARD = '569feb621386d33e415462f76dec5c76ed628ca9c858824394896a4d4d80ff10'
CLIENT = '2f0d7b9a9a32ad804b08397eb3252506f872f7023eb0f5761dd3f116085f3e60'
HTTP = {
    'O': '89cbd5610d0a306e8185fb007a6efbad4aacad88c8ed837cd2dcb088c6d52e28',
    'V': 'd0c90230788678b30374dcfff75257fb79f85e92a2c6dc6422b4963a40e9f822',
    'N': '7029cc4ef9e6777fa0eaf9f791f0912e46e47fe8948e61f17aafa30de0b6c366',
}
# ubusd, rpcd. H changes only the HTTP server relative to V.
SERVICES = {
    'O': ('cfb83044bbe82052fe063adaf4580e721dc85a03fb174217b5ea8fb801193a88',
          '860925534eab87157eeb447c8c962bfcef5f552d5379e4a3c83ab3c0376a11a5'),
    'V': ('942f0201fe3cb8e40f2a87e312b6dc891a5818752aa85deefb966dad4b01257a',
          '96e30eb7bae3b333865b7d2cfbb74cf4f4845b202552d32fb5105c61fba8262a'),
    'N': ('cf04b9ad354029b2cf754c4c9e680ccb98c770a730b2cb4c850da74393bb44e1',
          'e475a0899b5a38972a5a2029e9aa6bdda47ad406386ab6ac66fd61dbf22ecfb7'),
}
UCI = 'd69e470140f6ab86df518d1e7e42ad97c166f3c79adff3675be2e18060be3229'
EXPECTED = {
    'empty-E': '', 'pad-E': '',
    'uci-O': '050e9ab320b794f636174536ca4dbca2f615a1c6c37bc19e9ca06bfd6d6e7278',
    'uci-V': 'abbdeeab1b7811aa48667860a91843a7d0be14b831b0378f8d115ced16998a5a',
    'uci-N': UCI, 'validate_data-N': UCI,
    'validate_data-V': '026625910cd85bf4e286a8374844b7262a5d95a67e7e7d05acf4cb2efa6a993b',
    'fwtool-V': '0b19ce993e83eedcac5a9d742302d717e2aec99fc3055f64cadcd6a3ffa53397',
    'fwtool-N': '0961341c345018ee3055d017c73039c43fb2f179b407733b9ae8d736b9738406',
    **{'uhttpd-' + s: h for s, h in HTTP.items()},
    **{'combo-' + s: CLIENT for s in 'OVHN'},
}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def package(d, pair):
    tool, side = pair.split('-')
    files = {f: Path(__file__).with_name(f).read_bytes() for f in ('cases.sh', 'lab.sh')}

    def include(name, source, expected):
        data = (d / source).read_bytes()
        if sha(data) != expected:
            raise ValueError(f'unexpected {source} digest')
        files[name] = data

    include('watch', 'watch64', GUARD)
    hashes = [EXPECTED[pair]]
    if tool == 'combo':
        include('combo', 'combo64', CLIENT)
        bus, rpc = SERVICES['V' if side == 'H' else side]
        http = HTTP['N' if side == 'H' else side]
        hashes.extend((bus, rpc, http))
        if side == 'N':
            include('ubusd', 'ubusd', bus)
            include('rpcd', 'rpcd', rpc)
        if side in ('H', 'N'):
            include('uhttpd', 'uhttpd', http)
    elif side == 'N':
        source = {'validate_data': 'validate-b02', 'uhttpd': 'httpd'}.get(tool, tool)
        include('input', source, EXPECTED[pair])
    elif tool == 'pad':
        files['input'] = bytes(528624)

    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode='w') as archive:
        for name, data in files.items():
            info = tarfile.TarInfo(name)
            info.size, info.mode = len(data), 0o700
            archive.addfile(info, io.BytesIO(data))
    if buf.tell() >= (4 * 1024 * 1024 if tool == 'combo' else 2600000):
        raise ValueError('package exceeds the calibrated file budget')
    checks = '\n'.join(f'test "$(sha256sum {k}|cut -d" " -f1)" = {sha(v)}' for k, v in files.items())
    # Credit only the payload already unpacked, never tar padding or future copies.
    staged = sum(map(len, files.values())) // 1024
    return buf.getvalue(), checks, ' '.join(hashes), staged


def command(identifier, pair, checks, hashes, staged):
    if not identifier.isascii() or not identifier.isalnum() or len(identifier) >= 20:
        raise ValueError('invalid window id')
    tool, side = pair.split('-')
    budget = RESERVE + EXTRA[tool]
    return f'''set -eu
umask 077
snap() {{
 m=$(awk '/^MemAvailable:/{{print $2}}' /proc/meminfo)
 t=$(cat /sys/class/thermal/thermal_zone0/temp)
 test -n "$m" && test -n "$t" || exit 91
 echo "$1 $m $t"
 test "$t" -ge 0 && test "$t" -lt 60000 || exit 91
 if test "$m" -le {WARNING}; then
  echo warning memory
  grep -E '^(MemFree|Cached|Shmem|AnonPages|Slab|SUnreclaim):' /proc/meminfo
  cat /proc/buddyinfo
 fi
 test "$m" -gt "$2" || {{ echo "stop budget $1"; exit 90; }}
}}
echo limits {budget} {budget-staged} {RESERVE} {WARNING}
for i in 1 2 3; do snap pre {budget}; sleep 1; done
test "$(df -k /tmp|awk 'END{{print $4}}')" -gt 40960
test -z "$(uci changes)"
for c in procd ubusd netifd odhcpd dnsmasq rpcd uhttpd; do pidof "$c" >/dev/null; done
test "$(dmesg|grep -Ec 'WARNING:|Oops:|Kernel panic|BUG:|Call trace:|Out of memory|oom-kill|page allocation failure' || :)" = 0
x=/tmp/axaccept-{identifier}
mkdir "$x"
trap 'cd /; rm -rf "$x"' EXIT
setsid sh -c 'i=0; while test -d "$1" && test "$i" -lt 15; do sleep 1; i=$((i+1)); done; test ! -d "$1" || rm -rf "$1"' sh "$x" </dev/null >/dev/null 2>&1 &
cd "$x"
tar xf -
{checks}
test "$(./watch --limits)" = "{RESERVE} {WARNING}"
snap transfer {budget-staged}
sh lab.sh --approved {tool} {side} {hashes}
snap done {RESERVE}
cd /; rm -rf "$x"; trap - EXIT
test ! -e "$x"
snap clean {RESERVE}
'''


def check_health(path):
    with path.open() as stream:
        rows = list(csv.DictReader(stream))
    if not 0 <= time.time() - path.stat().st_mtime < 16 or not rows:
        raise ValueError('stale or empty client health')
    kinds = {r['kind'] for r in rows[-11:] if r['ok'] == '1'}
    if not {'lan', 'luci', 'dns', 'v4', 'v6'} <= kinds or any(r['ok'] != '1' for r in rows[-11:]):
        raise ValueError('incomplete or failed client health')


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--approved', action='store_true', required=True)
    p.add_argument('host')
    p.add_argument('private', type=Path)
    p.add_argument('id')
    p.add_argument('pair', choices=EXPECTED)
    p.add_argument('--health', type=Path)
    a = p.parse_args()
    os.umask(0o077)
    d = a.private.resolve()
    tool = a.pair.split('-')[0]
    payload, checks, hashes, staged = package(d, a.pair)
    cmd = command(a.id, a.pair, checks, hashes, staged)
    check_health(d / (a.health or ('health2.csv' if tool == 'uhttpd' else 'health.csv')))

    def state(text):
        tmp = d.parent / 'new'
        tmp.write_text(f'{time.time()} {tool} {a.id} {a.pair} {text}\n')
        tmp.replace(d.parent / 'STATE.md')

    with (d / (a.id + '.log')).open('xb') as log:
        state('tmp only, timeout 1s per command, independent cleanup 15s')
        try:
            result = subprocess.run(['ssh', '-T', '-oBatchMode=yes', '-oStrictHostKeyChecking=yes', a.host, cmd],
                                    input=payload, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=20)
        except subprocess.TimeoutExpired as exc:
            log.write(exc.stdout or b'')
            state('timeout, verify cleanup before next')
            raise
        log.write(result.stdout)
        print(result.stdout.decode())
        state(f'rc={result.returncode} sha={hashes} check cleanup before next')
        raise SystemExit(result.returncode)


if __name__ == '__main__':
    main()
