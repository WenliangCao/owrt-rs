//! Requested Rust heap while listing objects, excluding setup, kernel socket
//! buffers, allocator overhead and RSS. Single-threaded UnixStream pair, with
//! a scripted HELLO, one DATA per object and a final STATUS.
#[path = "../../ubusd/examples/heap_support/mod.rs"]
mod heap;

#[expect(dead_code, reason = "only the lookup path runs in this example")]
#[path = "../src/conn.rs"]
mod conn;
#[expect(
    dead_code,
    unused_imports,
    reason = "private transport has other users and reexports"
)]
#[path = "../src/sys.rs"]
mod sys;
#[cfg(test)]
use owrt_ubus::convert;
#[expect(dead_code, reason = "only a scripted subset of message types is used")]
#[path = "../src/msg.rs"]
mod msg;
use owrt_ubus::blob;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::time::Duration;

// Only address resolution is replaced. Do not expose a production API that
// accepts a transport without reading and checking its HELLO.
mod connect {
    use super::*;
    use std::cell::Cell;
    use std::time::Instant;

    thread_local! {
        static FIXTURE: Cell<Option<UnixStream>> = const { Cell::new(None) };
    }

    pub(super) fn stream(
        _: &str,
        _: Instant,
        _: Option<fn() -> bool>,
    ) -> std::io::Result<UnixStream> {
        Ok(FIXTURE.take().expect("one prepared connection"))
    }

    pub(super) fn pair() -> (conn::Connection, UnixStream) {
        let (client, mut server) = UnixStream::pair().unwrap();
        server
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut hello = Vec::new();
        frame(&mut hello, msg::ty::HELLO, 0, 7, &mut blob::BlobBuf::new());
        server.write_all(&hello).unwrap();
        FIXTURE.set(Some(client));
        let client = conn::Connection::connect(Some("fixture")).unwrap();
        assert_eq!(client.local_id(), 7);
        (client, server)
    }
}

fn frame(out: &mut Vec<u8>, ty: u8, seq: u16, peer: u32, body: &mut blob::BlobBuf) {
    out.extend_from_slice(&msg::Header { ty, seq, peer }.encode());
    out.extend_from_slice(body.as_bytes());
}

fn main() {
    use msg::{attr, status, ty};
    println!("objects,methods,wire,retained,peak,allocations,reallocations");
    for (objects, methods) in [(1, 1), (1, 16), (4, 8), (16, 8), (64, 8), (1, 128)] {
        let mut signature = blob::BlobBuf::new();
        for m in 0..methods {
            let table = signature.msg_open_table(&format!("method{m:03}"));
            signature.msg_u32("policy", 5);
            signature.msg_close(table);
        }
        let mut wire = Vec::new();
        for id in 1..=objects {
            let mut data = blob::BlobBuf::new();
            data.put_u32(attr::OBJID, id)
                .put_string(attr::OBJPATH, &format!("object.{id:03}"))
                .put(attr::SIGNATURE, signature.payload());
            frame(&mut wire, ty::DATA, 1, 0, &mut data);
        }
        let mut code = blob::BlobBuf::new();
        code.put_u32(attr::STATUS, status::OK as u32);
        frame(&mut wire, ty::STATUS, 1, 0, &mut code);

        let (mut client, mut peer) = connect::pair();
        peer.write_all(&wire).unwrap();
        let start = heap::live();
        heap::reset_peak();
        heap::reset_calls();
        let rows = client.lookup(None, 2000).unwrap();
        let retained = heap::live() - start;
        let peak = heap::peak() - start;
        let (allocs, reallocs) = heap::calls();
        assert_eq!(rows.len(), objects as usize);
        for (r, id) in rows.iter().zip(1..=objects) {
            assert_eq!(r.id, id);
            assert_eq!(r.path, format!("object.{id:03}"));
            assert_eq!(r.signature, signature.payload());
        }
        drop(rows);
        assert_eq!(heap::live(), start);
        println!(
            "{objects},{methods},{},{retained},{peak},{allocs},{reallocs}",
            wire.len()
        );
    }
}
