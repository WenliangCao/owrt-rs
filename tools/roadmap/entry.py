"""Run retained handler bodies with recording system calls in two scratch trees."""
import csv
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


if not __debug__ or os.geteuid() == 0 or Path('/etc/openwrt_release').exists():
    sys.exit('Use an unprivileged off-device Linux lab with assertions on')

BASE = '98ac07f5d60b0ca0d619a31575445569624ba326'
ARM = 'aarch64-unknown-linux-musl'
TOOL = Path(__file__).resolve().parent
REPO = TOOL.parents[1]
FUNCTIONS = ('string_list set_route_info proto_l3_device in_prefix same_address '
             'keep_proto_address same_proto_address sys_route').split()
METHODS = ('iface_index flush_stale_ip apply_proto_link add_iface_route iface_error '
           'replace_subnet_route target_route write_resolv_conf set_delegated_prefixes').split()


def extract(source, name, indent=''):
    start = '\n' + indent + 'fn ' + name + '('
    end = '\n' + indent + '}'
    assert source.count(start) == 1, name
    i = source.index(start)
    return source[i:source.index(end, i)+len(end)] + '\n'


def project(root, before):
    # The archive supplies the same locked dependency closure to both trees.
    tar = subprocess.check_output(['git', 'archive', BASE, 'components/netifd', 'components/ubus',
                                   'components/uci', 'components/platform'], cwd=REPO)
    subprocess.run(['tar', '-xf', '-', '-C', root], input=tar, check=True)
    crate = root / 'components/netifd'
    src = crate / 'src'
    if not before:
        shutil.copytree(REPO / 'components/netifd/src', src, dirs_exist_ok=True)
    source = (src / 'main.rs').read_text()
    functions = FUNCTIONS.copy()
    header = ''
    if before:
        functions += 'write_resolv_entries kernel_table same_kernel_route same_route keep_proto_route'.split()
    else:
        header = 'mod resolver; mod proto_routes; use proto_routes::{keep_proto_route, kernel_table};\n'
    code = header + ''.join(extract(source, f) for f in functions)
    code += 'impl Driver {\n' + ''.join(extract(source, f, '    ') for f in METHODS) + '}\n'
    (src / 'handlers.rs').write_text(code)
    shutil.copyfile(TOOL / 'entry.rs', src / 'main.rs')
    return crate


def run(crate, guest):
    args = ['cargo', 'build', '--locked', '--offline', '--bin', 'netifd-rs']
    if guest:
        args += ['--target', ARM]
    compiled = subprocess.run(args, cwd=crate, capture_output=True, timeout=300,
                              env=dict(os.environ, CARGO_PROFILE_DEV_DEBUG='0'))
    if compiled.returncode:
        sys.exit(compiled.stderr.decode())
    exe = crate / 'target' / (ARM if guest else '') / 'debug/netifd-rs'
    with tempfile.TemporaryDirectory() as work:
        result = subprocess.run(([shutil.which('qemu-aarch64')] if guest else []) + [exe], check=True,
                                capture_output=True, cwd=work, timeout=60, env={})
    assert len(result.stdout.splitlines()) == 560
    assert b'INVALID_GATEWAY' in result.stdout and b'Some(Ok(' in result.stdout
    return result.stdout, result.stderr


out = csv.writer(sys.stdout, lineterminator='\n')
out.writerow('target steps trace_bytes trace_sha256 changed_steps'.split())
with tempfile.TemporaryDirectory() as a, tempfile.TemporaryDirectory() as b:
    old, new = project(Path(a), True), project(Path(b), False)
    for guest in (False, True):
        trace, log = run(old, guest)
        actual, messages = run(new, guest)
        assert trace == actual and log == messages
        out.writerow(['guest' if guest else 'host', len(trace.splitlines()), len(trace),
                      hashlib.sha256(trace).hexdigest(), 0])
        sys.stdout.flush()
        if not guest:
            host = trace
        else:
            assert trace == host

    # Keep one isolated negative control for each distinct decision.
    # A compile failure, assertion abort or different stderr alone is not a kill.
    controls = [
        ('handlers.rs', 'same-device', 'if same_device { &previous.routes } else { &[] }', '&previous.routes'),
        ('handlers.rs', 'last-wins', 'proto_routes::record(&mut ipset.routes, r);',
         'if r.nexthop.to_string() != "192.0.2.5" { proto_routes::record(&mut ipset.routes, r); }'),
        ('resolver.rs', 'link-local', 'a.is_unicast_link_local()', 'a.is_loopback()'),
    ]
    for filename, tag, needle, replacement in controls:
        path = new / 'src' / filename
        correct = path.read_text()
        assert correct.count(needle) == 1
        path.write_text(correct.replace(needle, replacement))
        changed, _ = run(new, False)
        assert changed != host, tag
        different = sum(a != b for a, b in zip(host.splitlines(), changed.splitlines(), strict=True))
        out.writerow(['mutant-' + tag, len(changed.splitlines()), len(changed),
                      hashlib.sha256(changed).hexdigest(), different])
        path.write_text(correct)
