#!/usr/bin/env python3
"""D5. Run under ns_exec as PID 2 after night_lab.sh sets up the private root."""
import collections
import fcntl
import hashlib
import ipaddress
import os
from pathlib import Path
import selectors
import socket
import struct
import subprocess
import sys
import time


REVERSE = ipaddress.IPv4Address('192.0.2.10').reverse_pointer


def wire(name):
    return b''.join(bytes([len(x)]) + x.encode() for x in name.split('.')) + b'\0'


def unpack_name(packet, pos):
    parts, end = [], None
    for _ in range(64):
        size = packet[pos]
        pos += 1
        if size == 0:
            return '.'.join(parts).lower(), end or pos
        if size >= 192:
            end = end or pos + 1
            pos = (size & 63) * 256 + packet[pos]
        else:
            parts.append(packet[pos:pos + size].decode())
            pos += size
    raise ValueError('name too long')


def reply(query, generation):
    name, end = unpack_name(query, 12)
    qtype, qclass = struct.unpack_from('!HH', query, end)
    assert qclass == 1 and qtype in (1, 12)
    values = ([wire(x + '.test') for x in 'abc'] if qtype == 12
              else [bytes([192, 0, 2, generation])])
    head = query[:2] + struct.pack('!HHHHH', 0x8180, 1, len(values), 0, 0)
    body = b''.join(struct.pack('!HHHIH', 0xc00c, qtype, 1, 3, len(v)) + v for v in values)
    return name, head + query[12:end + 4] + body


def decode(question, packet):
    qname, qend = unpack_name(question, 12)
    name, pos = unpack_name(packet, 12)
    _, flags, count, answers = struct.unpack_from('!HHHH', packet)
    assert packet[:2] == question[:2] and flags & 0x8000 and not flags & 0x020f
    assert name == qname and count == 1 and packet[pos:pos + 4] == question[qend:qend + 4]
    pos += 4
    assert answers > 0
    values, ttls = [], []
    for _ in range(answers):
        owner, pos = unpack_name(packet, pos)
        typ, cls, ttl, size = struct.unpack_from('!HHIH', packet, pos)
        assert owner == name and cls == 1 and typ == struct.unpack_from('!H', question, qend)[0]
        pos += 10
        if typ == 1:
            assert size == 4 and packet[pos:pos + 3] == bytes([192, 0, 2])
            values.append(str(packet[pos + 3]))
        else:
            target, end = unpack_name(packet, pos)
            assert end == pos + size and target in ('a.test', 'b.test', 'c.test')
            values.append(target[0])
        ttls.append(ttl)
        pos += size
    assert (sorted(values) == list('abc') if typ == 12 else len(values) == 1)
    assert len(set(ttls)) == 1
    return ''.join(values), ttls[0]


def read_tcp(sock):
    size, = struct.unpack('!H', sock.recv(2, socket.MSG_WAITALL))
    message = sock.recv(size, socket.MSG_WAITALL)
    assert len(message) == size
    return message


def send_tcp(sock, data):
    sock.sendall(struct.pack('!H', len(data)) + data)


class Fixture:
    def __init__(self):
        self.io = selectors.DefaultSelector()
        self.calls = collections.Counter()
        self.drop = None
        self.epoch = 0
        self.sequence = 0
        for index in (0, 1):
            for kind in (socket.SOCK_DGRAM, socket.SOCK_STREAM):
                server = socket.socket(socket.AF_INET, kind)
                server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                server.bind(('127.0.0.1', 1153 + index))
                if kind == socket.SOCK_STREAM:
                    server.listen(4)
                self.io.register(server, selectors.EVENT_READ, index)

    def serve(self, sock, index):
        if sock.type == socket.SOCK_STREAM:
            peer, _ = sock.accept()
            peer.settimeout(1)
            question = read_tcp(peer)
            kind = 'tcp'
        else:
            question, addr = sock.recvfrom(4096)
            kind = 'udp'
        name, _ = unpack_name(question, 12)
        self.calls[name] += 1
        assert self.calls[name] < 40
        _, data = reply(question, self.calls[name])
        emit('up', self.sequence, kind, index, self.calls[name], int(index == self.drop),
             int((time.monotonic() - self.started) * 1_000_000))
        if kind == 'tcp':
            with peer:
                if index != self.drop:
                    send_tcp(peer, data)
        elif index != self.drop:
            sock.sendto(data, addr)

    def pump(self, budget):
        deadline = time.monotonic() + budget
        while time.monotonic() < deadline:
            for key, _ in self.io.select(max(0, deadline - time.monotonic())):
                if key.data == 'client':
                    return True
                self.serve(key.fileobj, key.data)
        return False

    def ask(self, label, name, tcp=False, settle=0.025):
        self.sequence += 1
        qtype = 12 if name.endswith('arpa') else 1
        request = (struct.pack('!HHHHHH', self.sequence, 0x100, 1, 0, 0, 0)
                   + wire(name) + struct.pack('!HH', qtype, 1))
        elapsed = int((time.time() - self.epoch) * 1000)
        self.started = time.monotonic()
        status, ttl = 'timeout', -1
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM if tcp else socket.SOCK_DGRAM) as sock:
            sock.settimeout(1.5)
            sock.connect(('127.0.0.1', 1053))
            self.io.register(sock, selectors.EVENT_READ, 'client')
            try:
                if tcp:
                    send_tcp(sock, request)
                else:
                    sock.send(request)
                if self.pump(1.5):
                    status, ttl = decode(request, read_tcp(sock) if tcp else sock.recv(4096))
            except (AssertionError, OSError, ValueError, IndexError, struct.error):
                status = 'error'
            finally:
                self.io.unregister(sock)
            us = int((time.monotonic() - self.started) * 1_000_000)
        self.pump(settle)
        emit('ask', self.sequence, label, 'tcp' if tcp else 'udp', elapsed, status, ttl, us, self.calls[name])

    def run(self, mode):
        if mode.startswith('ptr'):
            self.epoch = int(time.time())
            for i in range(5):
                self.ask('ptr', REVERSE, tcp=i % 2 == 1)
            return
        self.epoch = int(time.time()) + 1
        self.pump(self.epoch + 0.10 - time.time())
        if mode == 'dump':
            for _ in range(384):
                self.ask('backlog', 'local.test', settle=0)
            self.ask('last', 'local.test', tcp=True)
            return
        if mode.startswith('warm'):
            self.drop = 1
            self.ask('prime', 'prime.test')
            self.drop = 0
            for i in range(3):
                self.ask('switch', f'switch{i}.test')
            self.drop = None
            self.ask('recovered', 'next.test')
            return
        if mode.startswith('drop'):
            self.drop = int(mode[-1])
            for i in range(3):
                self.ask('drop', f'drop{i}.test')
            self.drop = None
            self.ask('recovered', 'next.test')
            return
        for name, tcp in [('first.test', False), ('second.test', True)]:
            self.ask('cold', name, tcp)
            self.ask('hot', name, not tcp)
        for i in range(5):
            self.ask('ptr', '11.2.0.192.in-addr.arpa', tcp=i % 2 == 1)
        for sec in [2, 3, 4]:
            self.pump(self.epoch + sec + 0.12 - time.time())
            self.ask('first', 'first.test')
            self.ask('second', 'second.test', tcp=True)
            self.ask('ptr', '11.2.0.192.in-addr.arpa')


def emit(*fields):
    print(*fields, flush=True)


def main(root, variant):
    if (os.getpid() != 2 or os.getenv('OWRT_BENCH_NAMESPACE') != '1'
            or socket.if_nameindex() != [(1, 'lo')] or not (root / 'proc/kmsg').is_fifo()
            or (root / 'dev/watchdog').exists() or any((root / 'etc/config').iterdir())):
        sys.exit(125)
    subprocess.run(['ip', 'link', 'set', 'lo', 'up'], check=True)
    worker = {'V': '/usr/sbin/dnsmasq', 'H': '/tmp/test/frozen', 'M': '/tmp/test/dnsmasq-rs',
              'T': '/usr/libexec/owrt-stock/usr/sbin/dnsmasq'}[variant]
    if os.getenv('D5_PTR') == '1':
        modes = [f'ptr{i}' for i in range(12)]
    elif variant == 'T':
        modes = ('off', 'warm-off')
    elif os.getenv('D5_WARM') == '1':
        modes = ('warm-off', 'warm-on')
    else:
        modes = ('off', 'on', 'drop0', 'drop1', 'dump')
    for mode in modes:
        args = ['chroot', str(root), worker, '-k', '--conf-file=/dev/null', '--user=', '--group=',
                '--listen-address=127.0.0.1', '--bind-interfaces', '--pid-file=', '--log-facility=/tmp/' + mode,
                '--port=1053', '--no-resolv', '--no-hosts', '--server=127.0.0.1#1153']
        if mode.startswith(('drop', 'warm')):
            args.append('--server=127.0.0.1#1154')
        if mode == 'dump':
            fifo = root / 'tmp/diag'
            os.mkfifo(fifo)
            fd = os.open(fifo, os.O_RDONLY | os.O_NONBLOCK)
            capacity = fcntl.fcntl(fd, fcntl.F_SETPIPE_SZ, 4096)
            args.extend(['--dumpfile=/tmp/diag', '--dumpmask=3', '--address=/local.test/192.0.2.10'])
        with subprocess.Popen(args, env=dict(os.environ, OWRT_DNSMASQ_RESILIENCE='0' if mode.endswith('off') or mode.startswith('ptr') else '1')) as proc:
            try:
                time.sleep(0.4)
                assert proc.poll() is None
                digest = hashlib.sha256(Path(f'/proc/{proc.pid}/exe').read_bytes()).hexdigest()
                emit('start', mode, digest)
                fixture = Fixture()
                fixture.run(mode)
                for key in list(fixture.io.get_map().values()):
                    key.fileobj.close()
                fixture.io.close()
            finally:
                before = time.monotonic()
                proc.terminate()
                try:
                    proc.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
                emit('stop', mode, proc.returncode, int((time.monotonic() - before) * 1_000_000))
        if mode == 'dump':
            emit('fifo', capacity, len(os.read(fd, capacity)), (root / 'tmp/dump').read_bytes().count(b'failed to write packet dump'))
            os.close(fd)


if __name__ == '__main__':
    main(Path(sys.argv[1]), sys.argv[2])
