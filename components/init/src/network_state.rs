//! Emit an explicit device transition request; netifd owns the device lifecycle.
use crate::proto_notify;
use owrt_ubus::BlobBuf;
use std::{ffi::OsString, io, os::unix::ffi::OsStrExt as _};

pub(super) const ACTION: &str = "--network-device-transition";

enum Transition {
    Defer,
    Ready,
}

fn dispatch(
    mut args: impl Iterator<Item = OsString>,
    send: impl FnOnce(&BlobBuf) -> u8,
) -> io::Result<u8> {
    let (Some(action), Some(name), None) = (args.next(), args.next(), args.next()) else {
        return Err(io::Error::other("expected device action and name"));
    };
    let transition = match action.as_bytes() {
        b"defer" => Transition::Defer,
        b"ready" => Transition::Ready,
        _ => return Err(io::Error::other("unknown device transition")),
    };
    let mut body = BlobBuf::new();
    body.msg_string_bytes("name", name.as_bytes());
    body.msg_bool("defer", matches!(transition, Transition::Defer));
    Ok(send(&body))
}

pub(super) fn run(args: impl Iterator<Item = OsString>) -> io::Result<u8> {
    dispatch(args, proto_notify::set_device_state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::{convert, json};

    #[test]
    fn exact_silent_transition_payload_and_status() {
        for (verb, name, defer, code) in [
            ("defer", "wan.10", true, 0),
            ("ready", "wan.10", false, 0),
            ("ready", "br-lab", false, 0),
            ("defer", "", true, 2),
            ("ready", "unknown", false, 4),
            ("defer", "wan.10", true, 7),
            ("ready", "wan.10", false, 255),
            ("defer", "wan.10", true, 0),
        ] {
            let actual = dispatch([verb, name].into_iter().map(OsString::from), |body| {
                let wire = convert::fields_to_json(body.payload()).unwrap();
                assert_eq!(
                    wire,
                    json::parse(&format!(r#"{{"name":"{name}","defer":{defer}}}"#)).unwrap()
                );
                code
            })
            .unwrap();
            assert_eq!(actual, code);
        }
    }

    #[test]
    fn invalid_action_does_not_send() {
        for args in [
            vec![],
            vec!["ready"],
            vec!["ready", "wan.10", "extra"],
            vec!["other", "wan.10"],
        ] {
            assert!(
                dispatch(args.into_iter().map(OsString::from), |_| panic!(
                    "unexpected send"
                ))
                .is_err()
            );
        }
    }
}
