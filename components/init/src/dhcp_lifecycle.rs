//! Renew or end a DHCP helper via netifd's existing external provider API.
use crate::proto_notify;
use owrt_ubus::BlobBuf;
use rustix::process::Signal;
use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStrExt as _;

pub const ACTION: &str = "--dhcp-lifecycle";

fn dispatch(mode: &[u8], interface: &[u8], notify: impl FnOnce(&BlobBuf) -> u8) -> io::Result<u8> {
    let signal = match mode {
        b"renew" => Some(Signal::USR1),
        b"stop" => None,
        _ => return Err(io::Error::other("expected DHCP renew or stop")),
    };
    Ok(notify(&proto_notify::lifecycle(interface, signal)))
}

pub fn run(argv: impl IntoIterator<Item = OsString>) -> io::Result<u8> {
    let mut argv = argv.into_iter();
    let (Some(mode), Some(interface), None) = (argv.next(), argv.next(), argv.next()) else {
        return Err(io::Error::other("expected DHCP lifecycle MODE INTERFACE"));
    };
    dispatch(mode.as_bytes(), interface.as_bytes(), |body| {
        proto_notify::send("DHCP", body)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::{convert, json};

    #[test]
    fn production_dispatch_preserves_exact_payload_and_return_code() {
        for (mode, signal) in [("renew", Some(Signal::USR1.as_raw())), ("stop", None)] {
            let signal = signal.map_or_else(String::new, |signal| format!(",\"signal\":{signal}"));
            let want = json::parse(&format!(
                r#"{{"action":2{signal},"interface":"synthetic"}}"#
            ))
            .unwrap();
            for reply in [0_u8, 7, 255] {
                assert_eq!(
                    dispatch(mode.as_bytes(), b"synthetic", |body| {
                        assert_eq!(convert::fields_to_json(body.payload()).unwrap(), want);
                        reply
                    })
                    .unwrap(),
                    reply
                );
            }
        }
        assert!(dispatch(b"kill", b"synthetic", |_| panic!("unexpected send")).is_err());
    }
}
