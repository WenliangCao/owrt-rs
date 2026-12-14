"""Independent failure cases, actual guest syscall traces and mutation controls."""
from collections import Counter
import os
from pathlib import Path
import re
import shutil
import subprocess as sp
import tempfile

from lab import FEATURES, HERE, build, checkout, links, staged
from replay import EARLY, MOD, PPP, insert, launch, metadata, missing_graph, published, require


def bounded(work, source, qemu):
    """These inputs never go to the legacy parser or an operating system."""
    outcomes = {}
    for arch in ("host", "arm"):
        with tempfile.TemporaryDirectory(dir=work) as d:
            root = Path(d)
            store = root / MOD
            store.mkdir(parents=True)
            (root / "proc").mkdir()
            (root / "proc/modules").write_bytes(b"")
            (root / "etc/modules.d").mkdir(parents=True)
            x, y = store / "x.ko", store / "y.ko"
            normal = metadata("x")
            scenarios = []

            def expect(label, args=("modprobe", "x"), code=255, out=b"", log=None):
                rc, stream, messages = launch(work, source, qemu, arch, "rust", root, args)
                require((rc, stream) == (code, out), f"failed {arch}/{label}")
                require(not log or log in messages, f"missing diagnostic {arch}/{label}")
                scenarios.append(label)

            for label, bad in (
                    ("empty", b""), ("truncated", normal[:-1]),
                    ("unknown-class", normal[:4] + b"\x03" + normal[5:]),
                    ("wrong-endian", normal[:5] + b"\x02" + normal[6:]),
                    ("wrong-type", normal[:16] + b"\x02" + normal[17:]),
                    ("missing-depends", normal.replace(b"depends=", b"missing=")),
                    ("duplicate-depends", normal.replace(b"parmtype", b"depends=")),
                    ("empty-dependency", metadata("x", "y,,z")),
                    ("dependency-budget", metadata("x", ",".join(["y"] * 16385))),
                    ("alias-budget", metadata("x", aliases=["t"] * 16384)),
                    ("self-edge", metadata("x", "x"))):
                x.write_bytes(bad)
                expect(label)
            x.write_bytes(metadata("x", "y"))
            y.write_bytes(metadata("y", "x"))
            expect("cycle", log=b"2 modules could not be probed")
            (root / "etc/modules.d/10-cycle").write_bytes(b"x\n")
            expect("boot-cycle", ("kmodloader",), 0, log=b"dependency not loaded")
            y.unlink()
            (store / "modules.builtin").write_bytes(b"y.ko\n")
            (store / "modules.builtin.modinfo").write_bytes(b"y.license=GPL\0")
            expect("builtin-edge", code=0, out=insert(x.read_bytes()))
            x.write_bytes(normal)
            (root / "x").write_bytes(b"unrelated working-directory file")
            expect("no-cwd-substitution", code=0, out=insert(normal))
            expect("explicit-insmod-file", ("insmod", "x"), 0, insert((root / "x").read_bytes()))
            with x.open("r+b") as f:
                f.truncate(16 * 1024 * 1024 + 1)
            expect("image-budget", ("insmod", str(MOD / "x.ko")), log=b"resource limit")
            x.unlink()
            os.mkfifo(x)
            expect("non-regular-metadata")
            x.unlink()
            x.write_bytes(normal)
            (root / "etc/modules.conf").write_bytes(b"#" * (1024 * 1024 + 1))
            expect("configuration-budget", log=b"resource limit")
            (root / "etc/modules.conf").unlink()
            (root / "proc/modules").write_bytes(b"incomplete row\n")
            expect("partial-proc-row", ("lsmod",), 0)
            outcomes[arch] = scenarios
    require(outcomes["host"] == outcomes["arm"], "scope mismatch")
    return outcomes["host"]


def trace(work, source, qemu):
    result = {}
    with tempfile.TemporaryDirectory(dir=work) as d:
        published(Path(d), source)
        for label, args in (("early", EARLY), ("full", ("kmodloader",)),
                            ("query", ("modinfo", "mt7915e")), ("ppp", PPP), ("empty", ("lsmod",))):
            for language in ("c", "rust"):
                p = sp.run([qemu, "-strace", "-L", source, work / "arm" / language / args[0], *args[1:]],
                           env={"LC_ALL": "C", "MEASURE": "1"}, cwd=d, capture_output=True,
                           timeout=40, check=True)
                lines = p.stderr.decode().splitlines()
                calls = Counter(m[1] for line in lines if (m := re.match(r"^\d+ ([a-z0-9_]+)\(", line)))
                require(calls["exit_group"] == 1, "QEMU trace unavailable")
                require(not any(calls[n] for n in ("init_module", "finit_module", "delete_module")),
                        "unexpected live operation")
                opens = [line for line in lines if re.match(r"^\d+ openat\(", line)]
                table = sum('modules.builtin.modinfo"' in line for line in opens)
                require(table == ((251 if language == "c" else 1) if label in ("query", "ppp") else 0),
                        f"unexpected table count: {label}/{language}")
                result[f"{label}/{language}"] = {
                    "calls": dict(calls), "builtin_info_opens": table,
                    "ko_opens": sum('.ko"' in line for line in opens)}
    return result


def mutations(work, source, qemu):
    """Compile real, one-edit variants; require the intended behavioral mismatch."""
    output = work / "mutants"
    root = output / "data"
    published(root, source)
    (root / "etc/modules.conf").write_bytes(b"blacklist pppoe\noptions slhc key=1\n")
    missing_graph(root / MOD)
    cmd = ("modprobe", "slhc")
    cases = (
        ("exists", "mod.rs", "ErrorKind::AlreadyExists => Ok(())",
         "ErrorKind::AlreadyExists => Err(e)", cmd, "e", 0),
        ("blacklist", "catalog.rs", "Some(files::Setting::Blacklist) => (Phase::Blacklisted",
         "Some(files::Setting::Blacklist) => (Phase::Available", ("modprobe", "pppoe"), "", 1),
        ("options", "plan.rs", "file.options.as_deref().unwrap_or_default()",
         'b""', cmd, "", 1),
        ("order", "plan.rs", "requests.sort_unstable_by(|a, b|",
         "requests.sort_unstable_by(|b, a|", ("modprobe", "-a", "slhc", "md5"), "", 1),
        ("diagnostic-roots", "plan.rs", "sort_requests(catalog, roots);",
         "sort_requests(catalog, roots); roots.reverse();", ("modprobe", "-a", "beta", "zed"), "", 2),
        ("diagnostic-descent", "plan.rs", "Some((_, Need::Known(child))) => path.extend(enter(*child))",
         "Some((_, Need::Known(_))) => {}", ("modprobe", "x"), "", 2),
        ("retry", "plan.rs", "!retry && self.seen_round", "false",
         ("modprobe", "-a", "ppp_generic", "slhc", "md5"), "0f", 0),
    )
    killed = []
    with checkout() as repo:
        staged(repo)
        directory = repo / "components/uci/src/kmod"
        shutil.copyfile(HERE / "fixture.rs", directory / "system.rs")
        for label, name, old, new, argv, codes, index in cases:
            expected = launch(work, source, qemu, "host", "c", root, argv, codes)
            require(expected == launch(work, source, qemu, "host", "rust", root, argv, codes),
                    f"invalid positive control: {label}")
            path = directory / name
            text = path.read_text()
            require(text.count(old) == 1, f"stale mutation: {label}")
            path.write_text(text.replace(old, new))
            dest = output / "host/rust"
            build(repo, dest / "kmodloader", features=FEATURES)
            links(dest)
            changed = launch(output, source, qemu, "host", "rust", root, argv, codes)
            require(expected[index] != changed[index], f"surviving mutant: {label}")
            killed.append(label)
            path.write_text(text)
    return killed


def layout(work, source):
    """One counterfactual: allocate storage for a file record in every slot."""
    from contextlib import chdir
    from measure import memory
    out = work / "inline"
    with checkout() as repo:
        staged(repo)
        directory = repo / "components/uci/src/kmod"
        shutil.copyfile(HERE / "fixture.rs", directory / "system.rs")
        path = directory / "catalog.rs"
        text = path.read_text()
        for old, new in (("File(Box<FileModule>),", "File(FileModule),"),
                         ("State::File(Box::new(file))", "State::File(file)")):
            require(text.count(old) == 1, "stale inline control")
            text = text.replace(old, new)
        path.write_text(text)
        build(repo, out / "kmodloader", features=FEATURES,
              link=[work / "meter.o", "-Wl,--wrap=malloc,--wrap=calloc,--wrap=realloc"])
        links(out)
    result = {}
    with tempfile.TemporaryDirectory(dir=work) as d, chdir(d):
        published(Path(d), source)
        for label, args in (("early", EARLY), ("full", ("kmodloader",)),
                            ("query", ("modinfo", "mt7915e")), ("ppp", PPP)):
            plain = ([work / "host/rust" / args[0], *args[1:]], None)
            result[label] = memory(plain, ([out / args[0], *args[1:]], None))
    return result
