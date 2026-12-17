//! One bounded netifd provider notification. Never signal a process here.
use owrt_ubus::{
    BlobBuf, Connection, conn,
    msg::{MAX_MSGLEN, status},
};
use rustix::process::Signal;
use std::io;
use std::time::{Duration, Instant};

pub(super) fn lifecycle(interface: &[u8], signal: Option<Signal>) -> BlobBuf {
    let mut body = BlobBuf::new();
    body.msg_u32("action", 2);
    if let Some(signal) = signal {
        body.msg_u32("signal", signal.as_raw() as u32);
    }
    body.msg_string_bytes("interface", interface);
    body
}

fn call(object: &str, method: &str, body: &BlobBuf) -> Option<i32> {
    const LIMIT: Duration = Duration::from_secs(30);
    let deadline = Instant::now() + LIMIT;
    let mut bus = Connection::connect_timeout(None, LIMIT).ok()?;
    let result = bus
        .lookup_id_until(object, deadline)
        .and_then(|id| bus.invoke_status_until(id, method, body.payload(), deadline));
    Some(result.unwrap_or_else(|error| {
        conn::error_status(&error).unwrap_or({
            if error.kind() == io::ErrorKind::TimedOut {
                status::TIMEOUT
            } else {
                status::UNKNOWN_ERROR
            }
        })
    }))
}

pub(super) fn send(protocol: &str, body: &BlobBuf) -> u8 {
    let Some(code) = call("network.interface", "notify_proto", body) else {
        eprintln!("Failed to connect to ubus");
        // ubus CLI returns -1 on connection failure.
        return 255;
    };
    if code != status::OK {
        eprintln!("{protocol} notify_proto: {}", status::name(code));
    }
    u8::try_from(code).unwrap_or(1)
}

pub(super) fn set_device_state(body: &BlobBuf) -> u8 {
    call("network.device", "set_state", body).map_or(255, |code| u8::try_from(code).unwrap_or(1))
}

pub(super) fn launch(
    interface: &[u8],
    argv: &[Vec<u8>],
    env: Option<&[Vec<u8>]>,
) -> io::Result<BlobBuf> {
    if interface.contains(&0) {
        return Err(io::Error::other("NUL in provider interface"));
    }
    let mut body = BlobBuf::new();
    body.msg_u32("action", 1);
    for (name, values) in [Some(("command", argv)), env.map(|values| ("env", values))]
        .into_iter()
        .flatten()
    {
        let array = body.msg_open_array(name);
        for value in values {
            if value.contains(&0) {
                return Err(io::Error::other("NUL in provider command or environment"));
            }
            body.msg_string_bytes("", value);
        }
        body.msg_close(array);
    }
    body.msg_string_bytes("interface", interface);
    if body.payload().len() >= MAX_MSGLEN {
        return Err(io::Error::other(
            "provider launch request exceeds ubus limit",
        ));
    }
    Ok(body)
}
