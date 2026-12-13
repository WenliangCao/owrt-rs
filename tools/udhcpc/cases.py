"""Synthetic RFC 5737 lease and callback corpus. All traffic stays in memory."""

from dataclasses import dataclass
from ipaddress import ip_address
from struct import pack

IP = "192.0.2.100"
SERVER = "192.0.2.1"
ALT = "198.51.100.1"
BASE = ("-f", "-i", "eth0.7")
NETIFD = ("-p", "/var/run/udhcpc-eth0.7.pid", "-s", "/lib/netifd/dhcp.script",
          "-f", "-t", "0", "-i", "eth0.7", "-x", "hostname:edge", "-V", "",
          "-x", "0x3d:ff0000000100030001020000000007", "-B", "-R",
          "-x", "0x3c:6f777274", "-O", "212", "-O", "121")
ACK = "D 0 0 D 1 0"
LEASE_LENGTHS = (30, 31, 59, 60, 61, 90, 120, 600, 3600, 86_400)


def addr(text):
    return ip_address(text).packed


def ui(value):
    return pack(">I", value)


def tlvs(fields):
    return b"".join(bytes((key, len(value))) + value for key, value in fields) + b"\xff"


def reply(kind=5, ip=IP, server=SERVER, lease=60, extra=(), *,
          file=b"", name=b"", bootstrap=False):
    data = bytearray(240)
    data[:3] = bytes((2, 1, 6))
    data[16:20] = addr(ip)
    if bootstrap:
        data[20:28] = addr("192.0.2.9") + addr("192.0.2.2")
    data[28:34] = bytes((2, 0, 0, 0, 0, 7))
    data[236:240] = bytes.fromhex("63825363")
    data[44:44+len(name)] = name
    data[108:108+len(file)] = file
    fields = [(53, bytes((kind,)))]
    if server is not None:
        fields.append((54, addr(server)))
    if lease is not None:
        fields.append((51, ui(lease)))
    return bytes(data) + tlvs(fields + list(extra))


RICH = [
    (1, addr("255.255.255.0")), (2, ui(2**32-3600)),
    (3, addr(SERVER) + addr(ALT)), (4, addr("192.0.2.5")),
    (6, addr("192.0.2.53")), (12, b"edge"), (15, b"example.test extra.test"),
    (28, addr("192.0.2.255")), (42, addr("192.0.2.123")), (56, b"lease granted"),
    (119, b"\x07example\x04test\0\x03lab\xc0\x00"),
    (121, b"\0" + addr(SERVER) + b"\x18\xc6\x33\x64" + addr("192.0.2.3")),
    (249, b"\x19" + addr("203.0.113.128") + addr("192.0.2.4")),
    (212, b"\0\x20" + addr("2001:db8::") + addr("192.0.2.6")),
    (6, addr("198.51.100.53")),
]
OTHER = [
    (9, addr(SERVER)), (13, b"\x01\x10"), (16, addr(ALT)), (17, b"/srv/boot"),
    (23, b"@"), (26, b"\x05\xdc"), (33, addr(ALT) + addr(SERVER)),
    (40, b"lab.test"), (41, addr(SERVER)), (44, addr(ALT)),
    (58, ui(28)), (59, ui(52)), (60, b"test"), (66, b"tftp.test"), (67, b"kernel"),
    (100, b"UTC0"), (101, b"Etc/UTC"), (120, b"\x01" + addr(ALT) + addr(SERVER)),
    (209, b"pxe.conf"), (210, b"pxe/"), (211, ui(100)), (252, b"http://test.invalid/"),
    (224, b"\x12\x34"), (225, b"\0\xfe\xff"), (224, b"\x56"),
]
OFFER = reply(2, lease=None)
RICH_ACK = reply(extra=RICH, name=b"boot", file=b"image", bootstrap=True)
BASIC = reply(extra=[(1, addr("255.255.255.0")), (3, addr(SERVER)), (6, addr("192.0.2.53"))])
HEAVY = reply(extra=[(code, b"\x07") for code in range(125, 205)])
NAK = reply(6, ip="0.0.0.0", lease=None)


@dataclass(frozen=True)
class Case:
    name: str
    steps: str = ACK
    args: tuple = BASE
    packets: tuple = (OFFER, BASIC)
    # Only for differences in waiting boundary, not in event projections.
    rust_steps: str = ""
    # Labels of specific projected deviations checked by the comparator.
    fresh: bool = False
    secs: bool = False
    status: int = 0

    def trace(self, rust=False):
        head = "".join(f"P {i} {p.hex()} " for i, p in enumerate(self.packets))
        return (head + (self.rust_steps if rust and self.rust_steps else self.steps) + "\n").encode()


def cases():
    yield Case("basic")
    yield Case("netifd", ACK + " B 4 1", NETIFD, (OFFER, RICH_ACK), fresh=True)
    yield Case("named-and-opaque", packets=(OFFER, reply(extra=OTHER)))
    yield Case("sip-domain", packets=(OFFER, reply(extra=[(120, b"\0\x03sip\x04test\0")])))
    yield Case("overload", packets=(OFFER, reply(
        extra=[(52, b"\3"), (6, addr(SERVER)), (119, b"\x03lab\x04test\0")],
        file=tlvs([(6, addr(ALT)), (119, b"\x03dev\xc0\x04")]),
        name=tlvs([(56, b"second field")]))))
    yield Case("unknown-80", packets=(OFFER, HEAVY))
    yield Case("no-server", packets=(reply(2, server=None), reply(server=None)))
    # A broadcast renewal is not yet a rebind. Keep the original three
    # rebind attempts / long-lease backoff even without a server address.
    for prefix, server in (("absent", None), ("zero", "0.0.0.0")):
        yield Case(f"{prefix}-id-usr1", ACK + " S 10 0 S 10 0 " + ACK,
                   packets=(reply(2, server=server, lease=None), reply(server=server)), fresh=True)
        for label, seconds, ticks in (("short", 60, 4), ("long", 3600, 3)):
            pair = (reply(2, server=server, lease=None), reply(server=server, lease=seconds))
            yield Case(f"{prefix}-id-{label}", ACK + " T" * ticks + " D 1 0",
                       packets=pair, fresh=True)
            # A local send error is immediate; do not charge a reply timeout.
            yield Case(f"{prefix}-id-{label}-send", ACK + " F" + " T" * (ticks-1) + " D 1 0",
                       packets=pair, fresh=True)
    yield Case("no-lease", ACK + " T D 1 0", packets=(OFFER, reply(lease=None)), fresh=True)
    yield Case("address-change", ACK + " T D 2 0 T D 2 0", BASE + ("-R",),
               (OFFER, BASIC, reply(ip="192.0.2.101")), fresh=True)
    yield Case("failed-callback-time", "D 0 0 H 4000 D 1 0 T D 1 0", fresh=True)
    yield Case("qR", args=BASE + ("-qR",))
    yield Case("background-on-success", args=("-ieth0.7",))
    yield Case("b-trumps-n", "T T T T " + ACK, BASE + ("-bn",), secs=True)
    yield Case("now", "T T", BASE + ("-n", "-t2", "-T2"), status=1)
    yield Case("select-timeout", "D 0 0 T T T", BASE + ("-n", "-t0"), status=1)
    yield Case("unlimited", "T " * 8 + ACK, BASE + ("-t0",))
    yield Case("discover-and-select-retry", "T D 0 0 T D 1 0")
    yield Case("renew-rebind", ACK + " T T T D 1 0", fresh=True)
    yield Case("renew-send-error", ACK + " F T D 1 0", fresh=True)
    yield Case("rebind-exhaustion", ACK + " T T T T T " + ACK, fresh=True)
    yield Case("long-lease", ACK + " T T T D 1 0", packets=(OFFER, reply(lease=3600)), fresh=True)
    yield Case("nak-after-offer", "D 0 0 D 2 0 " + ACK, BASE, (OFFER, BASIC, NAK),
               "D 0 0 D 2 0 T " + ACK)
    yield Case("nak-after-renew", ACK + " T D 2 0 " + ACK, BASE, (OFFER, BASIC, NAK),
               ACK + " T D 2 0 T " + ACK, fresh=True)
    yield Case("other-nak", "D 0 0 D 2 0 D 1 0",
               packets=(OFFER, BASIC, reply(6, "0.0.0.0", ALT, None)))
    yield Case("renew-requested", ACK + " S 10 1000 D 1 0", fresh=True)
    yield Case("early-renew-ignored", "S 10 1000 D 0 0 S 10 0 D 1 0")
    yield Case("second-renew", ACK + " S 10 0 S 10 0 " + ACK, fresh=True)
    yield Case("release-wake", ACK + " S 12 0 S 12 0 S 10 0 " + ACK)
    yield Case("release-at-exit", ACK + " S 15 5000", BASE + ("-R",), secs=True)
    yield Case("disable-vendor", args=BASE + ("-oC", "-V", "", "-O", "121", "-O0x77"))
    yield Case("long-cli", args=("--interface=eth0.7", "--foreground", "--broadcast",
                                 "--vendorclass=vendor", "--clientid-none", "--request=192.0.2.99",
                                 "--fqdn=edge.example.test", "--request-option=router",
                                 "--no-default-options", "--script=/opt/hook", "--release"))
    yield Case("custom-client", args=BASE + ("-C", "-x", "0x3d:01:02:03:04:05:06:07",
                                             "-x", "200:'hello world'", "-x", "hostname:edge",
                                             "-x", "hostname:ignored", "-x", "0x0c:41", "-R"))
    yield Case("numbered-not-list", args=BASE + ("-x6:c0000201", "-x6:c0000202"))
    yield Case("named-then-raw", args=BASE + ("-xdns:192.0.2.1", "-x6:c0000202"))
    yield Case("raw-then-named", args=BASE + ("-x6:c0000201", "-xdns:192.0.2.2"))
    yield Case("fqdn-first", args=BASE + ("-x81:68656c6c6f", "-Fhello.world"))
    yield Case("hex-single-digits", args=BASE + ("-x222:1:2:3:4", "-O010"))
    yield Case("zero-param", args=BASE + ("-o", "-O0", "-r0"))
    yield Case("two-route-pairs", args=BASE + (
        "-xroutes:192.0.2.0 192.0.2.1,198.51.100.0 198.51.100.1",))
    yield Case("vendor-order", args=BASE + ("-x", "vendor:extra", "-x", "lease:60"))
    yield Case("dns-lists", args=BASE + ("-x", "dns:192.0.2.3,192.0.2.4", "-x", "dns:192.0.2.5",
                                         "-x", "search:LAB.test,net.test", "-x", "sipsrv:host",
                                         "-x", "ip6rd:foo"))
    yield Case("numeric-options", args=BASE + ("-x", "timezone:-3600", "-x", "mtu:1492",
                                               "-x", "ipttl:64", "-x", "routes:192.0.2.0 192.0.2.1",
                                               "-x", "staticroutes:192.0.2.0/24 192.0.2.1"))
    yield Case("slack-80", packets=(OFFER, reply(extra=[(224, bytes(range(230))),
                                                         (225, bytes(range(110)))])))
    for prefix in range(33):
        dest = addr("198.51.100.128")
        route = bytes((prefix,)) + dest[:(prefix + 7) // 8] + addr(SERVER)
        yield Case(f"route-{prefix}", packets=(OFFER, reply(extra=[(121, route), (249, route)])))
    for length in LEASE_LENGTHS:
        yield Case(f"lease-{length}", ACK + " B 4 1", packets=(OFFER, reply(lease=length)), fresh=True)
    for count in (1, 2, 8, 24, 60):
        yield Case(f"concat-{count}", packets=(OFFER, reply(extra=[(224, bytes((i,)))
                                                                  for i in range(count)])))
