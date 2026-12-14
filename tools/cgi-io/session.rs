//! Only compiled in the disposable wire replay. No production transport hook.
use super::{session_access, Entry, Grant};
use owrt_ubus::{attr, blob, status, ty, BlobBuf, Header, Message};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

fn receive(sock: &mut UnixStream) -> Message {
    let mut head = [0; 8];
    sock.read_exact(&mut head).unwrap();
    let mut len = [0; 4];
    sock.read_exact(&mut len).unwrap();
    let n = u32::from_be_bytes(len) as usize;
    assert!((4..1024).contains(&n));
    let mut blob = vec![0; n];
    blob[..4].copy_from_slice(&len);
    sock.read_exact(&mut blob[4..]).unwrap();
    Message {
        header: Header::decode(&head).unwrap(),
        blob,
        fd: None,
    }
}

fn send(sock: &mut UnixStream, h: Header, ty: u8, b: &mut BlobBuf) {
    sock.write_all(&Header { ty, ..h }.encode()).unwrap();
    sock.write_all(b.as_bytes()).unwrap();
}

fn peer(mut s: UnixStream, outcome: &str) {
    s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    send(
        &mut s,
        Header {
            ty: ty::HELLO,
            seq: 0,
            peer: 91,
        },
        ty::HELLO,
        &mut BlobBuf::new(),
    );
    for (stage, scope, object) in [(0, "cgi-io", "download"), (1, "file", "/fixture")] {
        let q = receive(&mut s);
        assert_eq!((q.header.ty, q.header.peer), (ty::LOOKUP, 0));
        let path = q.attrs()[attr::OBJPATH as usize].unwrap();
        assert_eq!(path.as_str(), Some("session"));
        let id = 43 + stage;
        let mut b = BlobBuf::new();
        send(
            &mut s,
            q.header,
            ty::DATA,
            b.put_string(attr::OBJPATH, "session")
                .put_u32(attr::OBJID, id),
        );
        b.reset();
        send(&mut s, q.header, ty::STATUS, b.put_u32(attr::STATUS, 0));
        let m = receive(&mut s);
        assert_eq!((m.header.ty, m.header.peer), (ty::INVOKE, id));
        let attrs = m.attrs();
        assert_eq!(attrs[attr::OBJID as usize].unwrap().as_u32(), Some(id));
        assert_eq!(
            attrs[attr::METHOD as usize].unwrap().as_str(),
            Some("access")
        );
        let fields = attrs[attr::DATA as usize].unwrap().payload;
        let actual: Vec<_> = blob::fields(fields)
            .map(|v| (v.name, v.as_str().unwrap()))
            .collect();
        assert_eq!(
            actual,
            [
                ("ubus_rpc_session", "synthetic"),
                ("scope", scope),
                ("object", object),
                ("function", "read"),
            ]
        );
        let answer = if stage == 0 { "allowed" } else { outcome };
        if answer == "closed" {
            return;
        }
        if answer != "empty" {
            let mut field = BlobBuf::new();
            field.msg_bool("access", answer != "denied");
            b.reset();
            send(
                &mut s,
                m.header,
                ty::DATA,
                b.put(attr::DATA, field.payload()),
            );
        }
        let status = if answer == "error" {
            status::PERMISSION_DENIED
        } else {
            status::OK
        };
        b.reset();
        send(
            &mut s,
            m.header,
            ty::STATUS,
            b.put_u32(attr::STATUS, status as u32),
        );
    }
}

#[test]
fn isolated_access_wire() {
    // One anonymous pair and HELLO. Change the object id between checks.
    // The second result must not inherit either a lookup or a positive reply.
    for outcome in ["allowed", "denied", "empty", "error", "closed"] {
        let (client, server) = UnixStream::pair().unwrap();
        owrt_ubus::fixture_stream(client);
        let fake = std::thread::spawn(move || peer(server, outcome));
        let mut bus = None;
        assert!(session_access(
            &mut bus,
            b"synthetic",
            Grant::Entry(Entry::Download),
        ));
        assert_eq!(
            session_access(&mut bus, b"synthetic", Grant::Read(b"/fixture")),
            outcome == "allowed",
            "{outcome}"
        );
        assert!(bus.is_none(), "transfer must not retain an ACL connection");
        fake.join().unwrap();
    }
}
