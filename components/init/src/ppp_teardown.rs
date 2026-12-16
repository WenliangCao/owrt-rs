//! Preserve the external netifd teardown protocol; never signal a process
//! directly. Each notification uses its own request/connection as ubus CLI did.
use crate::proto_notify;
use owrt_ubus::BlobBuf;
use std::io;

pub const ACTION: &str = "--ppp-teardown";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Notify {
    Error(&'static str),
    BlockRestart,
    End,
}

impl Notify {
    fn body(self, interface: &[u8]) -> BlobBuf {
        let (action, error) = match self {
            Self::Error(message) => (3, Some(message)),
            Self::BlockRestart => (4, None),
            Self::End => return proto_notify::lifecycle(interface, None),
        };
        let mut out = BlobBuf::new();
        out.msg_u32("action", action);
        if let Some(message) = error {
            let array = out.msg_open_array("error");
            out.msg_string("", message);
            out.msg_close(array);
        }
        out.msg_string_bytes("interface", interface);
        out
    }
}

fn label(raw: &[u8]) -> &'static str {
    const LABELS: [&str; 22] = [
        "OK",
        "FATAL_ERROR",
        "OPTION_ERROR",
        "NOT_ROOT",
        "NO_KERNEL_SUPPORT",
        "USER_REQUEST",
        "LOCK_FAILED",
        "OPEN_FAILED",
        "CONNECT_FAILED",
        "PTYCMD_FAILED",
        "NEGOTIATION_FAILED",
        "PEER_AUTH_FAILED",
        "IDLE_TIMEOUT",
        "CONNECT_TIME",
        "CALLBACK",
        "PEER_DEAD",
        "HANGUP",
        "LOOPBACK",
        "INIT_FAILED",
        "AUTH_TOPEER_FAILED",
        "TRAFFIC_LIMIT",
        "CNID_AUTH_FAILED",
    ];
    let Some(token) = raw
        .split(|byte| matches!(byte, b' ' | b'\t' | b'\n'))
        .find(|token| !token.is_empty())
    else {
        return LABELS[5];
    };
    let code = match token {
        [one @ b'0'..=b'9'] => usize::from(*one - b'0'),
        [first @ b'1'..=b'2', second @ b'0'..=b'9'] => {
            usize::from(*first - b'0') * 10 + usize::from(*second - b'0')
        }
        _ => return "UNKNOWN_ERROR",
    };
    LABELS.get(code).copied().unwrap_or("UNKNOWN_ERROR")
}

fn teardown(error: &[u8], authfail: bool, mut send: impl FnMut(Notify) -> u8) -> u8 {
    if error != b"0" {
        send(Notify::Error(label(error)));
        if error == b"2" || (matches!(error, b"11" | b"19") && authfail) {
            send(Notify::BlockRestart);
        }
    }
    send(Notify::End)
}

pub fn run(argv: impl IntoIterator<Item = std::ffi::OsString>) -> io::Result<u8> {
    use std::os::unix::ffi::OsStrExt as _;
    let mut argv = argv.into_iter();
    let (Some(interface), Some(error), Some(authfail), None) =
        (argv.next(), argv.next(), argv.next(), argv.next())
    else {
        return Err(io::Error::other("expected INTERFACE ERROR AUTHFAIL"));
    };
    let authfail = authfail
        .to_str()
        .and_then(|value| value.trim().parse::<i64>().ok())
        .is_some_and(|number| number > 0);
    Ok(teardown(error.as_bytes(), authfail, |command| {
        proto_notify::send("PPP", &command.body(interface.as_bytes()))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::{convert, json};

    #[test]
    fn exact_order_last_reported_status_and_wire_types() {
        use Notify::{BlockRestart as Block, End, Error};
        let cases: &[(&[u8], bool, &[Notify])] = &[
            (b"0", false, &[End]),
            (b"1", false, &[Error("FATAL_ERROR"), End]),
            (b"2", false, &[Error("OPTION_ERROR"), Block, End]),
            (b"5", false, &[Error("USER_REQUEST"), End]),
            (b"11", false, &[Error("PEER_AUTH_FAILED"), End]),
            (b"11", true, &[Error("PEER_AUTH_FAILED"), Block, End]),
            (b"19", false, &[Error("AUTH_TOPEER_FAILED"), End]),
            (b"19", true, &[Error("AUTH_TOPEER_FAILED"), Block, End]),
            (b"21", false, &[Error("CNID_AUTH_FAILED"), End]),
            (b"22", false, &[Error("UNKNOWN_ERROR"), End]),
            (b"", false, &[Error("USER_REQUEST"), End]),
            (b"02", false, &[Error("UNKNOWN_ERROR"), End]),
            (b" 2", false, &[Error("OPTION_ERROR"), End]),
        ];
        for (error, authfail, expected) in cases {
            for terminal in [0_u8, 5, 7, 255] {
                let mut actions = Vec::new();
                let result = teardown(error, *authfail, |command| {
                    actions.push(command);
                    let body = command.body(b"synthetic");
                    let wire = convert::fields_to_json(body.payload()).unwrap();
                    let expected = match command {
                        Error(label) => {
                            format!(r#"{{"action":3,"error":["{label}"],"interface":"synthetic"}}"#)
                        }
                        Block => r#"{"action":4,"interface":"synthetic"}"#.to_owned(),
                        End => r#"{"action":2,"interface":"synthetic"}"#.to_owned(),
                    };
                    assert_eq!(wire, json::parse(&expected).unwrap());
                    match command {
                        Error(_) => 7,
                        Block => 6,
                        End => terminal,
                    }
                });
                assert_eq!(&actions, expected);
                assert_eq!(result, terminal);
            }
        }
    }
}
