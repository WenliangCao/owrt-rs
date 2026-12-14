#!/usr/bin/env python3
"""Export synthetic results from the archived Oracle study. No command lines or packet data."""
import json
import re
import sys
from pathlib import Path


def fields(data, key):
    return [line.split()[1:] for line in data.splitlines() if line.startswith(key + ' ')]


def digits(data, key):
    return [list(map(int, row)) for row in fields(data, key)]


def identities(data):
    return re.findall(r'^([0-9a-f]{64})  (?:/proc/\d+/exe|/lib/netifd/dhcp.script)$', data, re.M)


def bus(data):
    steps = []
    for part in re.split(r'^step ', data, flags=re.M)[1:]:
        step, start = part.splitlines()[0].split()
        done = fields(part, 'delivered')
        elapsed = round((float(done[0][1]) - float(start)) * 1000) if done else None
        processes = [[int(pid), digest, int(fd), int(rss)] for pid, digest, fd, rss in fields(part, 'proc')]
        steps.append(dict(step=int(step), ms=elapsed, proc=processes, objects=fields(part, 'objects'),
                          status=digits(part, 'status'), missed=[part.count('early-mismatch'), part.count('late-mismatch')]))
    return dict(steps=steps, modes=re.findall(r'^(d[rwx-]{9}) .* /tmp/run(?:/ubus)?$', data, re.M),
                cmp=data.count('differ: char 19, line 4'))


def subscription(data):
    steps = []
    for part in re.split(r'^step ', data, flags=re.M)[1:]:
        events = []
        for line in part.splitlines():
            match = re.match(r'^(->|<-) ([0-9a-f]+) .*invoke: .*"method":"(interface.down|interface.update|dump)"', line)
            if match and ((match[1] == '->') != (match[3] == 'dump')):
                events.append((match[2], match[3].split('.')[-1]))
        steps.append(dict(step=int(part.splitlines()[0]), ids=identities(part), state=fields(part, 'state'),
                          peers=len(set(x for x, _ in events)), events=[x for _, x in events]))
    return steps


def slow(data):
    return dict(ids=identities(data), stages=[dict(mode=part.splitlines()[0], before=digits(part, 'baseline'),
               after=digits(part, 'restored'), active=digits(part, 'active'), seen=digits(part, 'seen'))
               for part in re.split(r'^mode ', data, flags=re.M)[1:]])


def dns(data):
    stages = []
    for part in re.split(r'^start ', data, flags=re.M)[1:]:
        mode, digest = part.splitlines()[0].split()
        stage = dict(mode=mode, sha=digest, stop=fields(part, 'stop')[0], fifo=digits(part, 'fifo'), up=[], ask=[])
        for seq, kind, server, generation, drop, us in fields(part, 'up'):
            stage['up'].append([int(seq), kind, int(server), int(generation), int(drop), int(us)])
        for seq, label, kind, ms, value, ttl, us, count in fields(part, 'ask'):
            stage['ask'].append([int(seq), label, kind, int(ms), value, int(ttl), int(us), int(count)])
        stages.append(stage)
    return stages


def export(root):
    for file in sorted(root.rglob('*.rc')):
        path = file.with_suffix('')
        name = path.name
        data = path.read_text()
        if name.startswith(('u3', 'cycle', 'normal', 'mask', 'trace')):
            rows = bus(data)
        elif name.startswith(('pool', 'sub')):
            rows = subscription(data)
        elif name.startswith('slow'):
            rows = slow(data)
        elif name.startswith(('lease', 'pilot', 'fixed')):
            rows = dict(ids=identities(data), samples=fields(data, 'result'),
                        lifetime=[int(x) for x in re.findall(r'lease time (\d+)', data)],
                        generations=len(set(re.findall(r'^[a-f0-9]{64}  /proc/(\d+)/exe$', data, re.M))))
        else:
            assert name.startswith(('ptr', 'warm', 'second', 'd5'))
            rows = dns(data)
        yield dict(run=path.relative_to(root).as_posix(), rc=int(file.read_text()), data=rows)
    logs = (root / 'logd.trace').read_text()
    syslog = (root / 'odhcpd.trace').read_text().split('execve(')[1:]
    blocks = (root / 'slow.trace').read_text().splitlines()
    assert len(blocks) == 8 and all('EAGAIN' in blocks[i] for i in (2, 6))
    yield dict(run='syscalls', data=dict(elf=dict(x.split() for x in (root / 'elf-types').read_text().splitlines()),
               denied=logs.count('EACCES'),
               syslog=[[int('odhcpd-rs' in s), int('"-f"' in s), s.count('sun_path="/dev/log"')] for s in syslog],
               blocked={blocks[i]: int(blocks[i+3]) for i in (0, 4)}))


if __name__ == '__main__':
    for row in export(Path(sys.argv[1])):
        print(json.dumps(row, separators=(',', ':')))
