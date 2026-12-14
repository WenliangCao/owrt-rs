"""Temporary alternatives and deliberately incorrect writer controls."""
import json
import lzma
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile

from lab import PROJECT, commands, digest, env_path, require, run, rust_build


def copy_crate(repo, name):
    rel = Path("components") / name
    shutil.copytree(PROJECT / rel, repo / rel, ignore=shutil.ignore_patterns("target"))
    return repo / rel


def replace(text, old, new):
    require(text.count(old) == 1, "unexpected experiment seam: " + old)
    return text.replace(old, new)


def scalar_copy(repo, work):
    path = repo / "components/fwtool/src/crc.rs"
    text = path.read_text()
    start = text.index("        for i in 0..256")
    end = text.index("        Self { bytes", start)
    scalar = (text[:start] + text[end:]).replace("; 4]", "; 1]")
    start = scalar.index("        let (words, tail)")
    end = scalar.index("        for &b in tail")
    scalar = scalar[:start] + "        let tail = data;\n" + scalar[end:]
    path.write_text(scalar)
    try:
        rust_build(repo, work / "scalar/fwtool")
        rust_build(repo, work / "scalar-arm/fwtool", target=True)
    finally:
        path.write_text(text)


def writer_controls(crate):
    """Tests must fail on an actual wrong wire encoding, not a build error."""
    path = crate / "src/format.rs"
    original = path.read_text()
    cases = {
        "size-order": ("(size as u32).to_be_bytes()", "(size as u32).to_le_bytes()"),
        "padding": ("trailer[9..12].fill(0)", "trailer[9..12].fill(1)"),
        "type": ("Kind::Signature => 0,", "Kind::Signature => 9,"),
        "crc-order": ("tables.update(prefix, body).to_be_bytes()",
                      "tables.update(prefix, body).to_le_bytes()"),
        "lookahead": ("start..=start + max", "start..start + max"),
    }
    try:
        for label, (old, new) in cases.items():
            path.write_text(replace(original, old, new))
            p = sp.run(["sh", PROJECT / "tools/cargo.sh", "test", "--lib", "--locked", "--offline",
                        "--manifest-path", crate / "Cargo.toml", "sealed_bytes_and_one_byte_lookahead"],
                       capture_output=True, text=True)
            require(p.returncode == 101 and "sealed_bytes_and_one_byte_lookahead ... FAILED" in p.stdout,
                    label + " undetected or did not build: " + p.stderr[-300:])
    finally:
        path.write_text(original)
    return list(cases)


def shared_copy(repo, work):
    # Only the temporary copy gains an applet. Keep the actual UCI sources,
    # package ownership and shipping entry independent of this experiment.
    uci = copy_crate(repo, "uci")
    copy_crate(repo, "platform")
    base = work / "uci-only/uci"
    shared = work / "combined/uci"
    rust_build(repo, base, target=True, crate="uci")
    manifest = uci / "Cargo.toml"
    manifest.write_text(replace(manifest.read_text(), "[dependencies]",
                                '[dependencies]\nlibc = "=0.2.191"\n'
                                'owrt-fwtool = { path = "../fwtool" }'))
    lock = uci / "Cargo.lock"
    ledger = (repo / "components/fwtool/Cargo.lock").read_text()
    fwtool, = [b for b in ledger.split("\n\n") if 'name = "owrt-fwtool"' in b]
    current = replace(lock.read_text(), '[[package]]\nname = "owrt-platform"',
                      fwtool + '\n\n[[package]]\nname = "owrt-platform"')
    lock.write_text(replace(current, ' "owrt-platform",', ' "libc",\n "owrt-fwtool",\n "owrt-platform",'))
    entry = uci / "platform/entry.rs"
    fw = (repo / "components/fwtool/platform/entry.rs").read_text()
    bridge = fw[fw.index("pub unsafe extern"):].replace("fn main(", "fn image_main(")
    dispatch = '''
    if args.clone().next().is_some_and(|p| p.rsplit(|&b| b == b'/').next() == Some(b"fwtool".as_slice())) {
        // SAFETY: forward the untouched caller's startup argv exactly once.
        return unsafe { image_main(argc, argv) };
    }
'''
    entry.write_text(replace(entry.read_text(), '    #[cfg(feature = "kmodloader")]',
                             dispatch + '    #[cfg(feature = "kmodloader")]') + "\n" + bridge)
    rust_build(repo, shared, target=True, crate="uci")
    (shared.parent / "fwtool").hardlink_to(shared)
    qemu = env_path("QEMU")
    outputs = [sp.run([qemu, "-0", "uci", executable, "-h"], capture_output=True) for executable in (base, shared)]
    require(outputs[0].stdout == outputs[1].stdout and outputs[0].stderr == outputs[1].stderr and
            outputs[0].returncode == outputs[1].returncode, "UCI dispatch drift")


def prototypes(work):
    with tempfile.TemporaryDirectory(dir=work) as folder:
        repo = Path(folder)
        fwtool = copy_crate(repo, "fwtool")
        controls = writer_controls(fwtool)
        scalar_copy(repo, work)
        shared_copy(repo, work)
    inputs = env_path("INPUTS")
    actual = inputs / "v041.bin"
    expected = sp.check_output([*commands(work)["host"][0], "-i", "-", actual])
    for arch in ("scalar", "scalar-arm", "combined"):
        cmd = [work / arch / "fwtool", "-i", "-", actual]
        if arch != "scalar":
            cmd.insert(0, env_path("QEMU"))
        require(sp.check_output(cmd) == expected, arch + " input mismatch")
    layouts = {}
    for name in ("uci-only/uci", "combined/uci", "arm/fwtool", "scalar-arm/fwtool"):
        p = work / name
        layouts[name] = {"bytes": p.stat().st_size, "xz": len(lzma.compress(p.read_bytes(), filters=[{
                             'id': lzma.FILTER_LZMA2, 'preset': 9, 'dict_size': 262144}])),
                         "sha256": digest(p)}
    return {"writer_controls": controls, "screen": layouts}


if __name__ == "__main__":
    print(json.dumps(prototypes(Path(sys.argv[1]).resolve()), indent=2))
