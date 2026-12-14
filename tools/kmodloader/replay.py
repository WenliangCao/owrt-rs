"""Offline differential of command status, ordered messages, full module
bytes and arguments. Only the staged recorders, never a real module syscall."""
from collections import Counter
import hashlib
import itertools
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess as sp
import tempfile

from lab import APPLETS
from images import require

MOD = Path("lib/modules/6.12.112")
EARLY = ("kmodloader", "etc/modules-boot.d/")
PPP = ("modprobe", "-qa", "slhc", "ppp_generic", "pppox", "pppoe")
LOADED = (b"slhc 12288 1 ppp_generic, Live 0x0\n"
          b"ppp_generic 45056 2 ppp_async,pppox, Live 0x0\n"
          b"extra_item 5678 0 - Live 0x0\n")


def metadata(name, depends="", aliases=(), bits=64):
    """ELF container with metadata only. Never executable, never installed."""
    strings = b"\0.shstrtab\0.modinfo\0"
    info = "\0".join([f"name={name}", f"depends={depends}",
                      *(f"alias={a}" for a in aliases), "parmtype=b:bool", "parm=x:description",
                      "parmtype=x:int", "parm=b:a=b", "parm=y:foo", ""]).encode()
    off = 64 if bits == 64 else 52
    stride = 64 if bits == 64 else 40
    begin = off + 3 * stride
    ident = b"\x7fELF" + bytes([2 if bits == 64 else 1, 1, 1]) + bytes(9)
    word = "Q" if bits == 64 else "I"
    head = struct.pack("<HHI" + word * 3 + "I6H", 1, 183, 1, 0, 0, off, 0,
                       off, 0, 0, stride, 3, 1)

    def section(tag, at, size, kind):
        return struct.pack("<II" + word * 4 + "II" + word * 2,
                           tag, kind, 0, 0, at, size, 0, 0, 1, 0)

    return (ident + head + bytes(stride) + section(1, begin, len(strings), 3) +
            section(11, begin + len(strings), len(info), 1) + strings + info)


def published(root, source):
    (root / "proc").mkdir(parents=True)
    (root / "proc/modules").write_bytes(b"")
    for item in (MOD, Path("etc/modules.d"), Path("etc/modules-boot.d")):
        shutil.copytree(source / item, root / item, symlinks=True)
    shutil.copyfile(source / "etc/modules.conf", root / "etc/modules.conf")


def inventory(root):
    modules = sorted((root / MOD).glob("*.ko"))
    names = [m.stem for m in modules]
    aliases = set()
    for path in modules:
        rows = sp.check_output(["readelf", "-p", ".modinfo", path]).decode()
        aliases.update(re.findall(r"alias=([^\n]*)", rows))
    builtins = [Path(m).stem for m in (root / MOD / "modules.builtin").read_text().splitlines()]
    meta = (root / MOD / "modules.builtin.modinfo").read_bytes()
    for field in meta.split(b"\0"):
        if b".alias=" in field:
            aliases.add(field.split(b".alias=", 1)[1].decode())
    require((len(names), len(builtins)) == (55, 251), "unexpected inventory")
    return names, builtins, sorted(aliases)


def launch(work, source, qemu, arch, lang, root, command, results="", roots=None):
    if arch not in ("host", "arm") or lang not in ("c", "rust") or command[0] not in APPLETS:
        raise ValueError("not a recorder")
    env = {"LC_ALL": "C", "POSIXLY_CORRECT": "1", "RESULTS": results}
    if roots:
        env["FIXTURE_ROOTS"] = roots
    prefix = [qemu, "-L", source] if arch == "arm" else []
    p = sp.run([*prefix, work / arch / lang / command[0], *command[1:]], cwd=root,
               env=env, capture_output=True, timeout=8)
    if p.returncode not in (0, 255):
        raise ValueError(f"{arch}/{lang} {command}: {p.returncode}, {p.stderr[:320]!r}")
    return p.returncode, p.stdout, p.stderr


def short(pair):
    return [(rc, len(out), hashlib.sha256(out).hexdigest()[:10],
             out[:100] if not out.startswith(b"I") else b"", err[:500]) for rc, out, err in pair]


def insert(image, opts=b""):
    return f"I{len(image)}:".encode() + image + opts + b"\0"


def missing_graph(store):
    """No executable content. Distinguish root order from edge order."""
    for name, deps, aliases in (
            ("beta", "missing2", ("zz-request",)), ("zed", "missing1", ("aa-request",)),
            ("s_0", "under", ()), ("s10", "digit", ()), ("a", "unavailable1", ()),
            ("b", "unavailable3", ()), ("x", "a,unavailable2,b", ()), ("z", "", ())):
        (store / f"{name}.ko").write_bytes(metadata(name, deps, aliases))


def check(work, source, qemu):
    counts, arch_hash = {}, {}
    total = Counter()
    for arch in ("host", "arm"):
        digest = hashlib.sha256()
        groups = Counter()
        with tempfile.TemporaryDirectory(dir=work) as tmp:
            root = Path(tmp)
            proc, store = root / "proc/modules", root / MOD
            config, manifests = root / "etc/modules.conf", root / "etc/modules.d"

            def case(group, *command, results="", roots=None, rc=None, out=None, missing=None):
                answers = [launch(work, source, qemu, arch, lang, root, command, results, roots)
                           for lang in ("c", "rust")]
                if answers[0] != answers[1]:
                    raise ValueError((arch, group, command, results, short(answers)))
                status, stream, logs = answers[0]
                if rc is not None and rc != status or out is not None and out != stream:
                    raise ValueError(("independent assertion", command, results, short(answers)))
                if missing is not None:
                    observed = re.findall(rb"^3:failed to find dependency (.+)$", logs, re.M)
                    require(observed == missing, f"missing edge order: {command} {observed}")
                for item in (group.encode(), repr(command).encode(), results.encode(),
                             bytes([status]), stream, logs):
                    digest.update(len(item).to_bytes(8, "big") + item)
                groups[group] += 1
                total[command[0]] += 1

            for app in APPLETS:
                case("unavailable", app, rc=255)
            published(root, source)
            names, builtins, aliases = inventory(root)
            case("boot", *EARLY, rc=0)
            case("boot", "kmodloader", rc=0)
            case("boot", "kmodloader", "etc/modules.d/0", rc=0)
            case("boot", "kmodloader", "etc/absent/", rc=0)
            case("boot", *PPP, rc=0)
            for extra in (("pppox", "pppoatm"), ("ppp_async", "ppp_mppe", "ip_gre", "gre", "pptp")):
                case("optional-ppp", "modprobe", "-qa", "slhc", "ppp_generic", *extra, rc=255)
            case("s4", "insmod", str(MOD / "mt7915e.ko"), "wed_enable=0", rc=0)
            case("s4", "modinfo", str(MOD / "mt7915e.ko"), rc=0)
            case("s4", "modprobe", "mt7915e", rc=0)
            for err in ("", "e", "i", "p", "f"):
                case("s4", "insmod", str(MOD / "mt7915e.ko"), "wed_enable=1", results=err,
                     rc=0 if err in ("", "e") else 255)
            for name in names:
                case("loadable", "modprobe", name, rc=0)
            case("loadable", "modprobe", "-a", *names, rc=0)
            case("builtin", "modprobe", "-av", *builtins, rc=0)
            case("alias", "modprobe", "-av", *aliases)
            case("alias", "modprobe", "-v", "net-pf-24-proto-0", rc=0)
            # Add an unrelated last key for the reader: don't make the C
            # modinfo iterator depend on the layout of its AVL end sentinel.
            tail = store / "zzzzzzzz.ko"
            tail.write_bytes(metadata("zzzzzzzz"))
            for group, items in (("module-description", names), ("builtin-description", builtins),
                                 ("literal-alias", aliases)):
                for item in items:
                    case(group, "modinfo", item, rc=None if group == "literal-alias" else 0)
            tail.unlink()
            proc.write_bytes(LOADED)
            for cmd in (("lsmod",), ("lsmod", "ignored"), ("modprobe", "-av", "ppp-generic", "pppoe"),
                        ("modprobe", "-a", "pppoe", "missing"), ("insmod", "slhc"),
                        ("insmod", "missing"), ("rmmod", "extra-item.ko"), ("rmmod", "8021q"),
                        ("rmmod", "nope"), ("modinfo", "absent"),
                        ("modprobe", "--", "-hello"), ("modprobe", "-qa", "absent", "slhc"),
                        ("modprobe", "-v", "slhc", "-a", "absent"), ("modprobe", "-vq", "slhc")):
                case("cli", *cmd)
            for err in ("i", "f", "p"):
                case("remove", "rmmod", "extra-item", results=err, rc=255, out=b"R0:extra_item\0")
            for cmd in (("kmodloader",), ("lsmod",), ("insmod", "slhc"), ("modprobe", "slhc"),
                        ("rmmod", "slhc")):
                proc.unlink()
                case("no-proc", *cmd, rc=255)
                proc.write_bytes(b"")
            shutil.rmtree(store)
            for cmd in (("kmodloader",), ("insmod", "slhc"), ("modprobe", "slhc"),
                        ("modinfo", "slhc"), ("rmmod", "slhc")):
                case("no-dir", *cmd, rc=255)

            store.mkdir()
            shutil.rmtree(manifests)
            manifests.mkdir()
            # Use canonical root order (not argv or alias spelling), and
            # visit a dependency subtree at its original declaration position.
            missing_graph(store)
            for pair in (("beta", "zed"), ("zed", "beta"), ("aa-request", "zz-request")):
                case("root-order", "modprobe", "-a", *pair, rc=255, out=b"",
                     missing=[b"missing2", b"missing1"])
            case("root-order", "modprobe", "-a", "s10", "s_0", rc=255, out=b"",
                 missing=[b"under", b"digit"])
            sequence = [b"unavailable1", b"unavailable2", b"unavailable3"]
            case("nested-order", "modprobe", "x", rc=255, out=b"", missing=sequence)
            case("nested-order", "modprobe", "-a", "x", "z", rc=255, out=insert(metadata("z")),
                 missing=sequence)
            late = manifests / "late"
            late.write_bytes(b"x\n")
            case("nested-order", "kmodloader", rc=0, out=b"", missing=sequence)
            late.unlink()
            for item in store.glob("*.ko"):
                item.unlink()

            images = {
                "a-a": metadata("a_a", "b,z", ("alpha", "a-a", "alpha")),
                "b": metadata("b", "z", ("shared",)),
                "c": metadata("c", "", ("shared", "wild:*"), 32),
                "d": metadata("d", "missing"),
                "z": metadata("z"),
            }
            for name, image in images.items():
                (store / f"{name}.ko").write_bytes(image)
            (store / "ignored.ko.zst").write_bytes(b"not discovered")
            (store / "ignored.ko.xz").write_bytes(b"not discovered")
            case("file-format", "modinfo", "ignored", rc=255)
            case("file-format", "insmod", str(MOD / "ignored.ko.xz"), results="f", rc=255,
                 out=insert(b"not discovered"))
            case("file-format", "modinfo", "alpha", rc=0)
            case("file-format", "modinfo", "shared", rc=0)
            case("file-format", "modinfo", "wild:*", rc=0)
            case("file-format", "modprobe", "wild:value", rc=255)
            case("file-format", "insmod", "a-a.ko", "", "x=1", "", "b=2", rc=0,
                 out=insert(images["a-a"], b"x=1  b=2"))
            case("missing-edge", "modprobe", "d", rc=255, out=b"")
            config.write_bytes(b"# test\n options  z a=1 #comment\n options\tz b=2\n"
                               b"blacklist b\noptions b ignored=1\n options a_a ignored=2\n")
            case("options", "modprobe", "-av", "b", "c", rc=0, out=insert(images["c"]))
            chain = insert(images["z"], b"a=1 b=2") + insert(images["b"]) + insert(images["a-a"])
            case("options", "modprobe", "a_a", rc=0, out=chain)
            case("options", "modprobe", "-a", "alpha", "a_a", "a-a", "z", rc=0, out=chain)
            case("options", "insmod", "z", "x=3", rc=0, out=insert(images["z"], b"x=3"))
            config.write_bytes(b"options c w=1\n")
            (manifests / "01-base").write_bytes(b"z x=1\nb\n")
            (manifests / "z-other").write_bytes(b"a-a\nc x=2\nc y=3\nc\n")
            (manifests / ".skip").write_bytes(b"d\n")
            case("waves", "kmodloader", rc=0,
                 out=insert(images["z"], b"x=1") + insert(images["b"]) + insert(images["a-a"]) +
                 insert(images["c"], b"w=1 x=2 y=3"))
            case("waves", "kmodloader", "etc/modules.d/[0-1]", rc=0)
            for seq in itertools.product("0f", repeat=5):
                for args in (("modprobe", "-a", "a_a", "c"), ("kmodloader",)):
                    case("failure-wave", *args, results="".join(seq))
            for err in ("e", "i", "p", "f", "0e", "0i", "0p", "fffffff"):
                case("failure-wave", "modprobe", "-a", "a_a", "c", results=err)
            (store / "modules.builtin").write_text("m.ko\nm.ko\n")
            case("missing-builtin-data", "modprobe", "m", rc=255)
            (store / "modules.builtin.modinfo").write_bytes(b"m.alias=builtin:thing\0m.license=GPL\0")
            case("builtin", "modprobe", "-av", "m", "builtin:thing", rc=0, out=b"")
            case("builtin", "modinfo", "m", rc=0)
            extra = root / "extra/modules/6.12.112"
            extra.mkdir(parents=True)
            alternate = metadata("z", "", ("overridden",))
            (extra / "z.ko").write_bytes(alternate)
            case("root-priority", "modprobe", "z", roots="extra", rc=0, out=insert(alternate))
            case("root-priority", "modinfo", "overridden", roots="none:extra", rc=0)
            case("root-priority", "modprobe", "a_a", roots="extra", rc=0,
                 out=insert(alternate) + insert(images["b"]) + insert(images["a-a"]))
        counts[arch] = dict(groups)
        arch_hash[arch] = digest.hexdigest()
        print(f"{arch}: {sum(groups.values())} differential cases", flush=True)
    require(counts["host"] == counts["arm"], "architecture scope changed")
    require(arch_hash["host"] == arch_hash["arm"], "observable cross-architecture mismatch")
    return {"each": counts["host"], "each_sha256": arch_hash["host"], "both_by_entry": dict(total)}
