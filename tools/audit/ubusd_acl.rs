//! Mounted as a child of acl.rs only in the checker's disposable source copy.
use super::{parse_document, Acl, AclType, Cred};
use crate::heap_support as heap;
use owrt_ubus::blob::BlobBuf;
use std::io::{self, Read, Write};

pub(crate) fn observe() {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).unwrap();
    let mut rows = input.lines();
    let mut acl = Acl::default();
    for text in rows.by_ref().take_while(|row| !row.is_empty()) {
        acl.entries.extend(
            parse_document(
                text,
                |u| {
                    Some(match u {
                        "dnsmasq" => 453,
                        "network" => 101,
                        _ => unreachable!(),
                    })
                },
                |g| {
                    assert_eq!(g, "staff");
                    Some(42)
                },
            )
            .unwrap(),
        );
    }
    acl.entries.sort_by(|a, b| a.key.cmp(&b.key));

    let peers = [
        (453, 453, &[][..]),
        (101, 101, &[]),
        (102, 42, &[]),
        (103, 99, &[42]),
        (104, 104, &[]),
    ];
    let operations = [
        AclType::Publish,
        AclType::Subscribe,
        AclType::Access(b"call"),
        AclType::Access(b"status"),
        AclType::Access(b"list"),
        AclType::Access(b"report"),
        AclType::Listen,
        AclType::Send,
    ];
    let mut out = io::stdout().lock();
    let mut b = BlobBuf::new();
    for path in rows.map(str::as_bytes) {
        for (uid, gid, extra_gid) in peers {
            let cred = Cred {
                uid,
                gid,
                extra_gid,
            };
            for op in operations {
                let yes = acl.check(Some(&cred), Some(path), op);
                out.write_all(if yes { b"1" } else { b"0" }).unwrap();
            }
        }
        out.write_all(b" ").unwrap();

        // Warm the reusable output buffer, then count the work left in
        // the actual projection. Do not charge stdout formatting to it.
        let render = |b: &mut BlobBuf| {
            b.reset();
            for (entry, private) in acl.private_for(path) {
                let t = b.msg_open_table("");
                b.msg_string_bytes("obj", path);
                let (field, name) = entry.principal_field();
                b.msg_string(field, name);
                owrt_ubus::convert::json_to_fields(b, "acl", private);
                b.msg_close(t);
            }
        };
        render(&mut b);
        heap::reset_calls();
        render(&mut b);
        let (allocs, reallocs) = heap::calls();
        for x in b.payload() {
            write!(out, "{x:02x}").unwrap();
        }
        writeln!(out, " {allocs} {reallocs}").unwrap();
    }
}
