"""Exercise rpcd using ordinary read-only requests and a no-op reload helper."""
import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import time


def until(predicate, seconds=2):
    deadline = time.monotonic()+seconds
    while not predicate():
        if time.monotonic() > deadline:
            raise TimeoutError('fixture not ready')
        time.sleep(.005)


def start(*args):
    return sp.Popen(['chroot', '.', *args], stdout=sp.PIPE, stderr=sp.PIPE)


def request(obj, method, timeout=4, **params):
    return start('ubus', '-t', str(timeout), 'call', obj, method, json.dumps(params))


def finish(client):
    data, err = client.communicate(timeout=5)
    rc = client.returncode
    if rc:
        if data or b'Unknown error' not in err:
            raise RuntimeError((rc, err))
        return rc, None
    return 0, json.loads(data) if data else None


def call(key):
    obj, method, params = {
        'configs': ('uci', 'configs', {}),
        'reload': ('uci', 'reload_config', {}),
        'rc': ('rc', 'list', dict(name='demo', skip_running_check=True)),
        'hosts': ('luci-rpc', 'getHostHints', {}),
        'wifi': ('luci-rpc', 'getWirelessDevices', {}),
    }[key]
    before = time.monotonic_ns()
    rc, data = finish(request(obj, method, **params))
    elapsed = (time.monotonic_ns()-before)//1000
    print('call', key, rc, elapsed, json.dumps(data, separators=(',', ':')))
    return rc


def status(rpc):
    base = Path(f'/proc/{rpc.pid}')
    tids = list((base/'task').iterdir())
    try:
        children = sum(len((t/'children').read_text().split()) for t in tids)
    except FileNotFoundError:
        # A thread exited mid-sample. Retry a complete snapshot, never count
        # an unread child list as an empty one during the drain check.
        if rpc.poll() is not None:
            raise
        return None
    return len(list((base/'fd').iterdir())), len(tids), children


def held(kind):
    return list(Path('tmp').glob(f'hold.{kind}.*'))


def release(kind):
    for marker in held(kind):
        with marker.open('w') as f:
            print('release', file=f)


def stub(path, kind):
    path.write_text(f'''#!/bin/sh
START=12
STOP=20
USE_PROCD=1
set -eu
hold=/tmp/hold.{kind}.$$
mkfifo "$hold"
read -r word <"$hold"
rm "$hold"
echo {kind} >>/tmp/completed
''')
    path.chmod(0o755)


def main(side):
    if os.getpid() != 2 or os.environ.get('OWRT_BENCH_NAMESPACE') != '1' or side not in ('M','V'):
        sys.exit(125)
    print('side',side)
    sp.run(['chroot','.','/bin/sh','/tmp/inside.sh','check',side], check=True)
    Path('etc/init.d').mkdir()
    Path('etc/config/rpcd').touch()
    Path('etc/config/network').touch()
    Path('tmp/resolv.conf.d').mkdir()
    stub(Path('etc/init.d/demo'), 'worker')
    stub(Path('tmp/noop'), 'delayed')
    sp.run(['mount','--bind','tmp/noop','sbin/reload_config'], check=True)
    bus = start('/sbin/ubusd')
    until(lambda: Path('tmp/run/ubus/ubus.sock').exists())
    rpc = start('/sbin/rpcd' if side=='V' else '/tmp/test/rpcd-rs')
    net = start('/sbin/netifd','-S')
    until(lambda: b'network.wireless' in start('ubus','list').communicate(timeout=2)[0])
    for name,proc in [('bus',bus), ('net',net), ('rpc',rpc)]:
        print(name,hashlib.sha256(Path(f'/proc/{proc.pid}/exe').read_bytes()).hexdigest())
    for stage in ('base','delayed','seven','eight','drained','recovered'):
        print('stage',stage)
        if stage=='delayed':
            for _ in range(8):
                assert call('reload') == 0
            until(lambda: len(held('delayed'))==8, 4)
        if stage=='seven':
            clients = [request('rc','list',name='demo') for _ in range(7)]
            until(lambda: len(held('worker'))==7)
        if stage=='eight':
            clients.append(request('rc','list',name='demo'))
            until(lambda: len(held('worker'))==8)
            ninth = call('reload')
        if stage=='drained':
            release('worker')
            for client in clients:
                print('reply', *finish(client))
            until(lambda: len(held('delayed'))==8+(ninth==0), 4)
        if stage=='recovered':
            release('delayed')
            until(lambda: status(rpc)==base)
            assert call('reload') == 0
            until(lambda: len(held('delayed'))==1, 4)
            release('delayed')
            until(lambda: status(rpc)==base)
        for key in ('configs','rc','hosts','wifi','configs'):
            call(key)
        time.sleep(.02)
        print('state', *status(rpc), len(held('worker')),len(held('delayed')))
        if stage=='base':
            base=status(rpc)
    for action in ('cancel', 'reconnect'):
        print('stage',action)
        clients = [request('rc','list',timeout=1,name='demo') for _ in range(8)]
        until(lambda: len(held('worker')) == 8)
        if action == 'reconnect':
            bus.terminate()
            bus.wait(timeout=1)
            bus = start('/sbin/ubusd')
            until(lambda: {b'network.wireless', b'luci-rpc'} <=
                  set(start('ubus','list').communicate(timeout=2)[0].splitlines()))
            print('newbus', hashlib.sha256(Path(f'/proc/{bus.pid}/exe').read_bytes()).hexdigest())
        for client in clients:
            data, _ = client.communicate(timeout=2)
            print('exit', client.returncode, len(data))
        for key in ('configs','rc','hosts','wifi','configs'):
            call(key)
        print('state', *status(rpc),len(held('worker')),len(held('delayed')))
        release('worker')
        until(lambda: status(rpc)==base)
        print('stage',action+'-end')
        for key in ('configs','rc','hosts','wifi','configs'):
            call(key)
        time.sleep(.02)
        print('state',*status(rpc),len(held('worker')),len(held('delayed')))
    print('done',*sorted(Path('tmp/completed').read_text().split()))


if __name__ == '__main__':
    main(sys.argv[1])
