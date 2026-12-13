"""Cross-check changed projections, not the kernel, daemon or whole C ABI."""
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile


if not __debug__ or os.geteuid() == 0 or Path('/etc/openwrt_release').exists():
    sys.exit('Use an unprivileged off-device Linux lab with assertions on')

src, host, arm = (Path(s).resolve(strict=True) for s in sys.argv[1:])
tar = src / 'netifd-2026.02.26~cbb83a18.tar.zst'
assert hashlib.sha256(tar.read_bytes()).hexdigest() == '3fdfcd46ed319b38b79af708bd0d14c11471b8ed9e0bcfa120858a9db07423f8'


def read(ext):
    path = 'netifd-2026.02.26~cbb83a18/interface-ip.' + ext
    return subprocess.check_output(['tar', '-xOf', tar, path], text=True)


def body(src, start, end):
    return src[src.index(start):src.index(end, src.index(start)) + len(end)]


c, h = read('c'), read('h')
source = r"""
#include <arpa/inet.h>
#include <stdbool.h>
#include <string.h>
#include <stdio.h>
#include <time.h>
struct vlist_node { int ignored; };
""" + body(h, 'enum device_addr_flags {', '\n};') + body(h, 'union if_addr {', '\n};') + body(
    h, 'struct device_route {', '\n};') + body(c, 'static int\nroute_cmp(', '\n}') + """
static bool retain(struct device_route *route_old, struct device_route *route_new)
{
    bool keep;
    """ + body(c, 'keep = !memcmp(&route_old->nexthop,', '!route_old->failed;') + r"""
    return keep;
}

static struct device_route sample(int k)
{
    struct device_route r = {.enabled=true, .valid_until=120, .flags=DEVADDR_INET6};
    switch (k) {
    case 1: r.mask = 64; break;
    case 2: r.metric = 3; break;
    case 3: r.source.in6 = in6addr_loopback; break;
    case 4: r.sourcemask = 64; break;
    case 5: r.addr.in6 = in6addr_loopback; break;
    case 6: r.table = 12; break;
    case 7: r.nexthop.in6 = in6addr_loopback; break;
    case 8: r.mtu = 1280; break;
    case 9: r.type = 1; break;
    case 10: r.proto = 8; break;
    case 11: r.failed = true; break;
    case 12: r.valid_until = 180; break;
    case 13: r.flags |= DEVROUTE_MTU; break;
    case 14: r.flags |= DEVROUTE_METRIC; break;
    case 15: r.flags |= DEVROUTE_TABLE; break;
    }
    return r;
}

// The original printer only needs iteration in insertion order, not
// generation changes. Use single linked lists, no uloop or daemon state.
struct dns_server { struct dns_server *next; int af; union if_addr addr; };
struct dns_search_domain { struct dns_search_domain *next; const char *name; };
struct interface_ip_settings {
    struct dns_server *dns_servers;
    struct dns_search_domain *dns_search;
};
#define vlist_simple_for_each_element(list, item, node) \
    for ((item) = *(list); (item); (item) = (item)->next)
""" + body(c, 'static void\nwrite_resolv_conf_entries(', '\n}') + r"""
int main(void)
{
    for (int i = 0; i < 16; ++i)
        for (int j = 0; j < 16; ++j) {
            struct device_route a = sample(i), b = sample(j);
            int cmp = route_cmp(&a, &b, NULL);
            printf("%d,%d,%d,%d\n", i, j, (cmp > 0) - (cmp < 0), !cmp && retain(&a, &b));
        }
    const char *names[] = {"192.0.2.1", "fe7f::1", "fe80::2", "febf::3", "fec0::4"};
    struct dns_server s[5] = {0};
    for (int i = 0; i < 5; ++i) {
        s[i].af = i ? AF_INET6 : AF_INET;
        if (inet_pton(s[i].af, names[i], &s[i].addr) != 1)
            return 2;
        if (i) s[i-1].next = &s[i];
    }
    struct dns_search_domain d = { NULL, "a.test" };
    struct interface_ip_settings ip = { s, &d };
    puts("# Interface interface000");
    write_resolv_conf_entries(stdout, &ip, "br-profile");
    return ferror(stdout) || fflush(stdout);
}
"""


def run(argv):
    return subprocess.check_output(argv, timeout=30, text=True)


with tempfile.TemporaryDirectory() as d:
    code, exe = Path(d)/'guest.c', Path(d)/'guest'
    code.write_text(source)
    run([os.environ['CC_aarch64_unknown_linux_musl'], '-static', '-O2', '-Wall', '-Werror', code, '-o', exe])
    oracle = run(['qemu-aarch64', exe])
rows, resolver = oracle.split('# Interface ')
rows = rows.splitlines()
assert len(rows) == 256
print('target,route_pairs,identity_matches,keep_matches,sign_differences,dns_lines')
for tag, folder, prefix in [('host', host, []), ('guest', arm, ['qemu-aarch64'])]:
    observed = run([*prefix, folder/'renew_routes', '--oracle']).splitlines()
    diff = []
    for c, rust in zip(rows, observed, strict=True):
        i, j, sign, keep = map(int, c.split(','))
        a, b, order, reuse = map(int, rust.split(','))
        assert (i, j, sign == 0, keep) == (a, b, order == 0, reuse), (c, rust)
        if sign != order:
            diff.append((i, j))
    # A pre-existing internal flag encoding orders MTU and METRIC differently.
    # Do not silently drop these pairs or claim full upstream ordering parity.
    assert diff == [(13, 14), (14, 13)], diff
    text = run([*prefix, folder/'profile', '1', 'resolver-oracle'])
    assert text == '# Interface ' + resolver
    print(f'{tag},{len(rows)},{len(rows)},{len(rows)},{len(diff)},{len(text.splitlines())}')
