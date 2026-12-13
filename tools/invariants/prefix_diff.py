"""Offline vlist projection and first-fit differential (not a daemon test)."""
from hashlib import sha256
from pathlib import Path
import subprocess as sp
import sys
import tempfile


def checked(path, digest):
    data = path.read_bytes()
    if sha256(data).hexdigest() != digest:
        raise ValueError(f"unexpected reference: {path}")
    return data.decode()


def section(text, start, end):
    a = text.index(start)
    return text[a:text.index(end, a)]


# Use the actual pinned keys, list operations and deadline conditions. Leave
# address, routing, assignment migration, time and other OS effects out.
def c_source(ref):
    header = checked(ref / "interface-ip.h", "ede5d2bfe6f207f463585556eb97f5e03f9c03333786953cc78a9f654b5769ba")
    code = checked(ref / "interface-ip.c", "215fc5b419756ef932df4b50f9b51283338503b13cc5cb1a92c53d5b73153d83")
    callback = section(code, "static void\ninterface_update_prefix(", "struct device_prefix*\ninterface_ip_add")
    return r'''
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <arpa/inet.h>
#include <time.h>
#include "vlist.h"
#define IUF_PREFIX 1
struct interface_ip_settings { struct vlist_tree prefix; struct interface *iface; bool no_delegation; };
struct interface { struct interface_ip_settings proto_ip; char *name; int updated; };
static struct list_head prefixes = LIST_HEAD_INIT(prefixes);
static unsigned withdrawn;
''' + section(header, "union if_addr {", "struct device_route {") + \
        section(code, "static void\nclear_if_addr(", "static bool\nmatch_if_addr") + \
        section(code, "static int\nprefix_cmp(", "static void\ninterface_handle_subnet_route") + \
        section(code, "static bool interface_prefix_assign(", "/*\n * Sorting of assignment entries") + \
        section(callback, "static void", "struct device_route route;").replace("container_of(node_", "container_of_safe(node_") + \
        "if (node_old && node_new) {\n" + section(callback, "if (prefix_new->preferred_until", "} else if (node_new)") + \
        "} else if (node_old) withdrawn |= prefix_old->length == 56 ? 1 : 2;\n" + callback[callback.index("\n\tif (node_old) {"):] + \
        section(code, "struct device_prefix*\ninterface_ip_add", "void\ninterface_ip_set_ula_prefix") + r'''
static void add(struct interface *i, int action) {
    struct in6_addr a, excl;
    inet_pton(AF_INET6, action == 2 ? "2001:db8:1::123" : "2001:db8:1::", &a);
    inet_pton(AF_INET6, "2001:db8:1::", &excl);
    if (!interface_ip_add_device_prefix(i, &a, action == 1 ? 64 : 56,
        action == 4 ? 8 : 0, action == 3 ? 5 : 0, action == 5 ? &excl : NULL,
        action == 5 ? 64 : 0, action == 2 ? "guest" : NULL)) abort();
}
static void step(int mask, int keep, int len, int word) {
    struct interface i = {.name="wan"};
    i.proto_ip.iface = &i;
    struct vlist_tree *tree = &i.proto_ip.prefix;
    vlist_init(tree, prefix_cmp, interface_update_prefix);
    if (mask & 2) add(&i, 1);
    if (mask & 1) add(&i, 0);
    withdrawn = i.updated = 0;
    if (!keep) vlist_update(tree);
    for (int j=0; j<len; j++, word/=6) add(&i, word%6);
    if (!keep) vlist_flush(tree);
    printf("%d %u", i.updated, withdrawn);
    struct device_prefix *p;
    list_for_each_entry(p, &prefixes, head) {
        char addr[INET6_ADDRSTRLEN];
        printf(" %s/%d:%s:%ld:%ld:%d", inet_ntop(AF_INET6, &p->addr, addr, sizeof(addr)),
               p->length, p->pclass, (long)p->preferred_until, (long)p->valid_until, p->excl_length);
    }
    puts("");
    vlist_flush_all(tree);
}
static void place(int parent, int length, int mode, int hint) {
    int end = 1 << (64-parent);
    struct list_head head = LIST_HEAD_INIT(head);
    struct device_prefix_assignment stop = {.assigned=end, .length=64};
    struct device_prefix_assignment excl = {.assigned=mode == 2 ? end/2 : 0, .length=parent+1};
    struct device_prefix_assignment e = {.assigned=hint, .length=length};
    list_add(&stop.head, &head);
    if (mode) list_add(&excl.head, &head);
    if (hint == -1 || !interface_prefix_assign(&head, &e)) {
        e.assigned = -1;
        while (e.length <= 64 && !interface_prefix_assign(&head, &e)) e.length++;
    }
    printf("%d %d\n", e.length, e.assigned);
}
int main(void) {
    for (int m=0;m<4;m++) for (int k=0;k<2;k++)
        for (int n=0,size=1;n<=4;n++,size*=6) for (int w=0;w<size;w++) step(m,k,n,w);
    for (int p=34;p<=64;p++) for (int l=48;l<=64;l++)
        for (int mode=0; mode<(p == 64 ? 1 : 3); mode++) {
            int hints[] = {-1,0,1 << (64-l)};
            for (int h=0;h<3;h++) place(p,l,mode,hints[h]);
        }
}
'''


RUST = r'''
// The clock is referenced by the unused random interface-ID generator.
mod clock { pub fn now_ms() -> u64 { unreachable!() } }
use ip::*;
use std::net::Ipv6Addr;
fn pd(a: usize) -> DevicePrefix {
    let addr = if a == 2 {"2001:db8:1::123"} else {"2001:db8:1::"};
    let mut p = DevicePrefix::new(addr.parse().unwrap(), if a == 1 {64} else {56},
        if a == 2 {"guest"} else {"wan"}, Some("wan"));
    if a == 3 { p.preferred_until = Some(5); }
    if a == 4 { p.valid_until = Some(8); }
    if a == 5 { p.excl = Some((p.addr,64)); }
    p
}
fn step(mask: usize, keep: bool, len: u32, mut word: usize) {
    let mut state: Vec<_> = (0..2).filter(|i| mask & (1<<i) != 0).map(pd).collect();
    let fresh: Vec<_> = (0..len).map(|_| {let p = pd(word%6); word/=6; p}).collect();
    let (bit, removed) = delegated_changes(&state, "wan", &fresh, keep);
    if keep {update_prefixes(&mut state,"wan",fresh);}
    else {replace_prefixes(&mut state,Some("wan"),fresh);}
    print!("{} {}",bit as u8,removed.iter().fold(0, |v,(_,l)| v | if *l==56 {1} else {2}));
    for p in state {
        print!(" {}/{}:{}:{}:{}:{}",p.addr,p.length,p.class,p.preferred_until.unwrap_or(0),
               p.valid_until.unwrap_or(0),p.excl.map_or(0,|(_,l)|l));
    }
    println!();
}
fn main() {
    for m in 0..4 { for k in [false,true] { for n in 0..=4 {
        for w in 0..6usize.pow(n) { step(m,k,n,w); }
    }}}
    for l in 34..=64 { for length in 48..=64 {
        for mode in 0..if l == 64 {1} else {3} {
            let mut p = DevicePrefix::new(Ipv6Addr::UNSPECIFIED,l,"wan",Some("wan"));
            if mode != 0 { p.excl=Some((Ipv6Addr::from(if mode==2 {1u128<<(127-l)} else {0}),l+1)); }
            for hint in [None,Some(0),Some(1u32<<(64-length))] {
                let r = AssignRequest{name:"lan".into(),length,hint,weight:0,classes:vec![]};
                let a = assign(&p,&[r]);
                assert_eq!(a.len(),1);
                println!("{} {}",a[0].length,a[0].assigned);
            }
        }
    }}
}
'''


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: python3 tools/invariants/prefix_diff.py NETIFD_DIR LIBUBOX_DIR")
    ref, lib = [Path(p).resolve() for p in sys.argv[1:]]
    checked(lib / "avl.c", "9a71bb61d1c686d73bff7318c2df8b0213a5bac64d4ad4555bfb14a66e6baa17")
    checked(lib / "vlist.c", "b7bd128e2c8a673cb1256e02ba321c30fdbf68f2215af93b7435476e8d07f794")
    with tempfile.TemporaryDirectory() as work:
        tmp = Path(work)
        ip = Path("components/netifd/src/ip.rs").resolve()
        (tmp / "probe.c").write_text(c_source(ref))
        (tmp / "probe.rs").write_text(f'#[path=r"{ip}"] mod ip;\n' + RUST)
        sp.run(["cc", "-std=gnu11", "-O2", "-iquote", lib, "probe.c", lib / "avl.c",
                lib / "vlist.c", "-o", "reference"], cwd=tmp, check=True, timeout=60)
        sp.run(["rustc", "--edition=2021", "-Adead_code", "probe.rs", "-o", "actual"],
               cwd=tmp, check=True, timeout=60)
        expected = sp.check_output([tmp / "reference"], timeout=30)
        actual = sp.check_output([tmp / "actual"], timeout=30)
    for n, (c, rs) in enumerate(zip(expected.splitlines(), actual.splitlines(), strict=True), 1):
        if c != rs:
            raise ValueError(f"row {n}: C {c!r}, Rust {rs!r}")
    if len(actual.splitlines()) != 12440 + 4641:
        raise ValueError("unexpected row count")
    print("12440 renewals + 4641 placements:", sha256(actual).hexdigest())


if __name__ == "__main__":
    main()
