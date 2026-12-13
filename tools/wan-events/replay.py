"""Replay a pinned, synthetic callback transaction outside OpenWrt.

All service effects go to regular files in an empty private directory; the
interpreter test copy substitutes the single ubus connection type. No option
in production accepts a test path, special environment or recording mode.
"""
import ast
import csv
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
TARGET = "aarch64-unknown-linux-musl"
PIN = "c7add325d5d5e0f0bc7c68a4fd7fe1791a60f5ca"
CALLBACK = {4: "./lib/netifd/dhcp.script", 6: "./lib/netifd/dhcpv6.script"}
USER = {4: "etc/udhcpc.user", 6: "etc/odhcp6c.user"}
PLUGINS = {
    "M": "lib/netifd/proto/map.sh", "N": "proc/net/nat46/control",
    "D": "lib/netifd/proto/dslite.sh", "C": "lib/netifd/proto/464xlat.sh",
}
NOTIFY = "network.interface notify_proto"
DYNAMIC = "network add_dynamic"
RECORD = r'''
ubus() {
    [ "$#" = 4 ] && [ "$1" = call ] || exit 17
    printf '%s %s\t%s\n' "$2" "$3" "$4" >> shell
}
'''


def checked(file, digest):
    data = file.read_bytes()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"unrecognised release input: {file}")
    return data


def pinned_cases(p28, root):
    # Reuse the exact v4/v6 fixtures and competing minimal shell edits. Do
    # not execute the old driver or use its outcomes as our new verdicts.
    text = checked(p28 / "tools/roadmap/wan.py",
                   "c284183c2cc2a43f28ac7fb80c7e9e5c72806086c6c95a8d667c8aebea45b6a0")
    selected = ast.parse(text)
    selected.body = [
        n for n in selected.body if (
            isinstance(n, ast.Assign) and isinstance(n.targets[0], ast.Name)
            and n.targets[0].id in {"pins", "v4", "v6"}
        ) or (isinstance(n, ast.FunctionDef) and n.name in {"variant", "cases"})
    ]
    ctx = dict(hashlib=hashlib)
    exec(compile(selected, "wan.py", "exec"), ctx)
    for name, digest in {**ctx["pins"],
            "lib/config/uci.sh": "08b91a09a010137cf2a5fea5b75cf6898bdc7358405769b6c7432a98aeb2c7a4",
            USER[4]: "4dabffbc2110a29e01babc63d9b8db94da49efd3ed784d35b49a559ac8ce7035",
            USER[6]: "6d2b77cbb3ff311ea6e7237fe150bf272bf0b3a6c0b4e9e00c6423fd6b637557",
    }.items():
        checked(root / name, digest)
    return ctx


def patched_build(dst):
    for name in ("netifd", "ubus", "uci", "platform"):
        shutil.copytree(REPO / "components" / name, dst / name,
                        ignore=shutil.ignore_patterns("target"))
    wan = dst / "netifd/src/wan"
    for file in wan.glob("*.rs"):
        code = file.read_text()
        # Relative roots make the same binary usable in each fresh lab.
        code = re.sub(r'"/(etc|lib|proc|sbin)/', r'"./\1/', code)
        if file.name == "runtime.rs":
            assert code.count('Command::new("/bin/sh")') == 1
            code = code.replace('Command::new("/bin/sh")', 'Command::new("./bin/stock")')
            key = "use owrt_ubus::{BlobBuf, Connection};"
            assert code.count(key) == 1
            code = code.replace(key, "use owrt_ubus::BlobBuf;\n" + (HERE / "recorder.rs").read_text())
        assert not re.search(r'"/(?:etc|lib|proc|bin|sbin)/', code)
        file.write_text(code)
    for flags in ([], ["--target", TARGET]):
        subprocess.run(["cargo", "build", "--release", "--locked", "--bin", "netifd-rs",
                        "--features", "wan-events", "--manifest-path", dst / "netifd/Cargo.toml",
                        *flags], check=True)


def script(file, body):
    file.write_text("#!/bin/sh\n" + body + "\n")
    file.chmod(0o700)


def rooted(src):
    # No real sysctls, handlers, hooks or UCI files. Relocate the absolute
    # release paths, preserving the original shell interpreter and includes.
    return re.sub(r"(?<![A-Za-z0-9_.])/(lib|proc|usr|etc)/", r"./\1/", src)


def write(d, name, data):
    path = d / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(data)


def read(d, file):
    path = d / file
    return path.read_bytes() if path.exists() else b""


def decode(raw):
    stream = io.BytesIO(raw)
    rows = []
    while target := stream.readline():
        assert target.endswith(b"\n")
        size = stream.read(4)
        n = int.from_bytes(size, "big")
        assert 4 <= n <= 65540
        row = stream.read(n-4)
        assert len(row) == n-4
        rows.append((target.strip().decode(), size + row))
    return rows


def guard():
    if not __debug__ or os.geteuid() == 0 or Path("/etc/openwrt_release").exists() or sys.platform != "linux":
        sys.exit("Requires an unprivileged off-device Linux CI lab with assertions on")


class Lab:
    def __init__(self, release, p28, build, oracle, jshn=None):
        self.release = release.absolute()
        self.ctx = pinned_cases(p28, release)
        self.q = shutil.which("qemu-aarch64")
        assert self.q and shutil.which("busybox")
        self.bb = shutil.which("busybox")
        self.oracle = [self.q, "-L", self.release, oracle]
        self.host = build / "netifd/target/release/netifd-rs"
        self.arm = build / f"netifd/target/{TARGET}/release/netifd-rs"
        self.jshn = jshn
        self.shells = {}
        for family in CALLBACK:
            src = rooted((self.release / CALLBACK[family]).read_text())
            self.shells[family] = [src, self.ctx["variant"](src, family)]
            assert self.shells[family][1] != src

    def setup(self, d, family, fields, plugins="", variant=False, host=False):
        for path in ["lib/functions.sh", "lib/functions/network.sh", "lib/functions/ipv4.sh",
                     "lib/netifd/netifd-proto.sh", "lib/netifd/utils.sh", "lib/config/uci.sh",
                     "usr/share/libubox/jshn.sh", USER[family]]:
            write(d, path, rooted((self.release / path).read_text()))
        (d / (USER[family]+".d")).mkdir()
        for key in plugins:
            write(d, PLUGINS[key], "")
        for group, leaf, old in (("conf", "hop_limit", 64), ("conf", "mtu", 1500),
                                 ("neigh", "base_reachable_time_ms", 30000),
                                 ("neigh", "retrans_time_ms", 1000)):
            write(d, f"proc/sys/net/ipv6/{group}/fixture0/{leaf}", f"{old}\n")
        (d / "bin").mkdir()
        (d / "sbin").mkdir()
        script(d / "sbin/fw3", '''[ "$1 $2 $3" = "-q network $INTERFACE" ] || exit 33
printf 'fw3\\n' >> fw
[ -f no-zone ] || printf 'inferred\\n\\n' ''')
        (d / "bin/fw3").symlink_to("../sbin/fw3")
        calc = rooted((self.release / "bin/ipcalc.sh").read_text())
        write(d, "calc", calc.replace('PROG="$(basename "$0")"', 'PROG="${0##*/}"'))
        env = dict(PATH=str(d / "bin"), LAB=str(d), INTERFACE="wan" if family == 4 else "wan6",
                   R=str(self.release), Q=self.q, **fields)
        bb = self.bb if host else '"$Q" -L "$R" "$R/bin/busybox"'
        script(d / "bin/stock", f'echo stock >> fallback\nexec {bb} sh "$@"')
        for helper in ("cat", "cut", "md5sum", "basename"):
            if host:
                (d / "bin" / helper).symlink_to(self.bb)
            else:
                script(d / "bin" / helper, f'exec {bb} {helper} "$@"')
        if host:
            (d / "bin/jshn").symlink_to(self.jshn)
            (d / "bin/sh").symlink_to(self.bb)
            calc = calc.replace("#!/bin/sh", f"#!{d}/bin/sh")
            write(d, "bin/ipcalc.sh", calc)
        else:
            script(d / "bin/jshn", 'exec "$Q" -L "$R" "$R/usr/bin/jshn" "$@"')
            script(d / "bin/ipcalc.sh", f'exec {bb} sh ./ipcalc "$@"')
            write(d, "ipcalc", calc)
        (d / "bin/ipcalc.sh").chmod(0o700)
        _, body = self.shells[family][variant].split("\n",1)
        assert len(str(self.host)) < 220
        write(d, CALLBACK[family], f"#!{self.host} --wan-event\n" + RECORD + body)
        (d / CALLBACK[family]).chmod(0o700)
        return env

    def command(self, fam, action, impl, extra=()):
        args = [CALLBACK[fam], *([] if fam == 4 else ["fixture0"]), action, *extra]
        return {
            "release": [self.q,"-L",self.release,self.release / "bin/busybox","sh"],
            "ash": [self.bb,"sh"],
            "host": [],  # actual Linux shebang dispatch
            "arm": [self.q,self.arm,"--wan-event"],
        }[impl] + args

    def replay(self, fam, event, fields, impl, plugins="", variant=False, modify=None, extra=(),
               guest=None):
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp)
            env = self.setup(d, fam, fields, plugins, variant, impl == "ash")
            if modify:
                modify(d, fam)
            cmd = self.command(fam,event,impl,extra)
            if guest is not None:
                assert cmd[0] == self.q
                cmd[1:1] = ["-d", "strace", "-D", d/"guest"]
            result = subprocess.run(cmd,env=env,cwd=d,capture_output=True,timeout=150)
            if guest is not None:
                trace = (d/"guest").read_text(errors="replace")
                assert " exit_group(" in trace or " exit(" in trace
                guest.extend(trace.count(" "+name+"(") for name in
                             ["clone","execve","brk","mmap","munmap","openat","read","write"])
            state = {str(f.relative_to(d)):f.read_bytes() for f in (d/"proc/sys").rglob("*") if f.is_file()}
            hooks = read(d,"user")
            calls = read(d,"fw").count(b"fw3\n")
            stock = read(d,"fallback")
            raw = read(d,"shell").splitlines()
            wire = decode(read(d,"native"))
            if raw:
                assert not wire, "a native publication was replayed in stock"
                pairs = [row.split(b"\t",1) for row in raw]
                for name, data in pairs:
                    assert name.decode() in {NOTIFY, DYNAMIC}
                    json.loads(data)
                packet = subprocess.run(self.oracle, input=b"".join(row+b"\n" for _,row in pairs),
                                        capture_output=True, check=True, timeout=60).stdout
                for name,_ in pairs:
                    length = int.from_bytes(packet[:4],"big")
                    assert 4 <= length <= len(packet)
                    wire.append((name.decode(), packet[:length]))
                    packet = packet[length:]
                assert not packet
            return (result.returncode,result.stdout,state,hooks,wire),result.stderr,stock,calls


def hook_setup(kind):
    def install(d, fam):
        target = USER[fam]
        if kind == "marker":
            write(d, "etc/owrt-dhcp-stock", "")
        elif kind == "empty":
            write(d, target, "")
        elif kind == "hidden":
            write(d, target+".d/.skip", "exit 97\n")
        elif kind == "exit":
            write(d, target, "exit 7\n")
        elif kind == "link":
            write(d, target+".real", "echo link >> user\n")
            (d / target).unlink()
            (d / target).symlink_to(Path(target).name+".real")
        elif kind == "fragments":
            (d / target).unlink()
            write(d, target+".d/20-second", 'echo "second:$seen" >> user\n')
            write(d, target+".d/10-first", 'seen=no; echo "first:$seen" >> user; exit 11\n')
        elif kind == "full":
            write(d, target, r'''seen=outer
printf '<%s>\n' "$0" "$#" "$@" "$IP" "$NETWORK" "$COUNT" "$timesrv" "$ip6rd" "$ZONE" \
    "$RDNSS" "$ADDRESSES" "$PREFIXES" "$xentry" "$HOPLIMIT" "$MAPTYPE" "$opaque" >> user
''')
            write(d, target+".d/10-first", 'seen=inner; echo "$seen:$1" >> user\n')
            write(d, target+".d/20-second", 'echo "$seen:$2" >> user\n')
        else:
            raise AssertionError(kind)
    return install


def extras(ctx):
    """(family, label, action, environment, options for replay)."""
    v4, v6 = ctx["v4"], ctx["v6"]
    rich = dict(line.split("=", 1) for line in (HERE/"v4-producer.env").read_text().splitlines())
    rich.update(ZONE="wan", IFACE6RD="1", CUSTOMROUTES="192.0.2.0/24")
    yield 4, "producer", "bound", rich, {}
    yield 4, "legacy-time", "renew", dict(v4,timesvr="192.0.2.20",timezone="-3600"), {}
    yield 4, "signed-width", "renew", dict(v4,lease="4294967295",timezone="-2147483648",
        hostname="edge",message='ok: "quoted" \\ text',timesrv="192.0.2.21",timesvr="ignored"), {}
    yield 4, "absent-subnet", "renew", dict(v4,subnet="",staticroutes="198.51.100.0/24"), {}
    yield 4, "absent-mask", "renew", dict(v4,mask="",router="198.51.100.1"), {}
    for action in ("", "nak","leasefail", "unknown"):
        yield 4, action or "empty-action", action, v4, {}
    for label, kwargs in [
            ("6rd", {}), ("6rd-custom",dict(IFACE6RD="six", IFACE6RD_DELEGATE="0",ZONE6RD="six",MTU6RD="1420")),
            ("6rd-off",dict(IFACE6RD="0")), ("6rd-inherit",dict(ZONE="inet", IFACE6RD_DELEGATE="1"))]:
        yield 4, label, "bound", dict(v4, ip6rd="0 32 2001:db8:: 192.0.2.3 192.0.2.5",**kwargs), {}
    pd = "2001:db8:3400::/56,440,890,215,350,class=00000023,excluded=2001:db8:3400:ab::/64"
    yield 6, "producer", "bound", dict(PREFIXES=pd+" 2001:db8:3300::/56,0,0,0,0",
        RA_ROUTES="::/0,fe80::1,1790,384",OPTION_65000="0001ff",ADDRESSES="", RA_HOPLIMIT="0",
        RA_MTU="0", RA_REACHABLE="0", RA_RETRANSMIT="0",**dict.fromkeys(
            "SERVER RDNSS SNTP_IP NTP_IP NTP_FQDN SIP_IP DOMAINS SIP_DOMAIN AFTR RA_ADDRESSES RA_DNS RA_DOMAINS PASSTHRU".split(),"")), {}
    for action in ("", "unknown", "ra-updated"):
        yield 6, "no-payload-"+action, action, {"RA_DNS":"2001:db8::53"}, {}
    for label, kwargs in [
            ("class-excl",dict(PREFIXES=pd.replace("00000023","6f4111f4"),PASSTHRU="ff01")),
            ("expired",dict(RA_ROUTES="::/0,fe80::1,0,0",PREFIXES="2001:db8:2::/56,0,0,0,0")),
            ("max",dict(ADDRESSES="2001:db8:1::a/128,2147483648,4294967295,0,0",
                        RA_ROUTES="::/0,fe80::1,4294967295,4294967295")),
            ("fake-zero",dict(PREFIXES="2001:db8::/56,0,0,0,0",RA_ROUTES="",RA_DNS="",FAKE_ROUTES="1",SERVER="fe80::1")),
            ("fake-addr",dict(PREFIXES="",RA_ROUTES="",RA_DNS="",FAKE_ROUTES="1",SERVER="fe80::1")),
            ("fake-no-server",dict(PREFIXES="",RA_ROUTES="",RA_DNS="",FAKE_ROUTES="1")),
            ("fake-no-dns",dict(RA_ROUTES="",RA_DNS="",RA_ADDRESSES="2001:db8:2::b/64,1,2",FAKE_ROUTES="1")),
            ("fake-inhibited",dict(RA_ROUTES="",FAKE_ROUTES="1",SERVER="fe80::1")),
            ("extend-text",dict(ADDRESSES="2001:db8:10::1/64,2,3",PREFIXES="",EXTENDPREFIX="1",
                         RA_ROUTES="2001:db8:1::/64,,1,0 2001:db8:1::/64,fe80::1,3,4")),
            ("extend-both",dict(ADDRESSES="2001:db8:3::b/64,40,120 2001:db8:4::a/64,80,240",
                         PREFIXES="",EXTENDPREFIX="1",USERPREFIX="2001:db8:5::/56",
                         RA_ROUTES="2001:db8:3::/64,,120,1 2001:db8:4::/64,,240,2 ::/0,fe80::1,120,0")),
            ("extend-then-fake",dict(ADDRESSES="2001:db8:3::b/64,40,120 2001:db8:4::a/64,80,240",
                         PREFIXES="",EXTENDPREFIX="1",RA_DNS="",RA_ADDRESSES="",FAKE_ROUTES="1",
                         SERVER="fe80::1",RA_ROUTES="2001:db8:3::/64,,120,1")),
            ("nd-zero",dict(RA_MTU="1279",RA_REACHABLE="0",RA_RETRANSMIT="-1",RA_HOPLIMIT="64")),
            ("nd-threshold",dict(RA_MTU="1280",RA_REACHABLE="2000",RA_RETRANSMIT="10",RA_HOPLIMIT="63")),
            ("merge-text",dict(RA_ADDRESSES="2001:0db8:1::a/64,1,2 2001:db8:1::a/56,3,4",ZONE="wan6")),
            ("user-only",dict(PREFIXES="",ADDRESSES="",USERPREFIX="2001:db8::/64,80,120")),
            ("uninstalled",dict(DYNAMIC="1",MAPE="rule",AFTR="aftr.example.test"))]:
        yield 6, label, "updated", dict(v6,**kwargs), {}
    offers = dict(v6,DYNAMIC="1",MAPE="e rule",MAPT="t rule",LW4O6="lw rule",AFTR="aftr.example.test")
    for label,plugins,kwargs in [
            ("map-e","MNDC",{}),
            ("map-e-custom","M",dict(IFACE_MAP="dsl",IFACE_MAP_DELEGATE="0",ZONE_MAP="mapzone",ENCAPLIMIT_MAP="5")),
            ("map-t","MNDC",dict(MAPE="",ZONE="shared",IFACE_MAP_DELEGATE="1")),
            ("lw4o6","MDC",dict(MAPE="",IFACE_MAP="1",IFACE_MAP_DELEGATE="0")),
            ("dslite","DC",dict(IFACE_DSLITE="ds",ZONE_DSLITE="wan",ENCAPLIMIT_DSLITE="ignore",
                                 IFACE_DSLITE_DELEGATE="0",MTU_DSLITE="1450")),
            ("dslite-map-disabled","MNDC",dict(IFACE_MAP="0")),
            ("464xlat","C",dict(ZONE_464XLAT="clat",IFACE_464XLAT_DELEGATE="1")),
            ("464xlat-custom","MDC",dict(IFACE_464XLAT="xlat",IFACE_MAP="0",IFACE_DSLITE="0")),
            ("dynamic-off","MNDC",dict(DYNAMIC="0")),
            ("handlers-off","MNDC",dict(IFACE_MAP="0",IFACE_DSLITE="0",IFACE_464XLAT="0"))]:
        yield 6, label, "bound", dict(offers,**kwargs), {"plugins":plugins}
    yield 6,"zone-failed","bound",offers,{"plugins":"D","modify":lambda d,f:(d/"no-zone").touch()}
    for family, fields in [(4,dict(rich,timesvr="192.0.2.20")),(6,offers)]:
        for kind in ("empty","hidden","marker","exit","fragments","full","link"):
            yield family, "hook-"+kind, "bound", dict(fields,opaque="a b"), {
                "modify":hook_setup(kind), "plugins":"MD", "extra":("trailing arg","")}
        yield family,"hook-noop", "ignored", fields, {"modify":hook_setup("full")}
    yield 6,"ignored-disabled-map","bound",dict(v6,IFACE_MAP_DELEGATE="other"), {}
    yield 6,"declined-before-down","bound",dict(v6,DYNAMIC="1",ZONE="wan",IFACE_464XLAT_DELEGATE="other",RA_MTU="1480"), {}
    yield 4,"declined-before-up","bound",dict(rich,IFACE6RD_DELEGATE="other"), {}


def diff(a,b):
    if a[:4] != b[:4]:
        return f"observables: {a[:4]!r} vs {b[:4]!r}"[:600]
    if len(a[4]) != len(b[4]):
        return f"wire count: {len(a[4])} vs {len(b[4])}"
    for (p,left),(q,right) in zip(a[4],b[4]):
        if p != q or left != right:
            i = next((i for i,(l,r) in enumerate(zip(left,right)) if l!=r), min(len(left),len(right)))
            return f"{p} vs {q} at byte {i}, sizes {len(left)} vs {len(right)}"
    return "equal"


def cases(lab):
    originals = list(lab.ctx["cases"]())
    assert len(originals) == 47
    yield from ((f,k,a,e,{}) for f,k,a,e,_ in originals)
    yield from extras(lab.ctx)


def compare(lab, output, packets, producers_only=False):
    out = csv.writer(output,lineterminator="\n")
    out.writerow("family case action engine publishes wire_bytes wire_sha256 fw_stock fw_native".split())
    matched = set()
    for i,(f,label,action,obj,opts) in enumerate(cases(lab)):
        if producers_only and label != "producer":
            continue
        if label == "producer":
            assert f not in matched
            matched.add(f)
        original,err,_,calls = lab.replay(f,action,obj,"release",**opts)
        expected = label.startswith("declined-") or label.startswith("hook-") and label not in {"hook-hidden","hook-empty"}
        if label == "absent-mask":
            # 'export --' on a failed ipcalc dumps the environment in ash;
            # never preserve or record that output from a real callback.
            assert b"export " in original[1] and b"Not a decimal integer" in err
            original = (original[0],b"",*original[2:])
        else:
            assert not err, (f,label,err[:200])
        if i < 47:
            alternative,errors,_,_ = lab.replay(f,action,obj,"release",variant=True,**opts)
            assert not errors and alternative == original, (label,errors[:200],diff(original,alternative))
        for mode in ("host", "arm"):
            actual,errors,stock,count = lab.replay(f,action,obj,mode,**opts)
            assert actual == original, (f,label,mode,diff(original,actual),errors[:100])
            assert not errors, (f,label,mode,errors[:200])
            assert stock == (b"stock\n" if expected else b""), (f,label,mode,stock)
            assert count == calls or (not expected and calls == 1 and count == 0 and
                (not any(k==DYNAMIC for k,_ in actual[4]) or
                 any(obj.get(k) for k in ("ZONE6RD","ZONE_MAP","ZONE_DSLITE","ZONE_464XLAT")))), (label,mode,calls,count)
        assert actual == original
        for destination, packet in actual[4]:
            assert destination in (NOTIFY,DYNAMIC)
            packets.write(bytes([int(destination==DYNAMIC)])+packet)
        wire = b"".join(row for _,row in actual[4])
        out.writerow([f,label,action,"stock" if expected else "native",len(original[4]),len(wire),
                      hashlib.sha256(wire).hexdigest(),calls,count])
        output.flush()
    assert matched == {4,6}
