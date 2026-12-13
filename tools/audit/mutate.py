"""Targeted, single-edit sensitivity checks on disposable git archives.

python3 -B tools/audit/mutate.py NEW_OUTPUT
Not broad mutation coverage. Never count build failures as detections.
"""
import argparse
import os
from pathlib import Path
import subprocess as sp

from offline import cargo, snapshot


def cases(old):
    # Crate, module, label, unique context, replacement, test filters.
    return [
        ('ubus', 'digest.rs', 'block-padding',
         'if self.used >= 56',
         'if self.used > 56', ['digest::tests']),
        ('ubus', 'digest.rs', 'length',
         'self.bit_len.to_le_bytes()',
         'self.bit_len.to_be_bytes()', ['digest::tests']),
        ('ubus', 'digest.rs', 'reader-error',
         'Err(error) => return Err(error),',
         'Err(_) => return Ok(digest.finish()),', ['digest::tests']),
        ('procd', 'sys.rs', 'skip-file',
         'md5(&data)' if old else 'owrt_ubus::digest::md5_reader(&mut file)',
         'md5(&data[..0])' if old else 'owrt_ubus::digest::md5_reader(&mut std::io::Read::take(&mut file, 0))', ['digest_tests']),
        ('uci', 'model.rs', 'clone-same-size',
         'dst.copy_from_slice(src);',
         'dst.fill(0);', []),
        ('uci', 'show.rs', 'section-number',
         'self.type_list[ti].1 += 1;' if old else '*n += 1;',
         'if s.anonymous { self.type_list[ti].1 += 1; }' if old else 'if s.anonymous { *n += 1; }', []),
        ('uci', 'show.rs', 'delimiter',
         'out.write_all(&self.delimiter)',
         'out.write_all(b" ")', []),
        ('uci', 'show.rs', 'quote',
         'if c != b\'\\\'\' {' if old else 'crate::export::write_escaped(out, v)',
         'if true {' if old else 'out.write_all(v)', []),
        ('logd', 'ring.rs', 'id-match',
         'i64::from(record.id) >= min',
         'i64::from(record.id) > min', ['ring::tests']),
        ('logd', 'ring.rs', 'rollover',
         'self.next_id.wrapping_add(1)',
         'self.next_id.saturating_add(1)', ['ring::tests']),
        ('ubus', 'json.rs', 'escape-slash',
         "b'/' => out.push(b'/'),",
         "b'/' => out.push(b'_'),", ['json::tests']),
        ('ubus', 'json.rs', 'escaped-backspace',
         "b'b' => out.push(8),",
         "b'b' => out.push(7),", ['json::tests']),
        ('ubus', 'blob.rs', 'short-int',
         'self.msg_open(MsgType::Int16, name)' if old else 'self.msg_field(MsgType::Int16 as u32, name,',
         'self.msg_open(MsgType::Int32, name)' if old else 'self.msg_field(MsgType::Int32 as u32, name,', ['blob::tests', 'convert::tests']),
        ('reload-config', 'engine.rs' if old else 'md5.rs', 'hex-invalid',
         'if !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {' if old else 'if !hex.iter().all(u8::is_ascii_hexdigit) {',
         'if false {' if old else 'if false {', ['engine::tests']),
        ('reload-config', 'engine.rs' if old else 'md5.rs', 'hex-case',
         'digest.to_ascii_lowercase()' if old else 'hex.make_ascii_lowercase();',
         'digest.to_owned()' if old else '', ['engine::tests']),
        ('reload-config', 'engine.rs', 'ignore-removed',
         'current.get(&entry.name) != Some(&entry.digest)',
         'current.get(&entry.name).is_some_and(|d| d != &entry.digest)', ['engine::tests']),
        ('reload-config', 'engine.rs', 'dedup-old',
         '.filter(|entry| current.get(&entry.name) != Some(&entry.digest))',
         '.filter(|entry| current.get(&entry.name) != Some(&entry.digest)).filter({ let mut seen=std::collections::BTreeSet::new();move |entry|seen.insert(entry.name.clone()) })', ['engine::tests']),
        ('ubus', 'blob.rs', 'embedded-nul',
         'let end = value.iter().position(|&b| b == 0).unwrap_or(value.len());' if old else 'let value = CStr::from_bytes_until_nul(value).map_or(value, CStr::to_bytes);',
         'let end = value.len();' if old else '', ['blob::tests', 'convert::tests']),
        ('ubus', 'blob.rs', 'unknown-tag',
         'self.open(ty, true)' if old else 'self.append_field(ty, name.as_bytes(), data, false)',
         'self.open(ty.min(8), true)' if old else 'self.append_field(ty.min(8), name.as_bytes(), data, false)', ['blob::tests', 'convert::tests']),
        ('ubus', 'json.rs', 'surrogate',
         '0x10000 + ((code - 0xD800)',
         '0x10001 + ((code - 0xD800)', ['json::tests']),
    ]


def test(tree, crate, filters, log):
    flags = ["--lib"] if crate in ("procd", "ubus") else []
    try:
        run = cargo(tree / "components" / crate, "test", *flags, "--", *filters,
                    "--test-threads=1", capture_output=True, text=True, timeout=120)
    except sp.CalledProcessError as exc:
        run = exc
    output = run.stdout
    log.write_text(output + "\n" + run.stderr)
    failed = [line[5:].split(" ...")[0] for line in output.splitlines()
              if line.startswith("test ") and line.endswith(" ... FAILED")]
    if run.returncode:
        if not failed or "test result: FAILED." not in output or "panicked at" not in output:
            raise RuntimeError(f"invalid trial; inspect {log.name}")
    elif " ... ok" not in output:
        raise RuntimeError(f"no positive control; inspect {log.name}")
    return failed


def check(tree, rev, old):
    rows = cases(old)
    sha = snapshot(tree, rev, "components")
    clean = set()
    killed = 0
    for crate, module, label, before, after, filters in rows:
        path = tree / "components" / crate / "src" / module
        text = path.read_text()
        if text.count(before) != 1:
            raise ValueError((label, "unexpected mutation site"))
        group = (crate, *filters)
        if group not in clean:
            if test(tree, crate, filters, tree / f"control-{len(clean)}.log"):
                raise RuntimeError((crate, filters, "control failed"))
            clean.add(group)
        try:
            path.write_text(text.replace(before, after))
            failures = test(tree, crate, filters, tree / f"{label}.log")
        finally:
            path.write_text(text)
        killed += bool(failures)
        print(label, ", ".join(failures) or "survived", flush=True)
    print(sha, killed, "/", len(rows), "detected", flush=True)
    return killed


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("output", type=Path)
    p.add_argument("--candidate", default="HEAD")
    args = p.parse_args()
    if os.environ.get("CARGO_BUILD_TARGET"):
        raise ValueError("use a native Linux host")
    root = args.output.resolve()
    root.mkdir()
    os.environ["TMPDIR"] = str(root)
    before = check(root / "old", "9ff2a206", True)
    after = check(root / "new", args.candidate, False)
    if (before, after) != (8, 20):
        raise ValueError((before, after))


if __name__ == "__main__":
    main()
