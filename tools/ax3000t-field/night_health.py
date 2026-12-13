"""Bounded macOS Wi-Fi sentinel. Output contains only results, never addresses."""
import argparse, datetime, pathlib, re, subprocess, time


def run(*cmd):
    try:
        result = subprocess.run(cmd, timeout=3, capture_output=True, text=True)
        return result.stdout if not result.returncode else ''
    except subprocess.TimeoutExpired:
        return ''


def field(text, key):
    match = re.search(rf'\b{key}:\s+(\S+)', text)
    return match[1] if match else ''


def monitor(router, site, slots, stop):
    wifi = re.search(r'Hardware Port: Wi-Fi\s+Device: (\S+)', run('networksetup', '-listallhardwareports'))[1]
    start = time.monotonic()
    print('slot,utc,elapsed_s,kind,ok,ms', flush=True)
    for i in range(slots):
        time.sleep(max(0, start + i*10 - time.monotonic()))
        if stop.exists():
            break
        route = run('route', '-n', 'get', 'default')
        if field(route, 'gateway') != router or field(route, 'interface') != wifi:
            raise SystemExit('route changed')
        for kind in (['lan'] if i % 6 else ['lan', 'dns', 'luci', 'v4', 'v6']):
            now = time.monotonic()
            utc = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='milliseconds')
            if kind == 'lan':
                match = re.search(r'time[=<]([\d.]+)', run('ping', '-c', '1', '-W', '1000', router))
                good = bool(match)
            elif kind == 'dns':
                good = bool(run('dig', '@'+router, '+time=2', '+tries=1', '+short', site, 'A').strip())
            else:
                local = kind == 'luci'
                url = 'http://'+router+'/cgi-bin/luci/' if local else 'https://'+site+'/'
                code = run('curl', '-q', '--noproxy', '*', '--interface', wifi, '-6' if kind=='v6' else '-4', '-s', '-o', '-' if local else '/dev/null', '-w', '%{http_code}', '--max-time', '2.5', url)
                good = (code.endswith(('403','200')) and 'LuCI' in code and 'password' in code) if local else code.startswith(('2', '3'))
            ms = match[1] if kind == 'lan' and good else round((time.monotonic()-now)*1000, 3)
            print(i, utc, round(now-start, 3), kind, int(good), ms, sep=',', flush=True)
            if kind == 'lan' and not good:
                raise SystemExit('heartbeat lost')


if __name__ == '__main__':
    p = argparse.ArgumentParser()
    p.add_argument('--approved', action='store_true', required=True)
    p.add_argument('router')
    p.add_argument('site')
    p.add_argument('slots', type=int)
    p.add_argument('stop', type=pathlib.Path)
    a = p.parse_args()
    if not 1 <= a.slots <= 8640:
        p.error('invalid duration')
    monitor(a.router, a.site, a.slots, a.stop)
