//! Requested live heap for the JSON → ACL entry projection only. No real
//! ACL files, NSS, socket, process credentials or daemon state are touched.
#[expect(dead_code, reason = "measure ACL projection without a daemon")]
#[path = "../src/acl.rs"]
mod acl;
mod heap_support;
#[expect(dead_code, reason = "only object types needed by the ACL are used")]
#[path = "../src/obj.rs"]
mod obj;
#[expect(dead_code, reason = "no listening socket or real identity lookup")]
#[path = "../src/sys.rs"]
mod sys;

fn document(count: usize) -> String {
    let mut access = Vec::new();
    let mut names = Vec::new();
    for i in 0..count {
        let name = format!(r#""service.{i:04}""#);
        access.push(format!(
            r#"{name}:{{"methods":["status","list"],"acl":{{"read":true}}}}"#
        ));
        names.push(name);
    }
    format!(
        r#"{{"user":"service","access":{{{}}},"publish":[{}]}}"#,
        access.join(","),
        names.join(",")
    )
}

fn parse(doc: &str) -> Vec<acl::AclEntry> {
    acl::parse_document(
        doc,
        |name| {
            assert_eq!(name, "service");
            Some(100)
        },
        |_| unreachable!(),
    )
    .unwrap()
}

fn main() {
    println!("documents,paths_per_document,entries,retained,peak,allocs,reallocs");
    drop(parse(&document(1)));
    for documents in [1, 5] {
        for paths in [1, 8, 64] {
            let doc = document(paths);
            let mut files = Vec::with_capacity(documents);
            let before = heap_support::live();
            heap_support::reset_peak();
            heap_support::reset_calls();
            for _ in 0..documents {
                files.push(parse(&doc));
            }
            let (allocs, reallocs) = heap_support::calls();
            let peak = heap_support::peak() - before;
            let retained = heap_support::live() - before;
            let entries = files.iter().map(Vec::len).sum::<usize>();
            assert_eq!(entries, documents * paths * 2);
            files.clear();
            assert_eq!(heap_support::live(), before);
            println!("{documents},{paths},{entries},{retained},{peak},{allocs},{reallocs}");
        }
    }
}
