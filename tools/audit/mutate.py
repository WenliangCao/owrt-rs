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
        # Deduplicate the output of the real predicate, including pending publications.
        ('reload-config', 'engine.rs', 'dedup-old',
         '.map(|entry| entry.name.',
         '.filter({ let mut seen = std::collections::BTreeSet::new(); '
         'move |entry| seen.insert(entry.name.clone()) }).map(|entry| entry.name.', ['engine::tests']),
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


def boundary_cases():
    # Keep the candidate implementation fixed; swap only the corresponding test modules.
    keys = [
        ("allow-equal-tail", "name < &key", "name <= &key"),
        ("forget-order", "self.by_key.is_none() &&",
         "self.by_key.as_ref().is_none_or(Vec::is_empty) &&"),
        ("lose-first-key", "index.len()..=n", "index.len().max(1)..=n"),
        ("merge-key", "if entries[index[at].1].0 == key {", "if true {"),
    ]
    ids = [
        ("skip-map-tail", "result = new;", "result = new; break;"),
        ("omit-separator", "new.len() < rest.len() && ", ""),
        ("sorted-only", ".map(str::trim_start).is_sorted()", ".next().is_some()"),
        ("ignore-map-header", '.eq(["old", "new"])', ".count() == 2"),
        ("allow-null-id", " && id.bytes().any(|byte| byte != b'0')", ""),
        ("reject-indentation", "line.trim().split_at_checked", "line.split_at_checked"),
    ]
    dns = [
        ("keep-old-target", "target - reduction", "target"),
        ("ignore-removed-name", "range.contains(&target)", "false"),
        ("any-answer-only", "(ALL, true)", "(&[Section::Answer], true)"),
        ("ignore-rr-class", "if rr.class != 1 => false", "if false => false"),
    ]
    wire = [
        ("owner-case", "head.eq_ignore_ascii_case(label)", "(head == label)"),
        ("invalid-owner-is-miss", ")?;\n        Ok(matches!(rest, Some([])))",
         ").unwrap_or_default();\n        Ok(matches!(rest, Some([])))"),
        ("wire-length", "expanded >= MAX_NAME_LEN", "expanded > MAX_NAME_LEN"),
        ("cursor-tail", "end(packet, next, extra)", "end(packet, next, extra.saturating_sub(1))"),
        ("hop-limit", "hops > 255", "hops >= 255"),
    ]
    policy = [
        ("match-inside-label", "1 + usize::from(labels[0])", "1"),
        ("literal-suffix", "labels.eq_ignore_ascii_case(&domain[..end])", "labels == &domain[..end]"),
        ("empty-opt-only", "packet.copy_within(range, question_end);",
         "packet.copy_within(range.start..range.start + 11, question_end);"),
    ]
    tcp = [
        ("second-bogus-event", "let bogus_candidate = if has_cache_sink {",
         "let bogus_candidate = if has_cache_sink && cache_failed {"),
        ("omit-cache-failure-ede", ".or(cache_failed.then_some(0))", ""),
    ]
    # Do not select TCP listener tests. The earlier module lacks the new
    # failure case; the other pure fixtures are controls on both revisions.
    sink = ['completion_sink_precedes_filter', 'bogus_cache_event_keeps_matching_owner',
            'clipped_tcp_rr_runs_bogus', 'failed_sink_preserves_servfail']
    return ([('ubus', 'json.rs', *row, ['json::tests::']) for row in keys]
            + [('owrt-tools', 'history.rs', *row, ['history::tests::']) for row in ids]
            + [('dnsmasq', 'dns/reply.rs', *row, ['dns::reply::tests::']) for row in dns]
            + [('dnsmasq', 'dns/wire.rs', *row, ['dns::wire::tests::']) for row in wire]
            + [('dnsmasq', 'dns/process.rs', *row, ['dns::process::tests::']) for row in policy]
            + [('dnsmasq', 'dns/tcp_service.rs', *row, sink) for row in tcp])


def dhcp_cases():
    # Freeze the v0.4.1 production parser and serialization, compare test suites.
    parse = [
        ("first-address", "host.address = Some(address);", "host.address.get_or_insert(address);"),
        ("only-first-check", "if existing.iter().any(", "if host.address.is_none() && existing.iter().any("),
        ("reject-repeat-in-row", "if existing.iter().any(",
         "if host.address == Some(address) || existing.iter().any("),
    ]
    staged = [
        ("wrong-line", "line: Some(self.line_number),", "line: Some(self.line_number + 1),"),
        ("ignore-base", "hosts: base.to_vec(),\n            base_hosts: base.len(),",
         "hosts: base[..0].to_vec(),\n            base_hosts: 0,"),
        ("options-order", ".insert(0, DhcpOption::parse", ".push(DhcpOption::parse"),
        ("host-order", ".insert(0, HostFiles::parse_row", ".insert(generation.hosts.len() - generation.base_hosts, HostFiles::parse_row"),
    ]
    sync = [
        ("drop-inline", "hosts: main_hosts.to_vec(),", "hosts: main_hosts[..0].to_vec(),"),
        ("sync-order", "report.hosts.insert(0, host)", "report.hosts.push(host)"),
        ("sync-line", "line: Some(lineno),", "line: Some(lineno + 1),"),
        ("allow-unsupported", "matches!(error.kind, HostFileErrorKind::Unsupported(_))",
         "false && matches!(error.kind, HostFileErrorKind::Unsupported(_))"),
    ]
    lease = [
        ("extension-order", "in self.active_newest_first() {\n            for (name, value)",
         "in self.active_newest_first().into_iter().rev() {\n            for (name, value)"),
        ("swap-sections", '("agent-info", &lease.agent_id),\n                ("vendorclass", &lease.vendor_class),',
         '("vendorclass", &lease.vendor_class), ("agent-info", &lease.agent_id),'),
    ]
    files = ['dhcp::files_runtime::tests::', 'config::dhcp::host_files::tests::',
             'config::dhcp::host::tests::']
    return ([('dnsmasq', 'config/dhcp_host.rs', *row, files) for row in parse]
            + [('dnsmasq', 'dhcp/files_runtime.rs', *row, files) for row in staged]
            + [('dnsmasq', 'config/dhcp_host_files.rs', *row, files) for row in sync]
            + [('dnsmasq', 'dhcp/lease.rs', *row, ['dhcp::lease::tests::']) for row in lease])


def reply_cases():
    # Same reply implementation. Compare projections a caller can actually see,
    # including empty DATA, absent DATA and a single frame carried in Many.
    rows = [
        ("absent-status", "code,\n            data: Payloads::Many(Vec::new()),",
         "code: 0,\n            data: Payloads::Many(Vec::new()),"),
        ("one-bytes", "Payloads::One(Cow::Owned(data))", 'Payloads::One(Cow::Borrowed(b""))'),
        ("constant-bytes", "Payloads::One(Cow::Borrowed(data))", 'Payloads::One(Cow::Borrowed(b""))'),
        ("blob-copy", "data: Payloads::Blob(data),", "data: Payloads::One(Cow::Owned(data.payload().to_vec())),"),
        ("many-length", "Self::Many(data) => data.len(),", "Self::Many(data) => data.len() + 1,"),
        ("one-no-single", "Self::One(data) => Some(data),", "Self::One(_) => None,"),
        ("no-empty-blob", "Some(data.payload()),\n            Self::Many",
         "(!data.payload().is_empty()).then_some(data.payload()),\n            Self::Many"),
        ("first-only", "if data.len() == 1 => Some(&data[0]),", "if !data.is_empty() => Some(&data[0]),"),
        ("missing-one-iter", "Self::One(data) => (Some(data), &[]),", "Self::One(_) => (None, &[]),"),
        ("missing-blob-iter", "Self::Blob(data) => (Some(data.payload()), &[]),", "Self::Blob(_) => (None, &[]),"),
        ("reversed-many", "many.iter().map(Vec::as_slice)", "many.iter().rev().map(Vec::as_slice)"),
        ("unchecked-one", "assert_eq!(index, 0);\n                data\n", "data\n"),
        ("unchecked-blob", "assert_eq!(index, 0);\n                data.payload()", "data.payload()"),
        ("many-index", "Self::Many(data) => &data[index],", "Self::Many(data) => &data[0],"),
    ]
    return [('rpcd', 'reply.rs', *row, ['reply::tests::']) for row in rows]


def host_source_trial(tree, rev, prior=False):
    # Vary only the two file-source fixtures on a single implementation.
    # The former test inspects the first ambient entry: inject a known
    # nonempty system file in the disposable archive on BOTH sides.
    sha = snapshot(tree, rev, "components")
    file = Path("components/dnsmasq/src/main.rs")
    path = tree / file
    text = path.read_text()
    if prior:
        source = tree / "old-tests"
        stamp = snapshot(source, "9ff2a206", str(file))
        print("testing host sources with fixtures from", stamp)
        old = (source / file).read_text()
        left = "    #[test]\n    fn no_hosts_keeps_explicit_addn_hosts"
        right = "    #[test]\n    fn ordinary_hosts_diagnostics_include_the_source"
        for body in (old, text):
            if body.count(left) != 1 or body.count(right) != 1:
                raise ValueError("ambiguous host fixture boundary")
        text = text[:text.index(left)] + old[old.index(left):old.index(right)] + text[text.index(right):]
    site = 'const SYSTEM_HOSTS: &str = "/etc/hosts";'
    if text.count(site) != 1:
        raise ValueError("missing system source")
    (path.parents[1] / "audit-default-hosts").write_text("192.0.2.41 default.test\n")
    path.write_text(text.replace(site, 'const SYSTEM_HOSTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/audit-default-hosts");'))
    edits = [
        ("ordinary-ttl", "(index + 1) as u32,\n                local_ttl,",
         "(index + 1) as u32,\n                0,"),
        ("ordinary-source", "(index + 1) as u32,\n                local_ttl,",
         "(index + 2) as u32,\n                local_ttl,"),
        ("system-ttl", "input.system_file,\n            0,\n            local_ttl,",
         "input.system_file,\n            0,\n            0,"),
        ("system-source", "input.system_file,\n            0,", "input.system_file,\n            77,"),
        ("ignore-no-hosts", "if !config.no_hosts {\n        read(", "if true {\n        read("),
        ("no-system-file", "if !config.no_hosts {\n        read(", "if false {\n        read("),
        ("drop-first-extra", "config.addn_hosts.iter().enumerate() {",
         "config.addn_hosts.iter().enumerate().skip(1) {"),
    ]
    filters = ["daemon::tests::no_hosts_keeps_explicit_addn_hosts",
               "daemon::tests::hosts_receive_the_final_local_ttl"]
    return trials(tree, sha, [('dnsmasq', 'main.rs', *row, filters) for row in edits])


def interface_cases():
    # As in the reply controls, freeze main and vary only the test module.
    edits = [
        ("metric-width", 'b.msg_u32("metric", self.metric);',
         'b.msg_u16("metric", self.metric as u16);'),
        ("duplicate-dynamic", 'b.msg_bool("dynamic", self.dynamic);',
         'b.msg_bool("dynamic", self.dynamic).msg_bool("dynamic", self.dynamic);'),
        ("missing-neighbors", 'let a = b.msg_open_array("neighbors");\n'
         '        self.config_ip.dump_neighbors(b, enabled);',
         'let a = b.msg_open_array("neighbor");\n        self.config_ip.dump_neighbors(b, enabled);'),
        ("inactive-kind", 'b.msg_open_table("inactive")', 'b.msg_open_array("inactive")'),
        ("data-kind", 'b.msg_open_table("data")', 'b.msg_open_array("data")'),
        ("addresses-update", 'b.msg_string("", "addresses");', 'b.msg_string("", "address");'),
        ("overwrite-routes", 'self.updated & updated::ROUTE', 'self.updated & updated::PREFIX'),
        ("inactive-dns", 'let a = b.msg_open_array("dns-server");\n'
         '        self.config_ip.dump_dns_servers(b, false);',
         'let a = b.msg_open_array("dns");\n        self.config_ip.dump_dns_servers(b, false);'),
        ("setup-pending", 'self.state == State::Setup', 'self.state == State::Teardown'),
        ("address-order", 'self.config_ip.dump_addresses(b, false, enabled);\n'
         '        self.proto_ip.dump_addresses(b, false, enabled);',
         'self.proto_ip.dump_addresses(b, false, enabled);\n'
         '        self.config_ip.dump_addresses(b, false, enabled);'),
        ("address-mask", 'b.msg_u32("mask", a.mask as u32);', 'b.msg_u32("mask", 0);'),
        ("empty-source", 'b.msg_string("source", &format!("{}/{}", r.source, r.sourcemask));', ''),
        ("phantom-mtu", 'if r.flags & devroute::MTU != 0 {', 'if true {'),
        ("discard-inactive-default", 'self.no_defaultroute == enabled && r.mask == 0',
         'self.no_defaultroute && r.mask == 0'),
        ("reverse-mask", 'b.mask.cmp(&a.mask)', 'a.mask.cmp(&b.mask)'),
        ("reverse-table", 'a.table.cmp(&b.table)', 'b.table.cmp(&a.table)'),
        ("reverse-source", 'key_bytes(a.source).cmp(&key_bytes(b.source))',
         'key_bytes(b.source).cmp(&key_bytes(a.source))'),
        ("compare-family", 'key_bytes(a.target).cmp(&key_bytes(b.target))',
         'a.target.cmp(&b.target)'),
        ("compare-gateway", 'key_bytes(a.target).cmp(&key_bytes(b.target))',
         'key_bytes(a.target).cmp(&key_bytes(b.target)).then(a.nexthop.cmp(&b.nexthop))'),
        ("empty-error-data", 'if !err.data.is_empty() {', 'if true {'),
    ]
    return [('netifd', 'interface.rs', *row, ['interface::tests::']) for row in edits]


def location(tree, crate):
    return tree / ("tools" if crate == "owrt-tools" else "components") / crate


def boundary_trial(tree, rev, rows, tests=None):
    paths = ["components", "tools/owrt-tools"]
    if any(row[0] == "rpcd" for row in rows):
        paths.append("packaging/openwrt/owrt-rpcd/files/owrt-rpcd-compat.json")
    sha = snapshot(tree, rev, *paths)
    if tests:
        source = tree / "prior"
        modules = {location(Path(), crate) / "src" / module for crate, module, *_ in rows}
        wire = Path("components/dnsmasq/src/dns/wire.rs")
        if wire in modules:
            # This test module is external. Never replace the wire implementation.
            modules.remove(wire)
            modules.add(wire.with_name("wire_tests.rs"))
        modules = sorted(modules)
        stamp = snapshot(source, tests, *map(str, modules))
        print("testing fixed production with modules from", stamp)
        marker = "#[cfg(test)]\nmod tests {"
        for module in modules:
            path = tree / module
            old = (source / module).read_text()
            if module.name == "wire_tests.rs":
                path.write_text(old)
                continue
            new = path.read_text()
            if old.count(marker) != 1 or new.count(marker) != 1:
                raise ValueError(("ambiguous test boundary", module))
            path.write_text(new.split(marker)[0] + marker + old.split(marker)[1])
    return trials(tree, sha, rows)


def test(tree, crate, filters, log):
    flags = ["--lib"] if crate in ("procd", "ubus", "dnsmasq") else []
    if crate == "netifd":
        flags = ["--bin", "netifd-rs"]
    if crate == "dnsmasq" and filters and filters[0].startswith("daemon::"):
        flags = ["--bin", "dnsmasq-rs"]
    try:
        run = cargo(location(tree, crate), "test", *flags, "--", *filters,
                    "--test-threads=1", capture_output=True, text=True, timeout=120)
    except sp.CalledProcessError as exc:
        run = exc
    output = run.stdout
    log.write_text(output + "\n" + run.stderr)
    failed = [line[5:].split(" ...")[0] for line in output.splitlines()
              if line.startswith("test ") and line.endswith(" ... FAILED")]
    if run.returncode:
        assertion = "panicked at" in output or "note: test did not panic as expected" in output
        if not failed or "test result: FAILED." not in output or not assertion:
            raise RuntimeError(f"invalid trial; inspect {log.name}")
    elif " ... ok" not in output:
        raise RuntimeError(f"no positive control; inspect {log.name}")
    return failed


def check(tree, rev, old):
    rows = cases(old)
    sha = snapshot(tree, rev, "components")
    return trials(tree, sha, rows)


def trials(tree, sha, rows):
    clean = set()
    killed = 0
    for crate, module, label, before, after, filters in rows:
        path = location(tree, crate) / "src" / module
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
    p.add_argument("--current-only", action="store_true",
                   help="run the five-component mutation set against the candidate only")
    p.add_argument("--prior-tests", default="5a4a8d36ea70be4ecc71320e06523448379289e9")
    args = p.parse_args()
    if os.environ.get("CARGO_BUILD_TARGET"):
        raise ValueError("use a native Linux host")
    root = args.output.resolve()
    root.mkdir()
    os.environ["TMPDIR"] = str(root)
    if args.current_only:
        expected = len(cases(False))
        if not expected or check(root / "new", args.candidate, False) != expected:
            raise SystemExit("some candidate mutations survived")
        return
    before = check(root / "old", "9ff2a206", True)
    after = check(root / "new", args.candidate, False)
    if (before, after) != (8, 20):
        raise ValueError((before, after))
    prior = boundary_trial(root / "prior-tests", args.candidate, boundary_cases(), args.prior_tests)
    current = boundary_trial(root / "current-tests", args.candidate, boundary_cases())
    if current != len(boundary_cases()):
        raise ValueError((prior, current))
    prior = boundary_trial(root / "released-files", "v0.4.1", dhcp_cases())
    current = boundary_trial(root / "current-files", "v0.4.1", dhcp_cases(), args.candidate)
    if current != len(dhcp_cases()):
        raise ValueError((prior, current))
    prior = boundary_trial(root / "released-replies", "9ff2a206", reply_cases())
    current = boundary_trial(root / "current-replies", "9ff2a206", reply_cases(), args.candidate)
    if current != len(reply_cases()):
        raise ValueError((prior, current))
    prior = boundary_trial(root / "old-status", "9ff2a206", interface_cases())
    current = boundary_trial(root / "current-status", "9ff2a206", interface_cases(), args.candidate)
    if current != len(interface_cases()):
        raise ValueError((prior, current))
    prior = host_source_trial(root / "prior-hosts", args.candidate, prior=True)
    current = host_source_trial(root / "current-hosts", args.candidate)
    if current != 7:
        raise ValueError((prior, current))


if __name__ == "__main__":
    main()
