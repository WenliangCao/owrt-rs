//! Print only the validate field of a service.set payload. Arguments:
//! package, section type, then alternating option and display-rule strings.
//! Offline example; no bus connection, shell, JSON codec or service update.
#![forbid(unsafe_code)]
use owrt_ubus::{service::append_validator, BlobBuf};
use std::io::{self, Write};

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [package, kind, entries @ ..] = args.as_slice() else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let (pairs, rest) = entries.as_chunks::<2>();
    if !rest.is_empty() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let rules: Vec<_> = pairs
        .iter()
        .map(|[k, v]| (k.as_str(), v.as_str()))
        .collect();
    let mut payload = BlobBuf::new();
    let array = payload.msg_open_array("validate");
    append_validator(&mut payload, package, kind, &rules)?;
    payload.msg_close(array);
    io::stdout().lock().write_all(payload.payload())
}
