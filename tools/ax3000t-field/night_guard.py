"""Host-only replay for AX3000T 01 and 12. Run with python3 -IB, both git revisions required."""
import csv
import hashlib
import io
import json
import os
from pathlib import Path
import select
import shutil
import signal
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
REPORT = ROOT / 'docs/reviews/ax3000t-night-20261213/guard.csv'
COMMITS = {'V': '0779ba252728b38761843698ed1c226c7aa588bb',
           'M': '6254af6a83417186080ee5703ff1077645548ad6'}
GUARD = 'tools/native_trial_guard.sh'
RECOVER = 'packaging/image/owrt-recover-c'
S4 = 'packaging/image/mt7981b/owrt-s4.init'


def read_source(version, path):
    return subprocess.check_output(['git', 'show', f'{COMMITS[version]}:{path}'], cwd=ROOT,
                                   text=True, timeout=10)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def sandbox(path):
    # Only these mundane utilities are visible. No OpenWrt clients, sync or services.
    (path / 'bin').mkdir()
    for name in 'awk cat cmp cp mkdir mv rm rmdir sha256sum sort wc'.split():
        utility = shutil.which(name, path='/usr/bin:/bin:/sbin:/usr/sbin')
        if not utility:
            raise RuntimeError(f'missing host utility: {name}')
        (path / 'bin' / name).symlink_to(utility)
    return {'PATH': str(path / 'bin'), 'LC_ALL': 'C', 'PY': sys.executable}


def shell(directory, env, *args):
    return subprocess.run(['/bin/sh', 'script', *args], cwd=directory, env=env,
                          capture_output=True, timeout=15, text=True)


# Only use the policy and actual confirm path. Remove the entire firmware handoff
# and health bodies before writing the test file. The probe can call confirm
# synchronously while the outer loop is inside a health check.
GUARD_STUB = r'''
sync() { :; }
flock() {
    [ "$*" = '-n 9' ] || exit 80
    "$PY" -IB -c 'import fcntl
try: fcntl.flock(9, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError: raise SystemExit(1)'
}
uptime_seconds() { cat clock; }
sleep() {
    [ "$1" = 15 ] || exit 81
    tick=$((tick + 15))
    echo "$tick" >clock
    [ "$tick" -lt 1200 ] || rm -f base/armed
    case " $CONFIRMS " in *" $tick "*) send_confirm ;; esac
}
send_confirm() {
    echo "$tick" >serial
    /bin/sh script confirm sample boot || exit 82
    cat base/accepted >>receipts
}
probe() {
    if [ "${MODE:-}" = interrupt ]; then
        echo held
        read -r dummy
        return 1
    fi
    # confirm has its own successful health probe, separate from the guard's.
    [ "${MODE:-}" = outer ] || return 0
    if [ "$tick" -eq "$INSIDE" ]; then send_confirm; fi
    [ "$tick" -lt "$BAD_FROM" ] || [ "$tick" -gt "$BAD_TO" ]
}
tick=0
'''


def isolate_guard(src, version):
    begin = src.index("    record 'restore-start'")
    end = src.index('    confirm)\n', begin)
    src = src[:begin] + '''    echo "$tick" >>requests
}
case "${1:-}" in
''' + src[end:]
    src = src.replace('BASE=/root/owrt-native-trial', 'BASE=base')
    src = src.replace('uptime_seconds() { cut -d. -f1 /proc/uptime; }', GUARD_STUB)
    src = src.replace('/tmp/owrt-native-', 'test-').replace('/proc/sys/kernel/random/boot_id', 'boot')
    src = src.replace('/proc/sys/kernel/random/uuid', 'serial')
    src = src.replace('/usr/share/owrt-control-plane/rust.sha256', 'manifest')
    src = src.replace('/proc/1/exe', 'pid1').replace('/usr/libexec/owrt-stock/sbin/procd', 'stock')
    helper = '"$HELPER" bounded 25 /bin/sh "$BASE/native_trial_guard.sh" health'
    assert src.count(helper) == 2
    src = src.replace(helper, 'probe')
    lock = '    flock -n 9 || return 75' if version == 'M' else '    mkdir test-decision-lock 2>/dev/null || return 75'
    assert src.count(lock) == 1
    src = src.replace(lock, '    if [ "$GAP" = yes ]; then send_confirm; fi\n' + lock)
    src = src.replace('    run)\n', '    run)\n        MODE=outer\n')
    # Do not export MODE from the outer shell to the confirm subprocess.
    assert 'MODE=outer' in src and 'BASE=base' in src and 'tick=0' in src
    code = '\n'.join(line for line in src.splitlines() if not line.lstrip().startswith('#'))
    assert not any(s in code for s in ('/root/', '/tmp/', '/proc/', '/sbin/', '/usr/', 'reboot -', 'ping -'))
    assert ('flock -n 9' in src) == (version == 'M')
    return src


def kill_confirm(path, env):
    # Kill this direct child only after it has reached the probe under the lock.
    with subprocess.Popen(['/bin/sh', 'script', 'confirm', 'sample', 'boot'], cwd=path,
                          env=dict(env, MODE='interrupt'), stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        try:
            assert select.select([child.stdout], [], [], 5)[0]
            assert child.stdout.readline() == b'held\n'
            # Positive control: the decision must really be excluded while the
            # other shell owns it. Without this, a no-op flock could also pass.
            blocked = shell(path, env, 'restore')
            assert blocked.returncode == 75 and not (path / 'requests').read_text(), blocked
        finally:
            child.kill()
            child.communicate(timeout=5)
        assert child.returncode == -signal.SIGKILL and not (path / 'base/accepted').exists()
        return blocked.returncode


def guards(version, src):
    script = isolate_guard(src, version)
    # Confirmation times (before probe), bad probes inclusive, in-probe confirm,
    # expected request time V/M. No request means explicit disarm at virtual 1200.
    cases = [
        ('never', '', 2000, 2000, -1, 600, 600),
        ('healthy', '120', 2000, 2000, -1, None, None),
        ('lost', '120', 210, 2000, -1, 510, 510),
        ('late', '585', 570, 570, -1, 585, None),
        ('again', '120 330', 210, 2000, -1, 510, 630),
        ('in_probe', '', 2000, 2000, 600, 600, None),
        ('in_gap', '', 2000, 2000, -1, 600, None),
        ('old_boot', '', 2000, 2000, -1, 600, 600),
        ('lost_confirm', '', 2000, 2000, -1, None, 600),
        ('third_boot', '', 2000, 2000, -1, 0, 0),
    ]
    for case, confirms, start, end, inside, old, new in cases:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            env = dict(sandbox(path), CONFIRMS=confirms, INSIDE=str(inside),
                       BAD_FROM=str(start), BAD_TO=str(end), GAP='yes' if case == 'in_gap' else 'no')
            (path / 'base').mkdir()
            (path / 'base/armed').write_text('sample\n')
            (path / 'script').write_text(script)
            (path / 'clock').write_text('0\n')
            (path / 'boot').write_text('boot\n')
            (path / 'manifest').write_text(digest(path / 'boot') + '  boot\n')
            for output in ('requests', 'receipts'):
                (path / output).touch()
            blocked = kill_confirm(path, env) if case == 'lost_confirm' else ''
            if case == 'old_boot':
                (path / 'base/accepted').write_text('sample other previous\n')
            if case == 'third_boot':
                (path / 'base/unhealthy-boots').write_text('2\n')
            result = shell(path, env, 'run')
            requests = (path / 'requests').read_text().splitlines()
            receipts = (path / 'receipts').read_text().splitlines()
            expected = old if version == 'V' else new
            when = int((path / 'clock').read_text())
            assert result.returncode == 0 and not result.stderr, (case, result)
            assert requests == ([] if expected is None else [str(expected)]), (case, requests, when)
            assert when == (1200 if expected is None else expected), case
            assert len(receipts) == len(confirms.split()) + int(inside >= 0 or case == 'in_gap'), (case, receipts)
            if case == 'again':
                assert len(set(receipts)) == (2 if version == 'M' else 1)
            yield dict(experiment='G', case=case, version=version, attempt=1, rc=result.returncode,
                       virtual_s=when, requests=len(requests), receipts=len(receipts),
                       unique_receipts=len(set(receipts)), locked_rc=blocked,
                       detail='request' if requests else 'disarm')


RECOVERY_STUB = r'''
sync() { :; }
jsonfilter() {
    "$PY" -IB -c 'import json, sys
print(json.load(open(sys.argv[1])).get(sys.argv[2], ""))' "$2" "${4#@.}"
}
mv() {
    case "$3" in active/*) ;; *) exit 83 ;; esac
    if [ "$STOP" = "$3" ]; then return 1; fi
    command mv "$@" || return 1
    echo "${3#active}" >>published
}
'''


def isolate_recovery(src):
    # Keep logical path checks intact. Prefix only the file destinations in
    # the staging, cleanup and rename section, like the native_image unit test.
    src = src.replace('base=/usr/libexec/owrt-stock', 'base=stock')
    src = src.replace('/usr/share/owrt-control-plane/', '').replace('/proc/self/mountinfo', 'mountinfo')
    head, body = src.split('cleanup() {')
    assert body.count('target=${source#"$base"}') == 2
    assert body.count('rm -f "${source#"$base"}') == 1
    body = body.replace('rm -f "${source#"$base"}', 'rm -f "active${source#"$base"}')
    body = body.replace('target=${source#"$base"}', 'target=active${source#"$base"}')
    body = body.replace('        /usr/share/acl.d/', '        active/usr/share/acl.d/')
    assert 'base=stock' in head and 'manifest=stock.sha256' in head and 'release=release.json' in head
    return RECOVERY_STUB + head + 'cleanup() {' + body


def recovery(version, src):
    script = isolate_recovery(src)
    recipe = json.loads(read_source(version, 'packaging/image/native-25.12.6.json'))
    base = [v['path'] for k in ('components', 'integration_files') for v in recipe[k].values()]
    assert len(base) == 13 and '/usr/sbin/odhcpd' in base
    pair = ['/lib/netifd/dhcp.script', '/lib/netifd/dhcpv6.script']
    cases = ['ten', 'default', 'wan', 'digest', 'mounted', 'bad_stock', 'non_exec']
    if version == 'M':
        cases += ['wrong_order', 'no_marker', 'unknown_marker', 'marker_only', 'missing_v6',
                  'stop_v6', 'stop_netifd', 'stop_acl']
    for case in cases:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            env = sandbox(path)
            (path / 'script').write_text(script)
            paths = base.copy()
            legacy = case == 'ten'
            if legacy:
                paths.remove('/usr/sbin/odhcpd')
            marker = case not in ('ten', 'default', 'no_marker', 'digest', 'mounted', 'bad_stock', 'non_exec')
            if (marker and case != 'marker_only') or case == 'no_marker':
                paths = pair + paths
            if case == 'wrong_order':
                paths[:2] = reversed(pair)
            if case == 'missing_v6':
                paths.remove(pair[1])
            lines = []
            for name in paths:
                assert name.startswith('/') and '..' not in name
                for side in ('stock', 'active'):
                    file = path / (side + name)
                    file.parent.mkdir(exist_ok=True, parents=True)
                    file.write_text(side + name)
                    if not name.endswith('.json'):
                        file.chmod(0o700)
                lines.append(f'{digest(path / ("stock" + name))}  stock{name}\n')
            manifest = path / 'stock.sha256'
            manifest.write_text(''.join(lines))
            metadata = {'layout': 'native-ten' if legacy else 'native-eleven',
                        'stock_manifest_sha256': '1' * 64 if case == 'digest' else digest(manifest)}
            if marker:
                metadata['wan_events'] = 'future' if case == 'unknown_marker' else 'netifd-v1'
            (path / 'release.json').write_text(json.dumps(metadata))
            (path / 'mountinfo').write_text('1 0 1:1 / /sbin/uci rw\n' if case == 'mounted' else '')
            if case == 'bad_stock':
                (path / 'stock/sbin/rpcd').write_text('wrong')
            if case == 'non_exec':
                (path / 'stock/sbin/uci').chmod(0o600)
            stop = {'stop_v6': pair[1], 'stop_netifd': '/sbin/netifd',
                    'stop_acl': '/usr/share/acl.d/dnsmasq_acl.json'}.get(case)
            valid = case in ('ten', 'default', 'wan') and not (version == 'V' and case == 'wan')
            for attempt in range(1, 3 if valid or stop else 2):
                (path / 'published').write_text('')
                fail = stop if attempt == 1 else None
                done = paths[:paths.index(fail)] if fail else paths if valid or stop else []
                result = shell(path, dict(env, STOP='active' + (fail or '')))
                order = (path / 'published').read_text().splitlines()
                assert result.returncode == int(len(done) != len(paths)), (case, result)
                assert order == done and not list(path.rglob('*.owrt-recovery-new')), (case, order)
                for name in paths:
                    active = path / ('active' + name)
                    assert active.read_text() == ('stock' if name in done else 'active') + name
                if result.returncode == 0:
                    assert f'All {10 if legacy else 11} C programs' in result.stdout
                    assert ('Original DHCPv4' in result.stdout) == marker
                yield dict(experiment='GR', case=case, version=version, attempt=attempt, rc=result.returncode,
                           renames=len(order), manifest_rows=len(paths), detail='|'.join(order) or 'none')


# Model only the exercised UCI operations. Return an explicit error for any
# unexpected command and make that error observable even if configure ignores it.
CLI = r'''
import json, os, sys
from pathlib import Path
args = sys.argv[1:]
if args[0] == '-q': args = args[1:]
verb, arg = args
key, _, value = arg.partition('=')
case = os.environ['CASE']
p = Path('state')
s = json.loads(p.read_text())
a = s['list']
rc = 0
if args == ['show', 'wireless']:
    print('wireless.radio0=wifi-device\nwireless.radio1=wifi-device')
elif verb == 'get' and key in ('wireless.radio0.band', 'wireless.radio1.band'):
    print('2g' if 'radio0' in key else '5g')
elif verb == 'get' and key in ('firewall.@defaults[0].flow_offloading', 'firewall.@defaults[0].flow_offloading_hw'):
    print(1)
elif key == 'wireless.radio1.hostapd_options' and verb == 'show':
    if case == 'late_read_error' and s['set']: rc = 1
    else: print(key + '=' + ' '.join(repr(v) for v in a))
elif args == ['changes', 'wireless']:
    if s['pending'] or s['delta']: print('delta')
elif args == ['get', 'wireless.radio1.hostapd_options']:
    print(*a)
elif args == ['set', 'wireless.radio1.tx_queue_data2_burst=0']:
    s['set'] = True
    s['burst'] = 0
    if case == 'other_writer': a[:] = ['extra=1']
elif key == 'wireless.radio1.hostapd_options' and verb == 'del_list':
    a[:] = [x for x in a if x != value]
elif key == 'wireless.radio1.hostapd_options' and verb == 'add_list':
    if case in ('add_error', 'stable_add_error') and value == 'tx_queue_data2_cwmin=31': rc = 1
    else: a.append(value)
elif args == ['commit', 'firewall']:
    pass
elif args == ['commit', 'wireless']:
    if case in ('commit_error', 'pending_error'): rc = 1
    else:
        s['published'] = list(a)
        s['independent'] |= s['pending']
        s['pending'] = False
        s['delta'] = 0
else:
    Path('invalid').write_text(str(args))
    sys.exit(90)
if verb in ('del_list', 'add_list') and not rc: s['delta'] += 1
s['calls'].append([verb, arg, rc])
p.write_text(json.dumps(s))
sys.exit(rc)
'''


def s4(version, src):
    # No live code or rc.common. Run the configure() entry point unchanged.
    prefix = src[:src.index('find_active_5g_conf()')]
    prefix = prefix.replace('/etc/owrt-s4.conf', './conf').replace('/etc/modules.d/mt7915e', './module')
    entry = src[src.index('\nconfigure() {'):].split('\n}', 1)[0] + '\n}\n'
    script = prefix + '\nuci() { "$PY" -IB -c "$CLI" "$@"; }\n' + entry + 'configure\n'
    assert not any('/etc/' in line or '/sys/' in line for line in script.splitlines() if not line.startswith('#'))
    items = ['tx_queue_data2_' + v for v in ['aifs=4', 'cwmin=31', 'cwmax=255']]
    stable = ['keep=on', *items]
    for case in ('stable', 'drift', 'reverse', 'duplicate', 'pending', 'other_writer',
                 'late_read_error', 'commit_error', 'pending_error', 'add_error', 'stable_add_error'):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            env = dict(sandbox(path), CLI=CLI)
            (path / 'conf').write_text(read_source(version, 'packaging/image/mt7981b/owrt-s4.conf'))
            (path / 'module').write_text('mt7915e wed_enable=1\n')
            (path / 'script').write_text(script)
            initial = {'drift': [*stable[:-1], 'tx_queue_data2_cwmax=511'],
                       'reverse': [stable[0], *reversed(items)],
                       'duplicate': [stable[0], items[0], *items],
                       'add_error': [stable[0]]}.get(case, stable)
            pending = case.startswith('pending')
            state = dict(list=initial, published=initial, pending=pending, independent=False,
                         calls=[], set=False, burst=0, delta=0)
            retries = case in ('commit_error', 'pending_error', 'add_error', 'stable_add_error')
            for trial in range(1, 3 if retries else 2):
                state['calls'] = []
                state['set'] = False
                (path / 'state').write_text(json.dumps(state))
                action = case if trial == 1 else 'retry'
                result = shell(path, dict(env, CASE=action))
                assert not (path / 'invalid').exists() and not result.stderr, (case, result)
                state = json.loads((path / 'state').read_text())
                calls = state['calls']
                edits = [v for v, _, rc in calls if v in ('del_list', 'add_list') and not rc]
                errors = sum(rc for _, _, rc in calls)
                failed = action in ('commit_error', 'pending_error')
                assert result.returncode == int(failed) and state['set'], (case, result)
                assert [a for v, a, _ in calls if v == 'commit'] == ['firewall', 'wireless']
                assert state['independent'] == (pending and not failed) and state['pending'] == (pending and failed)
                want = ['extra=1' if case == 'other_writer' else stable[0], *items]
                missed = action == 'add_error' or (action == 'stable_add_error' and version == 'V')
                if missed:
                    want.remove(items[1])
                assert state['published'] == want, (case, version, state)
                if action == 'stable':
                    assert (len(calls), len(edits)) == ((15, 6) if version == 'V' else (11, 0))
                if action in ('pending', 'pending_error', 'drift', 'reverse'):
                    assert edits == ['del_list'] * 3 + ['add_list'] * 3
                assert errors == int(failed or missed or (action == 'late_read_error' and version == 'M'))
                yield dict(experiment='S', case=case, version=version, attempt=trial, rc=result.returncode,
                           uci_calls=len(calls), list_edits=len(edits), uci_errors=errors,
                           other_committed=int(state['independent']), detail='|'.join(state['published']))


def main():
    if not __debug__ or os.geteuid() == 0 or Path('/etc/openwrt_release').exists():
        sys.exit('Run unprivileged, off-device, with assertions enabled.')
    if sys.argv[1:] not in ([], ['--csv']):
        sys.exit('usage: python3 -IB tools/ax3000t-field/night_guard.py [--csv]')
    buf = io.StringIO()
    columns = ('experiment case version attempt rc virtual_s requests receipts unique_receipts '
               'locked_rc renames manifest_rows uci_calls list_edits uci_errors other_committed detail')
    out = csv.DictWriter(buf, fieldnames=columns.split(), lineterminator='\n')
    out.writeheader()
    for file, work in ((GUARD, guards), (RECOVER, recovery), (S4, s4)):
        for version in COMMITS:
            out.writerows(work(version, read_source(version, file)))
    text = buf.getvalue()
    if sys.argv[1:]:
        sys.stdout.write(text)
    elif text != REPORT.read_text():
        sys.exit('replay differs from guard.csv, use --csv to inspect')
    else:
        print(f'G/GR/S: {len(text.splitlines()) - 1} rows match guard.csv')


if __name__ == '__main__':
    main()
