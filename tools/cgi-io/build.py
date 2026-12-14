"""Build disposable, local differential witnesses. Never install a witness.

Only the fixture's own file and fixed argv printer are allowed. The production
CGI does not expose an alternate socket, executable, ACL or digest mode.
"""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess as sp

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
UPSTREAM = "cgi-io-2026.07.21~31cb3c89"
SOURCE_SHA = "ecb2ce93b5f62d9fa35ca2b514faa5ef14e462d782bc1dd0de0e4b2ecabcec71"


def check(ok, detail):
    if not ok:
        raise ValueError(detail)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def replace(text, old, new):
    check(text.count(old) == 1, f"source seam changed: {old!r}")
    return text.replace(old, new)


def compile_c(source, busybox, out, paths, meter, compiler):
    check(sha(source) == SOURCE_SHA, "wrong upstream tar.zst (tools/aarch64/sources.tsv)")
    for file in ("main.c", "util.h", "util.c", "multipart_parser.c", "multipart_parser.h"):
        data = sp.check_output(["tar", "--zstd", "-xOf", source, f"{UPSTREAM}/{file}"])
        (out / file).write_bytes(data)
    main = (out / "main.c").read_text()
    # Upstream's UNIT_TESTING removes libubus. Substitute a *narrower*
    # fixture allowlist for its unconditional true, and no global uloop.
    main = replace(main, "#include <libubus.h>", "#include <time.h>\n#include <limits.h>")
    main = replace(main, "#include <libubox/blobmsg.h>", "")
    main = replace(main, "uloop_done();", "(void)0;")
    main = replace(main, "#ifdef UNIT_TESTING\n\treturn true;", r'''#ifdef UNIT_TESTING
    if (!sid || strcmp(sid, "fixture") || !obj) return false;
    if (!strcmp(scope, "cgi-io")) return true;
    if (strcmp(scope, "file")) return false;
    if (!strcmp(func, "exec"))
        return !strcmp(obj, PROBE) || !strcmp(obj, PROBE " exact");
    return !strcmp(obj, TARGET) || !strcmp(obj, EXTRA);''')
    main = replace(main, 'execl("/bin/busybox",', 'execl(BUSYBOX,')
    main = replace(main, 'execl("/sbin/sysupgrade",', 'execl(PROBE,')
    (out / "main.c").write_text(main)
    defines = [f'-D{k}="{v}"' for k, v in {**paths, "BUSYBOX": busybox}.items()]
    for label, flags in [("c", []), ("c-meter", meter)]:
        if flags is None:
            continue
        sp.run([compiler, "-Os", "-std=gnu99", "-DUNIT_TESTING", *defines,
                "main.c", "util.c", "multipart_parser.c", "-o", label, *flags],
               cwd=out, check=True)


def rust_build(tree, out, destination, extra_flags=(), *, checked=False):
    manifest = tree / "httpd/Cargo.toml"
    # -- passes link instrumentation only to this bin, not its dependencies.
    # The additional mixed-ABI replay is correctness-only: enable debug
    # assertions. Keep all timed or metered host programs in release.
    profile = ["--profile", "dev"] if checked else ["--release"]
    command = ["sh", REPO / "tools/cargo.sh", "rustc", "--locked", *profile,
               "--bin", "httpd-rs", "--message-format", "json-render-diagnostics",
               "--manifest-path", manifest]
    if extra_flags:
        command.append("--")
        command.extend(f"-Clink-arg={flag}" for flag in extra_flags)
    log = sp.check_output(command, cwd=REPO, text=True)
    artifact, = [r["executable"] for r in map(json.loads, log.splitlines())
                 if r.get("executable") and r["target"]["name"] == "httpd-rs"]
    shutil.copyfile(artifact, out / destination)
    (out / destination).chmod(0o700)


def compile_rust(out, paths, meter, producer, *, checked):
    tree = out / "components"
    for crate in ("platform", "ubus", "httpd"):
        shutil.copytree(REPO / "components" / crate, tree / crate,
                        ignore=shutil.ignore_patterns("target", ".git"))
    cgi = tree / "httpd/src/cgi_io"
    mod = cgi / "mod.rs"
    form = cgi / "form.rs"
    witness = r'''
    if sid != b"fixture" { return false; }
    match grant {
        Grant::Entry(_) => true,
        Grant::Read(p) | Grant::Write(p) => p == b"TARGET" || p == b"EXTRA",
        Grant::Exec(p) => p == b"PROBE" || p == b"PROBE exact",
    }
'''
    for key, path in paths.items():
        witness = witness.replace(key, str(path))
    text = mod.read_text()
    # Substitute exactly one call, keeping the original grant construction
    # and routing in the code under test. Never patch the checked-out tree.
    mod.write_text(replace(text, "session_access(&mut bus, sid, grant)", "{" + witness + "}")
                   .replace("let mut bus = None;", "").replace("drop(bus);", ""))
    form.write_text(replace(form.read_text(), 'c"/sbin/sysupgrade"', f'c"{paths["PROBE"]}"'))
    if producer:
        platform = tree / "platform/src/httpd.rs"
        call = "unsafe { execve(program.as_ptr(), args.as_ptr(), envp.as_ptr()) };"
        marker = 'unsafe extern "C" { fn producer_snapshot(); } unsafe { producer_snapshot() };'
        platform.write_text(replace(platform.read_text(), call, marker + call))
        rust_build(tree, out, "rust-meter", meter)
        return
    # Only the disposable replay has unused wire functions.
    rust_build(tree, out, "rust", checked=checked)
    if meter:
        rust_build(tree, out, "rust-meter", meter)

    upload = cgi / "upload.rs"
    text = upload.read_text()
    for stmt in ("md5.update(chunk);", "sha256.update(chunk);"):
        text = replace(text, stmt, "")
    text = replace(text, "if len == 0 {", '''
                // Competing prototype: hash both in a single traversal of
                // the held, anonymous inode, without reopening by path.
                use std::io::Read;
                temp.rewind().unwrap();
                let mut buf = [0; 8192];
                loop {
                    let n = temp.read(&mut buf).unwrap();
                    if n == 0 { break; }
                    md5.update(&buf[..n]);
                    sha256.update(&buf[..n]);
                }
                if len == 0 {''')
    upload.write_text(text)
    rust_build(tree, out, "reread", checked=checked)


def build(out, source, busybox, extra, *, metered=True, producer=False, arm=False):
    compiler = "cc"
    if arm:
        check(not metered and not producer, "no mixed-architecture measurements")
        check(os.environ.get("CARGO_BUILD_TARGET") == "aarch64-unknown-linux-musl",
              "use an AArch64 SDK build environment")
        compiler = os.environ["CC_aarch64_unknown_linux_musl"]
    else:
        check(not os.environ.get("CARGO_BUILD_TARGET"), "use a host build environment")
    check(all(re.fullmatch(r"/[A-Za-z0-9._/-]+", str(v)) for v in (out, busybox, extra)),
          "use fixture paths without spaces or shell metacharacters")
    check("huacnlee/cargo" in sp.check_output(["cargo", "-V"], text=True), "cargo fork")
    check(set(["md5sum", "sha256sum"]).issubset(
        sp.check_output([busybox, "--list"], text=True).splitlines()), "BusyBox applets")
    probe = out / "probe"
    sp.run(["cc", "-Os", "-Wall", "-Wextra", "-Werror", HERE / "probe.c", "-o", probe],
           check=True)
    paths = dict(PROBE=probe, TARGET=out / "target", EXTRA=extra)
    meter = None
    if metered:
        obj = out / "meter.o"
        define = ["-DCGI_PRODUCER"] if producer else []
        sp.run(["cc", "-O2", "-fPIC", *define, "-c", HERE / "meter.c", "-o", obj], check=True)
        meter = [obj, "-Wl,--wrap=malloc,--wrap=calloc,--wrap=realloc,--wrap=fork"]
    compile_c(source, busybox, out, paths, meter, compiler)
    compile_rust(out, paths, meter, producer, checked=arm)
