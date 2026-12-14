"""Private, bounded loopback fixture shared by parity and measurement.

The HTTPS tunnel terminates on this same test server. It never dials or
forwards to a supplied destination. One connection handles one request.
"""

from contextlib import contextmanager
from dataclasses import dataclass
import io
import ipaddress
from pathlib import Path
import socket
import socketserver
import ssl
import subprocess as sp
import threading
import traceback


def require(condition, reason):
    if not condition:
        raise AssertionError(reason)


@dataclass
class Seen:
    method: bytes
    path: bytes
    fields: list
    body: bytes

    def get(self, name):
        return next((v for k, v in self.fields if k.lower() == name.lower()), None)


def receive(reader):
    row = reader.readline(131072)
    if not row:
        return None
    method, path, version = row.rstrip(b"\r\n").split(b" ")
    require(version == b"HTTP/1.1", "request version")
    fields = []
    for _ in range(512):
        line = reader.readline(131072)
        if line == b"\r\n":
            break
        if not line:
            return None  # preflight/cancellation
        key, value = line[:-2].split(b":", 1)
        fields.append((key, value.strip()))
    else:
        raise ValueError("unbounded fixture headers")
    request = Seen(method, path, fields, b"")
    if request.get(b"Transfer-Encoding") == b"chunked":
        body = io.BytesIO()
        while True:
            length = reader.readline(32)
            if not length:
                return None
            n = int(length, 16)
            require(0 <= n <= (16 << 20) - body.tell(), "fixture body bound")
            body.write(reader.read(n))
            require(reader.read(2) == b"\r\n", "request chunk terminator")
            if n == 0:
                break
        request.body = body.getvalue()
    return request


def reply(data=b"ok", code=200, fields=b"", head=False):
    return (
        b"HTTP/1.1 %d Reply\r\n" % code
        + fields
        + b"Content-Length: %d\r\nConnection: close\r\n\r\n" % len(data)
        + (b"" if head else data)
    )


class Handler(socketserver.BaseRequestHandler):
    def handle(self):
        srv = self.server
        require(ipaddress.ip_address(self.client_address[0]).is_loopback, "loopback only")
        peer = self.request
        peer.settimeout(8)
        try:
            if srv.tls:
                peer = srv.tls.wrap_socket(peer, server_side=True)
            with peer.makefile("rb") as reader:
                req = receive(reader)
            if req is None:
                return
            srv.log.append(req)
            if req.method == b"CONNECT" and srv.tunnel:
                peer.sendall(b"HTTP/1.1 200 Connection established\r\n\r\n")
                if srv.tls:  # TLS over TLS via socketpair, not a forwarder
                    inside, relay = socket.socketpair()
                    inside.settimeout(8)
                    relay.settimeout(8)

                    # Only this thread ever touches the outer SSLSocket.
                    def nested():
                        try:
                            with srv.tunnel.wrap_socket(inside, server_side=True) as conn:
                                self.respond_inside(conn)
                        except OSError:
                            return
                        except Exception:
                            srv.errors.append(traceback.format_exc())

                    from select import select

                    worker = threading.Thread(target=nested, daemon=True)
                    worker.start()
                    with relay:
                        while True:
                            ready = (
                                [peer] if peer.pending() else select([peer, relay], [], [], 8)[0]
                            )
                            if not ready:
                                raise TimeoutError("nested tunnel idle")
                            for source in ready:
                                data = source.recv(65536)
                                if not data:
                                    return
                                (peer if source is relay else relay).sendall(data)
                else:
                    peer = srv.tunnel.wrap_socket(peer, server_side=True)
                    self.respond_inside(peer)
                return
            self.respond(peer, req)
            if isinstance(peer, ssl.SSLSocket):
                # Explicit close_notify: the OpenSSL control reports an abrupt
                # fixture EOF as a transport failure even after a complete body.
                try:
                    peer.settimeout(2)
                    peer.unwrap().close()
                except OSError:
                    pass
        except (BrokenPipeError, ConnectionResetError, ssl.SSLError):
            pass  # early close and certificate rejection have client assertions
        finally:
            peer.close()

    def respond_inside(self, peer):
        with peer.makefile("rb") as reader:
            request = receive(reader)
        if request is not None:
            self.server.log.append(request)
            self.respond(peer, request)

    def respond(self, peer, request):
        result = self.server.route(request)
        if callable(result):
            result(peer)
        else:
            peer.sendall(result)


class Local(socketserver.ThreadingTCPServer):
    daemon_threads = True

    def handle_error(self, request, client_address):
        self.errors.append(traceback.format_exc())


@contextmanager
def serve(route, tls=None, tunnel=None, ipv6=False):
    class Family(Local):
        address_family = socket.AF_INET6 if ipv6 else socket.AF_INET

    with Family(("::1" if ipv6 else "127.0.0.1", 0), Handler) as srv:
        srv.tls, srv.tunnel, srv.route = tls, tunnel, route
        srv.log, srv.errors = [], []
        srv.port = srv.server_address[1]
        srv.authority = ("[::1]" if ipv6 else "127.0.0.1") + f":{srv.port}"
        srv.base = ("https://" if tls else "http://") + srv.authority
        thread = threading.Thread(target=srv.serve_forever, args=(0.02,), daemon=True)
        thread.start()
        try:
            yield srv
        finally:
            srv.shutdown()
            thread.join()
            require(not srv.errors, str(srv.errors))


def certificates(root: Path):
    """Ephemeral local CA, intermediate and DNS-only leaf. Never archived."""
    root.mkdir()

    def openssl(*args):
        sp.run(["openssl", *args], cwd=root, stdout=sp.DEVNULL, stderr=sp.PIPE, check=True)

    def issue(name, issuer, extensions, days="2"):
        openssl(
            "req",
            "-new",
            "-nodes",
            "-newkey",
            "rsa:2048",
            "-keyout",
            name + ".key",
            "-out",
            name + ".csr",
            "-subj",
            "/CN=" + name,
        )
        (root / "ext").write_text(extensions + "\n")
        openssl(
            "x509",
            "-req",
            "-in",
            name + ".csr",
            "-CA",
            issuer + ".crt",
            "-CAkey",
            issuer + ".key",
            "-CAcreateserial",
            "-out",
            name + ".crt",
            *(
                ["-not_before", "20200101000000Z", "-not_after", "20200102000000Z"]
                if days == "-1"
                else ["-days", days]
            ),
            "-sha256",
            "-extfile",
            "ext",
        )

    openssl(
        "req",
        "-x509",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-keyout",
        "ca.key",
        "-days",
        "2",
        "-subj",
        "/CN=OWRT Offline Test Root",
        "-out",
        "ca.crt",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
        "-addext",
        "keyUsage=critical,keyCertSign,cRLSign",
    )
    openssl("x509", "-in", "ca.crt", "-outform", "DER", "-out", "ca.der")
    issue(
        "intermediate",
        "ca",
        "basicConstraints=critical,CA:TRUE,pathlen:0\nkeyUsage=critical,keyCertSign,cRLSign",
    )
    names = (
        "basicConstraints=critical,CA:FALSE\nsubjectAltName=DNS:localhost\n"
        "keyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth"
    )
    issue("leaf", "intermediate", names)
    issue("expired", "intermediate", names, "-1")

    def context(name, chain=True):
        pem = (root / f"{name}.crt").read_bytes()
        if chain:
            pem += (root / "intermediate.crt").read_bytes()
        (root / "chain.crt").write_bytes(pem)
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(root / "chain.crt", root / (name + ".key"))
        return ctx

    return context("leaf"), context("expired"), context("leaf", False)
