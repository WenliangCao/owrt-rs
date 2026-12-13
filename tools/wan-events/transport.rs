//! Compiled only inside a disposable copy of owrt-ubus. No listener,
//! pathname or daemon. Keep HELLO, lookup, invoke and reply parsing real.
use crate::{attr, status, ty, BlobBuf, Connection, Header, Message};
use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

thread_local! {
    static END: RefCell<Option<UnixStream>> = const { RefCell::new(None) };
}

pub fn acquire(path: Option<&str>) -> UnixStream {
    assert!(path.is_none());
    END.with(|slot| slot.take().expect("unexpected second connection"))
}

// Production Call::target, TIMEOUT and send() appended by transport.py.

fn stage(peer: &mut UnixStream, header: Header, mut body: BlobBuf) {
    peer.write_all(&header.encode()).unwrap();
    peer.write_all(body.as_bytes()).unwrap();
}

fn receive(wire: &mut &[u8], header: [u8; 8]) -> Message {
    assert_eq!(wire[..8], header);
    let len = u32::from_be_bytes(wire[8..12].try_into().unwrap()) as usize;
    assert!((4..=65536).contains(&len));
    let body = wire[8..8 + len].to_vec();
    *wire = &wire[8 + len..];
    Message {
        header: Header::decode(&header).unwrap(),
        blob: body,
        fd: None,
    }
}

#[test]
fn frames() {
    let packets = std::fs::read(std::env::var_os("WAN_PACKETS").unwrap()).unwrap();
    let mut input = packets.as_slice();
    let mut captured = Vec::new();
    while !input.is_empty() {
        let kind = input[0];
        let length = u32::from_be_bytes(input[1..5].try_into().unwrap()) as usize;
        let payload = &input[5..length + 1];
        input = &input[length + 1..];
        let (path, method) = match kind {
            0 => ("network.interface", "notify_proto"),
            1 => ("network", "add_dynamic"),
            _ => panic!("unexpected call"),
        };
        let mut previous = Vec::new();
        for outcome in [Some(status::OK), Some(status::PERMISSION_DENIED), None] {
            let (client, mut peer) = UnixStream::pair().unwrap();
            client.set_nonblocking(true).unwrap();
            peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            END.with(|slot| assert!(slot.replace(Some(client)).is_none()));
            // The first two sequences of each fresh connection are fixed.
            stage(
                &mut peer,
                Header {
                    ty: ty::HELLO,
                    seq: 0,
                    peer: 11,
                },
                BlobBuf::new(),
            );
            let mut item = BlobBuf::new();
            item.put_string(attr::OBJPATH, path)
                .put_u32(attr::OBJID, 42);
            stage(
                &mut peer,
                Header {
                    ty: ty::DATA,
                    seq: 1,
                    peer: 0,
                },
                item,
            );
            let mut found = BlobBuf::new();
            found.put_u32(attr::STATUS, 0);
            stage(
                &mut peer,
                Header {
                    ty: ty::STATUS,
                    seq: 1,
                    peer: 0,
                },
                found,
            );
            if let Some(rc) = outcome {
                let mut reply = BlobBuf::new();
                reply.put_u32(attr::STATUS, rc as u32);
                stage(
                    &mut peer,
                    Header {
                        ty: ty::STATUS,
                        seq: 2,
                        peer: 42,
                    },
                    reply,
                );
            } else {
                peer.shutdown(std::net::Shutdown::Write).unwrap();
            }
            let mut message = BlobBuf::new();
            message.put_raw_fields(payload);
            let result = send(
                if kind == 0 {
                    Call::Notify
                } else {
                    Call::Dynamic
                },
                message,
            );
            assert_eq!(result.ok(), outcome);
            let mut wire = Vec::new();
            peer.read_to_end(&mut wire).unwrap();
            let mut bytes = wire.as_slice();
            let lookup = receive(&mut bytes, [0, 4, 0, 1, 0, 0, 0, 0]);
            assert_eq!(
                lookup.attrs()[attr::OBJPATH as usize].unwrap().as_str(),
                Some(path)
            );
            let invoke = receive(&mut bytes, [0, 5, 0, 2, 0, 0, 0, 42]);
            let attrs = invoke.attrs();
            assert_eq!(attrs[attr::OBJID as usize].unwrap().as_u32(), Some(42));
            assert_eq!(attrs[attr::METHOD as usize].unwrap().as_str(), Some(method));
            assert_eq!(attrs[attr::DATA as usize].unwrap().payload, payload);
            assert!(bytes.is_empty());
            if previous.is_empty() {
                captured.extend_from_slice(&wire);
                previous = wire;
            } else {
                assert_eq!(previous, wire);
            }
        }
    }
    std::fs::write(std::env::var_os("WAN_TRACE").unwrap(), captured).unwrap();
}
