"""Differential replay. Only synthetic configuration, no router/ubus."""
import hashlib
import ipaddress
import json
import random
import re
import shlex
import shutil
import subprocess
from pathlib import Path


def bytes_of(value):
    return value if isinstance(value, bytes) else str(value).encode()


def pairs(rows):
    return b"".join(bytes_of(rule) + b"\0" + bytes_of(value) + b"\0" for rule, value in rows)


def fixture(root, published):
    # QEMU -L redirects existing absolute paths to this isolated tree.
    shutil.copytree(published / "lib", root / "lib", symlinks=True)
    for name in ("etc/config", "var/run/uci", "tmp/.uci"):
        (root / name).mkdir(parents=True)
    data = b"""config sample 'one'
 option title 'hello there'
 option mixed 'YeS'
 option state 'disabled'
 option octal '020'
 option protocol 'udp'
 option port '123'
 option quote "abc'def"
 option raw '\xff'
 option empty ''
 list dns '192.0.2.1'
 list dns ''
 list dns '2001:db8::1'
 list numbers '3'
 list numbers 'bad'
 list reversed 'bad'
 list reversed '3'
 list emptylist ''
config sample 'two'
 option title 'other'
 list dns '2001:db8::2'
config ignored 'three'
 option title 'not-sample'
"""
    config = root / "etc/config"
    for package in ("valfixture", "valtarget", "valoverride", "valdelta"):
        (config / package).write_bytes(data)
    (config / "valbroken").write_bytes(b"not-a-directive malformed\n")
    (root / "var/run/uci/valoverride").write_bytes(b"config sample one\n option title override\n")
    (root / "tmp/.uci/valdelta").write_bytes(b"valdelta.one.title='pending'\n")
    (config / "valsymlink").symlink_to("valfixture")


def calls(published):
    """Read literal tuple declarations, never run upstream init scripts."""
    for service in ("cron", "dropbear", "log", "network", "sysntpd", "system"):
        source = (published / "etc/init.d" / service).read_text().replace("\\\n", " ")
        for line in source.splitlines():
            if line.lstrip().startswith(("uci_load_validate ", "uci_validate_section ")):
                fields = shlex.split(line)
                start = 5 if fields[0] == "uci_load_validate" else 4
                yield [fields[1], fields[2], "", *fields[start:]]


def expressions(arm):
    """Fixed-seed nested legal programs, whitespace and lexical boundaries."""
    rng = random.Random(4082)

    def expr(depth=0):
        if depth == 2 or rng.randrange(3) == 0:
            return rng.choice(["bool", "string", "ipaddr", "uinteger", "2", "0x4", "min(0)", "'A'",
                               "regex('[0-9]+')", "hostname", "'x '", "port", "neg(port)", "integer(16)"])
        fun = rng.choice(["or", "and", "not", "neg"])
        size = rng.randint(1, 3) if fun in ("or", "and") else 1
        return fun + " (" + ",  ".join(expr(depth + 1) for _ in range(size)) + ")"

    for _ in range(2500):
        rule = expr()
        for value in ("0", "7", "true", "!1", "! ", "x ", "192.0.2.1"):
            yield rule, value
    for rule in ("bool", "integer", "cmp", "or( )", "  ,bool", "bool, ", "or(1, )", "or(1, ,2)",
                 "min(  )", "string(1,2)\v", "'str'", "'a", '""', "and()", "or(and(),bool)",
                 "or(neg(string),bool)", "and(not(bool),not(integer))"):
        for space in ("", " ", "\v", "\t", "\f\r\n"):
            for value in ("1", "b", "a ", "! "):
                yield space + rule + space, value
    for rule in ("macaddr", "ipaddr", "cidr", "ipmask", "hostname", "port", "portrange", "integer(0)",
                 "integer(8)", "uinteger(2)", "neg(bool)", "neg(uciname)"):
        for value in ("1:2:3:4:5:6", ":1:1:1:1:1", "1::1:1:1:1", "1:2:3:4::", ":::::", "1:2:3:4:5:6:",
                      "00:00:00:00:00:-0", "1:2:3:4:5:6  ", "0x1:0x2:0x3:0x4:0x5:0x6",
                      "255.255.255.255/0000", "1.1.1.1/+32", "1.1.1.1/-1", "::/-1", "::ffff:192.0.2.1",
                      "3e+2", "0", "0x", "0XfF", "1-", "-0-0", "1--1", "-0", "  ", "!", "! \t",
                      "1:2:3:4:5:6:192.0.2.1", "2001:0:0:0:0:0:0:01", "1::00000"):
            if rule != "macaddr" or (arm and ":" in value):
                yield rule, value
    for rule in ("ip4addr", "ip6addr", "ipaddr", "hostname", "network", "host"):
        for n in (1, 60, 63, 64, 65, 254, 255, 256):
            for suffix in ("", ".x", "."):
                yield rule, "a" * n + suffix


def scalar_rows(arm):
    yield from expressions(arm)
    values = ["", "0", "00", "01", "09", "1", "2", "7", "8", "17", "101", "-1", "+1", "-0.5",
              " 2", "2 ", "0x1f", "0X2", "0b010", "010", "1.5", "1e2", ".9", "0x1.8p+2",
              "65535", "65536", "2147483648", "4294967296", "18446744073709551616000",
              "9-10", "9-1", "0-", "10--1", "x", "F", "ff", "foo", "a,b", "a'", "two words",
              "1 2", "10\t12", "! 1", "true", "No", "ENABLED", "disabled", "Disabled", "Yes",
              "False", "on", "OFF", "1.2.3.4", "1.2.3.4/0", "1.2.3.4/32", "1.2.3.4/33",
              "1.2.3.4/", "1.2.3.4/-1", "192.0.2.1/255.255.255.0", "2001:db8::1/128",
              "2001:db8::/129", "::", "::1", "ff00::", "ffff:fe00::", "2001:db8::/ffff::",
              "::ffff:192.0.2.1", "01.2.3.4", "a-1._domain", "-a", ".x", "a.", "a..b", "汉字",
              "#*!.", "s:12345", "abcd0123ff", "00:11:22:33:44:55", "1:2:3:4:5:6", b"\xff",
              *("a" * n for n in (5, 6, 8, 10, 13, 26, 63, 64, 65, 255, 256))]
    rules = ["or(bool,string)", "and(integer,min(0))", "not(bool)", "neg(bool)", "list(integer)",
             "min(2)", "max(4)", "range(-1,15)", "minlength(2)", "maxlength(8)", "rangelength(1,5)",
             "integer", "uinteger", "integer(2)", "integer(16)", "integer(36)", "float", "ufloat",
             "bool", "string", "string(1,10)", "hexstring", "hexstring(4,8)",
             "ip4addr", "ip6addr", "ipaddr", "cidr4", "cidr6", "cidr", "netmask4", "netmask6",
             "ipmask4", "ipmask6", "ipmask", "port", "portrange", "macaddr", "uciname",
             "wpakey", "wepkey", "hostname", "host", "network", "phonedigit",
             "or('a',1)", "and(string,not(bool))", "regex('a|b')", "regex('[0-9]+')",
             "or(list(ipaddr),neg(port))", "and(bool,string)", "not(not(integer))",
             "and(string,or(bool,port))", "integer,bool,string", "list(or(uinteger,bool))",
             "0x1.8p+2", "0", r"'a\,b'", "'a'", "or('tcp', 'udp')"]
    for rule in rules:
        for value in values:
            yield rule, value
    for i in range(-2, 65539):
        yield "port", str(i)
    for n in range(129):
        v6 = str(ipaddress.IPv6Network(f"::/{n}").netmask)
        yield "netmask6", v6
        yield "ipmask6", "::1/" + v6
        if n <= 32:
            v4 = str(ipaddress.IPv4Network(f"0.0.0.0/{n}").netmask)
            yield "netmask4", v4
            yield "ipmask4", "192.0.2.1/" + v4
    for n in range(2, 37):
        for v in ("0", "1", "9", "a", "f", "ff", "g", "0g", "z", "-1", "+2", "0xff", "0b1"):
            yield f"integer({n})", v
            yield f"uinteger({n})", v
    for rule in ("", " ", "nope", "nope()", "list(ports)", "or(", "bool)", "bool,",
                 "bool , integer", "1a", "'no-end", "'a'b", "bool string", "'a,b'",
                 "and", "and()", "range(0, 10) ", "string,unknown", "or(,bool,,)",
                 "regex('[')", "regex('([A-Z]|[0-9])+')", "regex('[[:digit:]]+')",
                 "list", "not", "neg", "min()", "range(1)", "string(1, 2, 3)",
                 "minlength(-1)", "maxlength(-1)", "or(string, not(1))", "and(string,not(1))",
                 "or(and(integer,bool),not(bool))", "uci()", "uci('ignored')",
                 "not(" * 29 + "string" + ")" * 29, "not(" * 30 + "string" + ")" * 30):
        for v in ("", "a", "1", "12", "true", "XY", "xy"):
            yield rule, v
    for expr in ("bool", "integer", "string", "range(0,2)", "or(bool,1)"):
        for other in ("1", "string", "bool", "not(integer)", "and(string,not(bool))"):
            for join in ("and", "or"):
                for v in ("1", "2", "true", "xyz"):
                    yield f"{join}({expr},{other})", v
    for rule in ("file", "directory", "device"):
        for v in ("/dev/null", "/dev", "/dev/owrt-missing-fixture", "/"):
            yield rule, v
    if arm:
        for rule in ("file", "directory", "device"):
            for v in ("/etc/config/valsymlink", "/etc/config/valfixture", "/etc/config"):
                yield rule, v
        for rule in ("uci('valtarget','one','title')", "uci('valtarget','@sample')",
                     "uci('valtarget','@sample','title')", "uci('valtarget','@sample','dns')",
                     "uci('valtarget','@sample',0)", "uci('valtarget','one')",
                     "uci('valtarget','@ignored')", "uci('valtarget','two','dns')",
                     "uci('valtarget','@sample','missing')", "uci('valtarget','missing','title')",
                     "uci('valdelta','one','title')", "uci('valoverride','one','title')",
                     "uci('valbroken','one','title')", "uci('val404','one','title')",
                     "or(uci('valtarget','one','dns'),uci('valtarget','two','dns'))"):
            for value in ("one", "two", "three", "hello there", "other", "not-sample", "192.0.2.1",
                          "2001:db8::1", "2001:db8::2", "pending", "override"):
                yield rule, value
        for value in ("1:2:3:4:5:", "0:1:2:3:4:5 ", "0:1:2:3:4:05x", "00:0x1:2:3:4:5",
                      "0:1:2:3:4:5:6", "00:01:002:03:04:05", "1:2:3:4:5:100"):
            yield "macaddr", value


def cli_rows(published, arm):
    yield from ([], ["missing"], ["a", "b", "c"], ["bool", "YES"], ["integer", "+1"],
                ["cidr6", "2001:db8::/129"], ["uinteger", "8"], ["uinteger", "wrong"],
                ["bad", "nonempty"], ["bad", ""], ["list(ports)", "1 2"],
                ["regex('[0-9]+')", "12"], ["cidr6", "2001:db8::/56"], [b"string", b"\xff"],
                ["pkg", "type", "", "ignore", "first:bool:1", "next:or(1,2)", "first:unused"])
    yield from calls(published)
    if not arm:
        return
    tuples = ["title:string", "mixed:bool", "state:bool", "protocol:or(\"tcp\", \"udp\"):tcp",
              "octal:integer", "port:port", "quote:string", "raw:string", "empty:string:fallback",
              "dns:ipaddr", "numbers:integer", "reversed:integer", "emptylist:uinteger:abc",
              "absent:string", "absent2:bool:enabled", "unknown:bool:one:ignored"]
    for p in ("valfixture", "valoverride", "valdelta", "valbroken", "val404"):
        for s in ("one", "two", "absent", "@sample[0]"):
            yield [p, "deliberately-unrelated", s, *tuples]
    for fields in (["bad-tuple", "port:port"], ["reversed:integer"], ["numbers:integer"],
                   ["quote:string"], ["state:bool", "state:string"], ["emptylist:string"],
                   ["dns:list(ports)"], ["absent:unknown"], ["absent:unknown:fallback"],
                   ["title:uci('valtarget','one','title')"], ["bad", "also_bad"],
                   ["title:uci('valtarget','@sample','title')", "dns:uci('valtarget','@sample','dns')"]):
        yield ["valfixture", "sample", "one", *fields]
    for row in calls(published):
        yield ["valfixture", row[1], "one", *row[3:]]


def checked(command, **options):
    r = subprocess.run(command, capture_output=True, timeout=120, **options)
    if r.returncode not in (0, 1, 255):
        raise RuntimeError((command[:3], r.returncode, r.stderr[:512]))
    return r.returncode, r.stdout, r.stderr


def differential(work, published, qemu):
    root = work / "fixture"
    fixture(root, published)
    declarations = list(calls(published))
    assert len(declarations) == 13
    print("declarations", len(declarations), "fields", sum(len(r) - 3 for r in declarations))
    results = {}
    for arch in ("host", "arm"):
        arm = arch == "arm"
        prefix = [qemu, "-L", root] if arm else []
        original = work / "stock" / ("probe-arm" if arm else "probe")
        native = work / "native" / arch
        rows = list(scalar_rows(arm))
        inputs = pairs(rows)
        expected = checked(prefix + [original], input=inputs)
        actual = checked(prefix + [native / "probe"], input=inputs)
        if expected != actual:
            def answers(result):
                return re.findall(rb"(?:Syntax error, [^\n]+\n)?#[0-3]\n", result[1])
            cs, rs = answers(expected), answers(actual)
            differences = [(row, c, r) for row, c, r in zip(rows, cs, rs) if c != r]
            # Out-of-range float->int is undefined in C. GCC x86-64 returns
            # INT_MIN, whereas the released AArch64 conversion saturates.
            # Require both exact results; never exempt another mismatch.
            host_undefined = [(("ufloat", n), b"#0\n", b"#2\n") for n in
                              ("2147483648", "4294967296", "18446744073709551616000")]
            if (arm or differences != host_undefined or len(cs) != len(rs) or
                    b"".join(cs) != expected[1] or b"".join(rs) != actual[1] or actual[0] or actual[2]):
                raise ValueError((arch, len(cs), len(rs), len(differences), differences[:24]))
            print("host out-of-range C casts differ from release", len(differences))
        assert expected[0] == 0 and not expected[2] and expected[1].count(b"#") == len(rows)
        cli = published / "sbin/validate_data" if arm else work / "stock/validate_data"
        digest = hashlib.sha256(expected[1])
        fields = normalized = 0
        wire = hashlib.sha256()
        for i, row in enumerate(cli_rows(published, arm), 1):
            def invoke(binary):
                argv = [bytes_of(arg) for arg in row]
                if arm:
                    return checked(prefix + ["-0", "validate_data", binary, *argv])
                return checked(["validate_data", *argv], executable=binary)
            c, rust = invoke(cli), invoke(native / "validate_data")
            if c != rust:
                raise ValueError((arch, i, row, c, rust))
            if row in declarations:
                # The pinned declarations contain only ordinary literals.
                # Parse their quoting; never eval a shell or invoke services.
                commands = [shlex.split(part) for part in c[1].decode().strip().split("; ")]
                pairs_out = [
                    (command[1], command[2]) for command in commands if command[0] == "json_add_string"]
                if pairs_out[:2] != [("package", row[0]), ("type", row[1])]:
                    raise ValueError(f"descriptor header drift: {row[:2]}")
                legacy = pairs_out[2:]
                native_fields = checked(prefix + [native / "probe", "describe", *row[3:]])
                if native_fields != (0, pairs(legacy), b"") or len(legacy) != len(row) - 3:
                    raise ValueError(f"typed registration drift: {arch} {row[:2]}")
                if arm:
                    table = {"package": row[0], "type": row[1], "data": dict(legacy)}
                    material = json.dumps({"validate": [table]}, separators=(",", ":"))
                    packet = checked([qemu, "-L", published, work / "stock/wire-arm", material])
                    words = native_fields[1].removesuffix(b"\0").split(b"\0")
                    produced = checked([*prefix, native / "wire", *row[:2], *words])
                    if packet != produced or packet[0] or packet[2] or not packet[1]:
                        raise ValueError(f"validation wire drift: {row[:2]}")
                    wire.update(len(packet[1]).to_bytes(4, "big") + packet[1])
                fields += len(legacy)
                normalized += sum(value != option.split(":")[1]
                                  for (_, value), option in zip(legacy, row[3:]))
            digest.update(bytes([c[0]]) + c[1] + b"\0" + c[2] + b"\0")
        if (fields, normalized) != (90, 5):
            raise ValueError(f"unexpected registered field counts: {fields}, {normalized}")
        print(arch, "typed rows", len(rows), "CLI", i, "combined output", digest.hexdigest())
        results[arch] = {"typed": len(rows), "differences": 0 if expected == actual else len(differences),
                         "cli": i, "oracle_sha256": digest.hexdigest(),
                         "registration_fields": fields, "legacy_normalizations": normalized}
    results["arm"]["wire_sha256"] = wire.hexdigest()
    # The validation applet must not change unrelated UCI dispatch. Check
    # read-only requests against the same pinned (pre-feature) Rust ELF.
    requests = [["show", "valfixture"], ["get", "valfixture.one.title"],
                ["get", "valdelta.one.title"], ["get", "valoverride.one.title"],
                ["get", "valfixture.one.dns"], ["export", "valfixture"],
                ["get", "valfixture.one.absent"], ["changes", "valdelta"]]
    for name in ("uci", "/sbin/uci", "not_validate_data"):
        for argv in requests:
            cmd = [qemu, "-L", root, "-0", name]
            if checked([*cmd, work / "stock/base-uci", *argv]) != checked([*cmd, native / "validate_data", *argv]):
                raise ValueError(f"UCI dispatch drift: {name} {argv}")
    results["uci_dispatch"] = 3 * len(requests)
    return results
