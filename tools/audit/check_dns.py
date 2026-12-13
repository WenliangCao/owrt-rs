"""Check C RR filters, TCP reply policy and DHCP files; compare UDP events with released Rust.

Usage: python3 tools/audit/check_dns.py DNSMASQ_REFERENCE NEW_OUTPUT
Use build_reference.sh output. SDK support sources default to its parent directory.
"""
import argparse
import hashlib
import itertools
import os
from pathlib import Path
import shutil
import struct
import subprocess as sp
import sys

from offline import HERE, cargo, snapshot

sys.path.insert(0, str(HERE.parent / "dnsmasq"))
import c_cache_diff as reference


def install_events(crate):
    # Mount a child in both archives, without changing the daemon's API.
    src = crate / "src/dns"
    shutil.copy(HERE / "dns_event_probe.rs", src)
    with (src / "daemon.rs").open("a") as f:
        f.write('\n#[path = "dns_event_probe.rs"] pub mod audit;\n')
    (crate / "examples").mkdir(exist_ok=True)
    for name in ("dns_event_time", "dns_event_heap"):
        shutil.copy(HERE / f"{name}.rs", crate / "examples")


def records():
    """IN A + optional CNAME, additional mixed records for an ANY question.
    Include owners pointing into an earlier answer and an additional owner
    pointing into the authority RDATA, so elision must either relocate the
    retained pointer or preserve a whole answer, not just adjust counts.
    """
    name = b"\x05reply\x04test\0"
    qptr = b"\xc0\x0c"

    def rr(owner, kind, body, cls=1):
        return owner + struct.pack("!HHIH", kind, cls, 60, len(body)) + body

    def word(n):
        return struct.pack("!H", n)

    def ptr(n):
        return word(n | 0xc000)

    for qtype, owner, count, cname, opt in itertools.product(
            (1, 255), (name, qptr), (1, 4, 20), (False, True), (False, True)):
        q = name + word(qtype) + word(1)
        answers = []
        if cname:
            target = b"\x05alias\x04test\0"
            ans = rr(owner, 5, target)
            owner = ptr(12 + len(q) + len(ans) - len(target))
            answers.append(ans)
        answers += [rr(owner, 1, bytes([192, 0, 2, i])) for i in range(1, count + 1)]
        if qtype == 255:
            answers += [
                rr(owner, 28, bytes(15) + b"\1"),
                rr(owner, 16, b"\x03abc"),
                rr(owner, 15, word(1) + qptr),
            ]
        authority = rr(b"\xc0\x12", 2, b"\x02ns\xc0\x12")
        start = 12 + len(q) + sum(map(len, answers))
        extra = rr(ptr(start + len(authority) - 5), 1, b"\xc0\x00\x02\x32")
        if opt:
            extra += b"\0" + word(41) + word(1232) + bytes(6)
        header = struct.pack("!6H", 18, 0x8180, 1, len(answers), 1, 1 + opt)
        packet = header + q + b"".join(answers) + authority + extra
        for kind in (0, 1, 28, 5, 15, 16, 2, 255):
            yield word(kind) + word(len(packet)) + packet


def build_drivers(ref, out, support):
    """Link the TCP policy and local DHCP file drivers. Neither starts a listener."""
    src = ref / "dnsmasq"
    text = (src / "forward.c").read_text()

    def extract(start, stop):
        i = text.index(start)
        return text[i:text.index("\n" + stop, i)]

    inc = extract("static int domain_no_rebind(", "static void forward_query(")
    inc += extract("static size_t process_reply(", "#ifdef HAVE_DNSSEC\nstatic void dnssec_validate(")
    (out / "tcp-caller-exact.inc").write_text(inc)
    path = out / "tcp_caller_driver.c"
    shutil.copy(HERE.parent / "dnsmasq" / path.name, path)
    if not os.environ.get("CARGO_BUILD_TARGET"):
        reference.build_c(ref, str(path), out)
        reference.build_c(ref, str(HERE / "dhcp.c"), out)
        return

    # process_reply also links doctor and ubus callbacks, though no subscriber
    # is installed. Link the real sources, not empty callbacks or host objects.
    parts = [support / "ubus" / f"libubus{s}.c" for s in ("", "-io", "-obj", "-sub", "-req", "-acl")]
    parts += [support / "libubox" / f"{s}.c" for s in
              ("avl", "avl-cmp", "blob", "blobmsg", "uloop", "usock", "utils", "safe_list")]
    digest = hashlib.sha256(b"".join(p.read_bytes() for p in parts)).hexdigest()
    if digest != "c79e80035647ebe7949728362e31e2c686c01d5150e83ffa7f0d638810ddcf66":
        raise ValueError("unexpected SDK support sources")
    for driver in (path, HERE / "dhcp.c"):
        sp.run([os.environ["CC_aarch64_unknown_linux_musl"], *reference.c_flags(ref),
                "-ffunction-sections", "-fdata-sections", "-DUBUS_MAX_MSGLEN=1048576",
                '-DUBUS_UNIX_SOCKET="/var/run/ubus/ubus.sock"', f"-I{src}", f"-I{ref / 'deps/include'}",
                driver, *sorted(out.glob("*.o")), *parts, "-static", "-Wl,--gc-sections",
                "-o", out / driver.stem], check=True)


def tcp_rows():
    # docs-only addresses. The case, ID, DO/CD flags and lengths are compared
    # in the raw packet, not via semantic normalization.
    def opt(ttl):
        return struct.pack("!BHHIH", 0, 41, 4096, ttl, 0)

    def rr(kind, data, offset=12):
        return struct.pack("!HHHIH", 0xc000 | offset, kind, 1, 45, len(data)) + data

    for i, (request_flags, edns, extra, response) in enumerate(itertools.product(
            (0x0100, 0x0110), (None, 0, 0x8000), (False, True),
            ("A", "AAAA", "alias", "TC", "NX", "error", "trailing", "miss"))):
        label = f"reply{i}".encode()
        name = bytes([len(label)]) + label + b"\x04TeSt\0"
        kind = 28 if response == "AAAA" else 1
        question = name + struct.pack("!HH", kind, 1)
        req = struct.pack("!6H", 0x700 + i, request_flags, 1, 0, 0, edns is not None)
        req += question + (opt(edns) if edns is not None else b"")
        flags = {"TC": 0x200, "NX": 3, "error": 2}.get(response, 0)
        answer = b""
        count = 0
        if response not in ("NX", "error"):
            addr = bytes.fromhex("20010db8000000000000000000000002") if kind == 28 else b"\xc0\0\x02\x01"
            offset = 12
            if response == "alias":
                target = b"\x05Alias\x04tEst\0"
                answer = rr(5, target)
                offset += len(question) + len(answer) - len(target)
                count += 1
            if response == "miss":
                addr = b"\xc6\x33\x64\x0e"
            answer += rr(kind, addr, offset)
            count += 1
        reply = struct.pack("!6H", 0x930 + i, 0x8530 | flags, 1, count, 0, extra)
        reply += question + answer + (opt(0) if extra else b"")
        if response == "trailing":
            reply += bytes(8)
        yield f"P 1232 0 {req.hex()} {reply.hex()}\n"


def check_tcp(out, runner, examples, label):
    rows = list(tcp_rows())
    if len(rows) != 96 or len(set(rows)) != len(rows):
        raise ValueError("incomplete TCP input matrix")
    payload = "".join(rows).encode()
    count = 0
    for i, settings in enumerate([
        (), ("filter-A",), ("filter-AAAA",), ("proxy-dnssec",),
        ("alias=192.0.2.1,198.51.100.42",), ("bogus-nxdomain=192.0.2.0/24",),
        ("stop-dns-rebind",), ("stop-dns-rebind", "rebind-domain-ok=Test"),
        ("stop-dns-rebind", "bogus-nxdomain=192.0.2.0/24", "filter-A"),
    ]):
        c = [out / "tcp_caller_driver", "-C", "/dev/null", "--no-hosts", "--no-resolv",
             "--log-facility=-", *("--" + s for s in settings)]
        rust = [examples / "dns_tcp", *settings]
        def run(cmd):
            return sp.run([*runner, *cmd], input=payload, capture_output=True, check=True,
                          timeout=60).stdout.splitlines()
        expected, actual = run(c), run(rust)
        if len(expected) != len(rows) or len(actual) != len(rows):
            raise ValueError("truncated TCP transcript")
        for case, (before, after) in enumerate(zip(expected, actual)):
            packet = bytes.fromhex(before.decode())
            if before != after or len(packet) < 12:
                raise ValueError((label, i, settings, case, before, after))
            # The first case is an untruncated A answer, without OPT or
            # request CD. Require the selected policies to have actually run.
            if case == 0:
                ident, flags, qd, an, ns, ar = struct.unpack_from("!6H", packet)
                bogus = "bogus-nxdomain=192.0.2.0/24" in settings
                blocked = "stop-dns-rebind" in settings and "rebind-domain-ok=Test" not in settings
                keep = not (bogus or blocked or "filter-A" in settings)
                if (ident, flags & 15, qd, an, ns, ar) != (0x930, 3 if bogus else 0, 1, keep, 0, 0):
                    raise ValueError(("TCP policy", settings, packet.hex()))
                if bool(flags & 0x20) != ("proxy-dnssec" in settings):
                    raise ValueError(("TCP AD", settings))
                alias = "alias=192.0.2.1,198.51.100.42" in settings
                if keep and packet[-4:] != (b"\xc6\x33\x64\x2a" if alias else b"\xc0\0\x02\x01"):
                    raise ValueError(("TCP address", settings))
            count += 1
    return count


def install_dhcp(crate):
    # Add access only in the disposable crate, to include the same pre-load
    # selection and post-load replacement as the daemon. No socket setup.
    daemon = (crate / "src/dhcp/daemon.rs").read_text()
    start = "files.begin_reload(&self.file_bank_base(current))"
    if "files.reload_from(self.ethers.file_bank_base" in daemon:
        start = "files.reload_from(self.file_bank_base(current))"
    elif "files.begin_reload(&self.ethers.file_bank_base" not in daemon:
        raise ValueError("unexpected DHCP owner")
    path = crate / "src/config/ethers.rs"
    source = path.read_text()
    boundary = "#[cfg(test)]\nmod tests {"
    if source.count(boundary) != 1:
        raise ValueError("ambiguous Ethers test module")
    access = """
impl Ethers {
    pub fn audit_begin(&self, files: &mut crate::dhcp::files_runtime::DhcpFiles,
                       current: &[HostConfig]) -> bool { """ + start + """ }
    pub fn audit_install(&mut self, rows: Vec<HostConfig>, current: &[HostConfig]) {
        self.replace_file_bank(rows, current)
    }
}
"""
    path.write_text(source.replace(boundary, access + "\n" + boundary))
    examples = crate / "examples"
    (examples / "dhcp_cases").mkdir(parents=True)
    shutil.copyfile(HERE / "dhcp_cases.rs", examples / "dhcp_cases/mod.rs")
    for src in ("dhcp_time.rs", "dhcp_heap.rs"):
        shutil.copyfile(HERE / src, examples / src)


def check_dhcp(out, runner, examples, label):
    """Same inputs in a private directory. Compare values/order and error positions."""
    work = out / ("files-" + label)
    work.mkdir()
    samples = 0
    sizes = (0, 1, 6, 7, 8, 9, 11, 31, 64, 127, 150, 255, 256, 257, 1024)
    for n, inline in itertools.product(sizes, (0, 1)):
        # Start with .253 either in main config or as the first file row. This
        # exercises both sides of promotion from a short scan; repeat this IP
        # after n valid rows. End the final row without a newline.
        lease_count = min(n, 150)
        hosts = [] if inline else ["main,192.0.2.253"]
        hosts.extend(f"h{i},10.0.{i // 250}.{i % 250 + 1}" for i in range(n))
        k = len(hosts)
        hosts += ["base,192.0.2.253,192.0.2.1", "first,192.0.2.1,192.0.2.2",
                  "dup,192.0.2.3,192.0.2.2", "second,192.0.2.3", "third,192.0.2.1"]
        (work / "hosts").write_text("\n".join(hosts))
        (work / "opts").write_text("\n".join(f"option:domain-name,d{i}.test" for i in range(n)))
        for extra in (0, 1):
            def run(binary):
                return sp.run([*runner, binary, str(lease_count), str(extra), str(inline)],
                              cwd=work, check=True, timeout=30, capture_output=True,
                              env=dict(os.environ, LC_ALL="C"))
            c, rust = run(out / "dhcp"), run(examples / "dhcp_time")
            extensions = extra * ((lease_count + 1) // 2 + (lease_count + 2) // 3)
            count = 2 * (n + 4 + n) + lease_count + extensions
            if len(c.stdout.splitlines()) != count or c.stdout != rust.stdout:
                raise ValueError(("bank/lease output", label, n, inline, extra))
            # Compare class and source line; do not equate the original C
            # diagnostic spelling with Rust or mask extra errors.
            expected = [f"duplicate dhcp-host IP address 192.0.2.253 at line {k + 1} of hosts",
                        f"duplicate dhcp-host IP address 192.0.2.2 at line {k + 3} of hosts",
                        "read hosts", "read opts"]
            if [s.split("]: ", 1)[-1] for s in c.stderr.decode().splitlines()] != 2 * expected:
                raise ValueError(("C messages", n, inline, c.stderr))
            expected = [f"hosts:{line}: duplicate DHCP host IPv4 address" for line in (k + 1, k + 3)]
            if rust.stderr.decode().splitlines() != 2 * (expected + ["read hosts", "read opts"]):
                raise ValueError(("Rust messages", n, inline, rust.stderr))
            samples += 1
    return samples


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("reference", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--candidate", default="HEAD")
    p.add_argument("--support-sources", type=Path, help="SDK source directory with ubus and libubox")
    args = p.parse_args()
    ref, out = args.reference.resolve(), args.output.resolve()
    out.mkdir()
    hashes = {
        **reference.SOURCES,
        "lease.c": "4260039af27b40084cbe6dbbae2bb9417fa3a91806ea53f3f6bdd20234cad763",
        "inotify.c": "6a5b0239b9c9fbb1ca0bf638e18efd32914c88d4899602c030b23cf8221b96a7",
        "forward.c": "ac05784d4233ed10bd166da5fe91e464afecf2883d3c2a0063305d3e81692f95",
        "ubus.c": "b3b50a4c9146de991f1eed49ee07ee3b76f5296b0118c66ca232f9437babd479",
        "edns0.c": "420a55386ee3d41cef391b6443f735b18f7f205bf5c6d24cea6d28d5f2b55ed2",
        "option.c": "bdcd4c532b66560fb2b197470fe7ebbfe387d4ab3cd5372932591ce260e30bed",
        "rrfilter.c": "38f4c92a5529cf45c8011d35876214fc0a5a09b9d840c435f617f42a9e7d364d",
        "util.c": "33920165ef3e92f65d1cab75fe8da7772ad7389b37da79ba881957080f12f973",
    }
    for file, sha in hashes.items():
        if hashlib.sha256((ref / "dnsmasq" / file).read_bytes()).hexdigest() != sha:
            raise ValueError(file)
    target = os.environ.get("CARGO_BUILD_TARGET", "")
    runner = []
    driver = str(HERE / "dns_filter.c")
    if target:
        if target != "aarch64-unknown-linux-musl":
            raise ValueError(target)
        runner = [os.environ["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER"]]
        reference.build_sdk(ref, [driver], out)
    else:
        reference.build_c(ref, driver, out)
    build_drivers(ref, out, args.support_sources or ref.parent)
    cases = list(records())
    data = b"".join(cases)

    def run(exe):
        result = sp.check_output([*runner, exe], input=data, timeout=90)
        pos = 0
        counts = [0, 0, 0]
        for packet in cases:
            matches, size = struct.unpack_from("!HH", result, pos)
            pos += 4 + size
            if not (12 <= size <= len(packet) - 4):
                raise ValueError("invalid response length")
            counts[0 if not matches else 1 if size + 4 == len(packet) else 2] += 1
        if pos != len(result) or counts != [192, 48, 144]:
            raise ValueError((pos, len(result), counts))
        return result

    expected = run(out / "dns_filter")
    for label, rev in [("released", "v0.4.1"), ("new", args.candidate)]:
        tree = out / label
        print(snapshot(tree, rev, "components"))
        crate = tree / "components/dnsmasq"
        install_events(crate)
        install_dhcp(crate)
        shutil.copy(HERE / "dns_tcp_probe.rs", crate / "src/dns")
        with (crate / "src/dns/tcp_service.rs").open("a") as f:
            f.write('\n#[path = "dns_tcp_probe.rs"] pub mod audit;\n')
        (crate / "examples/dns_tcp.rs").write_text("fn main() { dnsmasq_rs::dns::tcp_service::audit::run() }\n")
        shutil.copy(HERE / "dns_filter.rs", crate / "examples")
        cargo(crate, "build", "--quiet", "--release", "--example", "dns_filter",
              "--example", "dns_event_time", "--example", "dns_tcp", "--example", "dhcp_time")
        examples = crate / "target" / target / "release/examples"
        dhcp = check_dhcp(out, runner, examples, label)
        tcp = check_tcp(out, runner, examples, label)
        if run(examples / "dns_filter") != expected:
            raise ValueError(f"{label}: C/Rust filter transcript mismatch")
        transcript = sp.check_output([*runner, examples / "dns_event_time", "--verify"], timeout=90)
        if len(transcript.splitlines()) != 22 * 3 * 4 * 2:
            raise ValueError("incomplete UDP event comparison")
        (out / f"{label}.txt").write_bytes(transcript)
        if label == "released":
            baseline = transcript
        elif transcript != baseline:
            raise ValueError("UDP event mismatch: compare released.txt and new.txt")
    print(f"{len(cases)} C filters ({len(expected)} bytes), {tcp} C TCP replies, 528 Rust UDP event comparisons, {dhcp} C DHCP file cases")


if __name__ == "__main__":
    main()
