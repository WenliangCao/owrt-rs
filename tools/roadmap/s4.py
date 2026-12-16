"""Replay S4 configure/reload against disposable config and guest UCI, never a service."""
import csv
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

if not __debug__ or os.geteuid() == 0 or Path('/etc/openwrt_release').exists():
    sys.exit('Use an unprivileged off-device Linux lab with assertions on')
if len(sys.argv) != 3:
    sys.exit('usage: s4.py V0.4.1_EXTRACTED_ROOT CURRENT_AARCH64_UCI')
root, current = (Path(s).resolve(strict=True) for s in sys.argv[1:])
qemu = shutil.which('qemu-aarch64')
assert qemu and current.is_file()
for package in ('firewall', 'wireless'):
    assert not os.path.lexists('/tmp/.uci/' + package)  # default read path, even with -t
pins = {
    'bin/busybox': 'aeeda86015e809106a5d247fd8504ac45e01bde0711f4d80af60fc2885ee923a',
    'lib/ld-musl-aarch64.so.1': '8afe4bccb74f595fd45e3c499c1e7e2520ac03c0881f439a8ccb994bf8d3ee5b',
    'lib/libubox.so.20260213': 'a808d6aeff85a7ba31c8a87dda9496692b0b1b349a6012404f4a76d1fbbe4063',
    'lib/libuci.so.20250120': 'bdfc94c8daca8c900e48bdd41c7c0f134ac92d1d1831a20c9b0179c8232fe5b0',
    'sbin/uci': 'abbdeeab1b7811aa48667860a91843a7d0be14b831b0378f8d115ced16998a5a',
    'usr/libexec/owrt-stock/sbin/uci': '050e9ab320b794f636174536ca4dbca2f615a1c6c37bc19e9ca06bfd6d6e7278',
    'etc/init.d/owrt-s4': '70e853edfb782cf63a379d8c5a49835d0f99f1d38e2e52865c773ad7a7339dd6',
    'etc/owrt-s4.conf': '925e2f4b63fefa63cb57e8b58f9c645973450f575c54a880d5ef5c9709727c3a',
}
for path, digest in pins.items():
    assert hashlib.sha256((root / path).read_bytes()).hexdigest() == digest, path
base = (root / 'etc/init.d/owrt-s4').read_text()
new = (Path(__file__).resolve().parents[2] / 'packaging/image/mt7981b/owrt-s4.init').read_text()
# Keep release live actions and dispatch pinned. The off, on and disabled
# boot entries have an additional rc.common replay in s4-defaults.sh.
tail = base[base.index('find_active_5g_conf()'):]
tail = tail.replace('[ "$(uci -q get firewall.@defaults[0].flow_offloading_hw)" = "1" ]',
                    'hw_offload_enabled')
tail = tail.replace('\twrite_conf\n', '\twrite_conf || return 1\n')
tail = tail.replace('\tsync_config_files\n', '\tsync_config_files || return 1\n')
tail = tail.replace('configure() {\n\tload_conf\n\tsync_config_files || return 1',
                    'configure() {\n\tload_conf\n\tsync_config_files "$@"')
tail = tail.replace('\t\t# Only clean up if /etc/modules.d/mt7915e or live state drifted.\n\t\tif [ "$(cat',
                    '\t\tif [ -n "$OFF_PENDING" ] ||\n\t\t   [ "$(cat')
tail = tail.replace('\tENABLED=1\n', '\tENABLED=1\n\tOFF_PENDING=\n')
tail = tail.replace('\tENABLED=0\n', '\tOFF_PENDING=$(wireless_digest) || return 1\n\tENABLED=0\n')
tail = tail.replace('\tlocal rad5 cur_wed hfo_live conf_5g\n\tload_conf\n',
                    '\tlocal rad5 cur_wed hfo_live conf_5g\n\tload_conf\n'
                    '\t[ -z "$OFF_PENDING" ] || echo "S4 off pending: configuration not yet verified"\n')
current_tail = new[new.index('find_active_5g_conf()'):]
current_tail = re.sub(r'\tsync_config_files \|\| \{\n\t\techo "S4 off incomplete.*?" >&2\n\t\treturn 1\n\t\}',
                      '\tsync_config_files || return 1', current_tail)
current_tail = re.sub(r"\t# Turning S4 on commits both packages\..*?\n\tfi\n", '', current_tail, flags=re.S)
assert current_tail == tail
conf = (root / 'etc/owrt-s4.conf').read_text()
lite = "\nconfig wifi-device 'radio0'\n\toption band '2g'\n\n"
wifi = lite + "config wifi-device 'radio1'\n\toption band '5g'\n"
burst = "\toption tx_queue_data2_burst '0'\n"
key = 'tx_queue_data2_'
managed = [key + s for s in ['aifs=4', 'cwmin=31', 'cwmax=255']]
keep = ['keep=on']
fw = "\nconfig defaults\n\toption flow_offloading '1'\n\toption flow_offloading_hw '1'\n\n"


def options(values):
    return ''.join(f"\tlist hostapd_options '{s}'\n" for s in values)


stable = wifi + options(keep + managed) + burst + '\n'
assert len(stable) == 303


def scenarios():
    yield 'stable', stable
    yield 'reload', stable
    yield 'anonymous', stable.replace("wifi-device 'radio1'", "wifi-device")
    yield 'non-default', stable.replace('aifs=4', 'aifs=5').replace('cwmax=255', 'cwmax=511')
    yield 'equals', stable.replace("keep=on", "keep=a=b")
    yield 'new', wifi + options(keep) + '\n'
    yield 'managed', wifi + burst + options(managed) + '\n'
    yield 'managed-first', wifi + options(managed) + burst + '\n'
    yield 'extra', stable.replace('keep=on', key + 'unknown=1')
    yield 'other', stable.replace('keep=on', 'unknown=abc def')
    yield 'glob', stable.replace('keep=on', '*')
    yield 'duplicate', stable.replace(options(keep), options(keep + managed[:1]))
    yield 'order', stable.replace(options(managed), options(managed[::-1]))
    yield 'trailing', stable.replace(options(keep + managed), options(managed + keep))
    yield 'scalar', wifi + burst + "\toption hostapd_options '" + ' '.join(managed) + "'\n\n"
    yield 'drift', stable.replace('cwmax=255', 'cwmax=511')
    yield 'burst', stable.replace("burst '0'", "burst '3'")
    yield 'absent', lite
    for name in ['off', 'stock', 'pending', 'pending-fails', 'after-read', 'show-fails', 'changes-fail', 'commit-fails']:
        yield name, stable
    # after-read already covers an unrelated edit staged after the first read.
    for name in ('read-list-pending', 'read-list-committed', 'read-other-committed',
                 'burst-list-pending', 'burst-list-committed', 'burst-other-pending',
                 'burst-other-committed', 'late-show-fails'):
        yield name, stable


def execute(src, binary, case, w, lab):
    def helper(name, code):
        file = lab / 'bin' / name
        file.write_text('#!/bin/sh\n' + code)
        file.chmod(0o700)

    for sub in ('bin', 'config', 'delta', 'override', 'trace'):
        (lab / sub).mkdir()
    env = dict(PATH=str(lab/'bin'), Q=qemu, R=str(root), U=str(lab), CLI=str(binary), CASE=case)
    for applet in ('awk', 'cat'):
        helper(applet, f'exec "$Q" -L "$R" "$R/bin/busybox" {applet} "$@"\n')
    helper('uci', r'''
printf '%s\n' "$*" >>"$U/calls"
case "$CASE:$*" in
    "show-fails:-q show wireless.radio1.hostapd_options"|"changes-fail:-q changes wireless"|"commit-fails:commit wireless"|"pending-fails:commit wireless") exit 1 ;;
    "late-show-fails:-q show wireless.radio1.hostapd_options")
        if [ -e "$U/burst" ]; then
            : >"$U/late-failed"
            exit 1
        fi ;;
esac
serial=0
run() {
    serial=$((serial + 1))
    "$Q" -L "$R" -d strace -D "$U/trace/$$.$serial" "$CLI" -c "$U/config" -C "$U/override" -t "$U/delta" "$@"
}
run "$@"
rc=$?
if [ "$*" = "set wireless.radio1.tx_queue_data2_burst=0" ]; then
    : >"$U/burst"
fi
case "$CASE:$*" in
    "after-read:-q "*".hostapd_options"|read-*":-q "*".hostapd_options"|burst-*":set wireless.radio1.tx_queue_data2_burst=0")
        if [ ! -e "$U/inserted" ]; then
            case "$CASE" in
                *-list-*) run set wireless.radio1.hostapd_options=extra=1 || exit 99 ;;
                *) run set wireless.radio1.parallel=1 || exit 99 ;;
            esac
            case "$CASE" in
                *-committed) run commit wireless || exit 99 ;;
            esac
            : >"$U/inserted"
        fi ;;
esac
exit "$rc"
''')
    # Only the file functions and two entry points are reachable. Deliberately
    # omit all live code; mark the call instead, including on a no-op reload.
    prefix = src[:src.index('find_active_5g_conf()')]
    prefix = prefix.replace('/etc/owrt-s4.conf', '$U/conf').replace('/etc/modules.d/mt7915e', '$U/module')
    prefix = prefix.replace('/etc/config/wireless', '$U/config/wireless').replace('/var/run/uci/', '$U/override/')
    cmd = 'reload' if case == 'reload' else 'configure'
    entry = src[src.index('\n' + cmd + '() {'):].split('\n}', 1)[0] + '\n}\n'
    script = prefix + 'apply_live() { echo observed >"$U/live"; }\n' + entry + cmd + '\n'
    assert not any('/sys/' in s or '/etc/' in s for s in script.splitlines() if not s.startswith('#'))
    (lab/'run').write_text(script)
    (lab/'conf').write_text(conf.replace('ENABLED=1', 'ENABLED=0') if case == 'off' else
                            conf.replace('EDCA_MODE=p1l', 'EDCA_MODE=stock') if case == 'stock' else conf)
    if case == 'non-default':
        (lab/'conf').write_text(conf.replace('P1L_AIFS=4', 'P1L_AIFS=5').replace('P1L_CWMAX=255', 'P1L_CWMAX=511'))
    f = lab / 'config/firewall'
    radio = lab / 'config/wireless'
    module = lab / 'module'
    f.write_text(fw.replace("'1'", "'0'") if case == 'new' else fw)
    module.write_text('mt7915e\n' if case == 'new' else 'mt7915e wed_enable=1\n')
    radio.write_text(w)
    if case in ('pending','pending-fails'):
        subprocess.run([lab/'bin/uci', 'set', 'wireless.radio1.parallel=1'],
                       cwd=lab, env=env, check=True, timeout=10)
        (lab/'calls').write_text('')
    p = subprocess.run([qemu, '-L', root, root/'bin/busybox', 'sh', lab/'run'],
                       cwd=lab, env=env, capture_output=True, timeout=30)
    assert p.returncode == int(case in ('commit-fails', 'pending-fails')) and not p.stdout and not p.stderr, (case, p)
    assert (lab/'live').exists() == (cmd == 'reload')
    calls = (lab/'calls').read_text().splitlines()
    assert calls.count('commit firewall') == 1
    assert calls.count('commit wireless') == int(case != 'absent')
    if case == 'late-show-fails':
        assert (lab/'late-failed').exists() == (src != base)
        assert calls.count('-q get wireless.radio1.hostapd_options') == 1
    if case == 'after-read' or case.startswith(('read-', 'burst-')):
        assert (lab/'inserted').exists(), case
        if '-list-' in case:
            # The other writer's value survives. The three managed items must
            # occur exactly once, in order, even after an intervening commit.
            assert radio.read_text() == stable.replace('keep=on', 'extra=1'), case
    if case in ('pending', 'after-read') or '-other-' in case:
        assert "option parallel '1'" in radio.read_text()
    trace = '\n'.join(x.read_text() for x in (lab/'trace').iterdir())
    renames = [c for c in trace.splitlines() if ' renameat(' in c and c.endswith(' = 0')]
    assert all(str(lab/'config')+'/' in c for c in renames)
    count = [len(calls), sum('/wireless"' in c for c in renames),
             len(re.findall(r' fsync\(\d+\) = 0', trace))]
    pending = {x.name: x.read_bytes() for x in (lab/'delta').iterdir() if x.stat().st_size}
    state = (radio.read_text(), f.read_text(), module.read_text(), pending)
    if case in ('commit-fails', 'pending-fails'):
        # Baseline leaves six redundant list deltas after the failed no-op.
        # A retry must converge; never lose a pre-existing, independent edit.
        if case == 'commit-fails' and src != base:
            assert not pending
        else:
            assert len(pending['wireless'].splitlines()) == 6 + int(case == 'pending-fails')
        subprocess.run([lab/'bin/uci', 'commit', 'wireless'], cwd=lab, env=dict(env, CASE='retry'),
                       check=True, timeout=10)
        assert not any(x.stat().st_size for x in (lab/'delta').iterdir())
        assert ("option parallel '1'" in radio.read_text()) == (case == 'pending-fails')
        state = state[:3] + (radio.read_text(),)
        if case == 'pending-fails':
            state += (pending,)
    return state, count


out = csv.writer(sys.stdout, lineterminator='\n')
out.writerow('uci case calls0 calls1 radio_publish0 radio_publish1 fsync0 fsync1 wireless_bytes sha256'.split())
for tag, binary in [('V', root/'sbin/uci'), ('C', root/'usr/libexec/owrt-stock/sbin/uci'), ('M', current)]:
    for case, w in scenarios():
        with tempfile.TemporaryDirectory() as a, tempfile.TemporaryDirectory() as b:
            before, x = execute(base, binary, case, w, Path(a))
            after, y = execute(new, binary, case, w, Path(b))
            assert before == after, (tag, case, before, after)
            if case in ('stable', 'reload', 'non-default', 'equals'):
                assert before[0] == w and x == [15, 1, 1] and y == [11, 0, 0], (tag, case, x, y)
            out.writerow([tag, case, *(v for pair in zip(x,y) for v in pair),
                          len(after[0]), hashlib.sha256(after[0].encode()).hexdigest()])
            sys.stdout.flush()

    # Keep the second read and normal exit but suppress repair. The negative
    # control must lose the managed tail, not just change a command count.
    check = 'if [ "$current" = 1 ] && ! p1l_tail_current "$rad5"; then'
    assert new.count(check) == 1
    broken = new.replace(check, check.replace('; then', ' && false; then'))
    for case in ('read-list-committed', 'burst-list-pending', 'burst-list-committed'):
        with tempfile.TemporaryDirectory() as d:
            try:
                execute(broken, binary, case, stable, Path(d))
            except AssertionError as error:
                assert error.args == (case,), error.args
                actual = (Path(d)/'config/wireless').read_text()
                assert 'extra=1' in actual and not any(v in actual for v in managed)
            else:
                raise AssertionError((tag, case, 'stale skip went undetected'))
