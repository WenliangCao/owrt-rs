//! Public key files are byte strings. Missing is not unreadable. Neither
//! editor is allowed to acknowledge a write until the bytes round-trip.
use crate::{
    bus::{Call, string},
    cgi::Status,
    session::Session,
};
use owrt_ubus::{base64, json::Json, status};

pub fn read(bus: &mut impl Call, s: &Session, path: &str) -> Result<Option<Vec<u8>>, Status> {
    let reply = match s.invoke(
        bus,
        "file",
        "read",
        [("path", string(path)), ("base64", Json::Bool(true))],
    ) {
        Ok(reply) => reply,
        Err(status::NOT_FOUND) => return Ok(None),
        Err(code) => return Err(Status::Ubus(code)),
    };
    reply
        .get("data")
        .and_then(Json::as_bytes)
        .and_then(base64::decode)
        .map(Some)
        .ok_or(Status::Unavailable)
}

pub fn write(bus: &mut impl Call, s: &Session, path: &str, file: &[u8]) -> Result<(), Status> {
    // A file at or above this size would be unreadable through rpcd.
    if file.len() >= 256 * 1024 {
        return Err(Status::TooLarge);
    }
    s.invoke(
        bus,
        "file",
        "write",
        [
            ("path", string(path)),
            ("mode", Json::Int(0o600)),
            ("data", string(base64::encode(file))),
            ("base64", Json::Bool(true)),
        ],
    )
    .map_err(Status::Ubus)?;
    if read(bus, s, path)?.as_deref() != Some(file) {
        return Err(Status::Unavailable);
    }
    Ok(())
}
