//! Value and wire helpers shared by DHCP external provider setup.
use owrt_ubus::{
    BlobBuf,
    json::{self, Json},
    msg::MAX_MSGLEN,
};
use std::borrow::Cow;
use std::io;

pub(super) fn settings(raw: &[u8]) -> io::Result<Json> {
    let settings =
        json::parse_bytes(if raw.is_empty() { b"{}" } else { raw }).map_err(io::Error::other)?;
    if !matches!(settings, Json::Object(_)) {
        return Err(io::Error::other(
            "DHCP setup configuration must be an object",
        ));
    }
    Ok(settings)
}

pub(super) fn scalar(value: Option<&Json>) -> Cow<'_, [u8]> {
    match value {
        Some(Json::Str(value)) => Cow::Borrowed(value.as_bytes()),
        Some(Json::Bytes(value)) => Cow::Borrowed(value),
        Some(Json::Bool(value)) => Cow::Borrowed(if *value { b"1" } else { b"0" }),
        Some(Json::Int(value)) => Cow::Owned(value.to_string().into_bytes()),
        Some(Json::Float(value)) => Cow::Owned(format!("{value:.6}").into_bytes()),
        _ => Cow::Borrowed(b""),
    }
}

pub(super) fn each_string(input: Option<&Json>, mut emit: impl FnMut(&[u8])) {
    let mut visit = |value| {
        let bytes = scalar(value);
        if !bytes.is_empty() {
            emit(&bytes);
        }
    };
    match input {
        Some(Json::Array(values)) => values.iter().for_each(|value| visit(Some(value))),
        Some(Json::Object(values)) => values.iter().for_each(|(_, value)| visit(Some(value))),
        _ => visit(input),
    }
}

pub(super) fn add(values: &mut Vec<Vec<u8>>, prefix: &[u8], value: &[u8]) {
    if !value.is_empty() {
        values.push([prefix, value].concat());
    }
}

pub(super) fn append(values: &mut Vec<Vec<u8>>, value: &[u8]) {
    values.push(value.to_vec());
}

pub(super) fn serialize(
    interface: &[u8],
    argv: &[Vec<u8>],
    env: &[Vec<u8>],
) -> io::Result<BlobBuf> {
    let mut body = BlobBuf::new();
    body.msg_u32("action", 1);
    for (name, values) in [("command", argv), ("env", env)] {
        let array = body.msg_open_array(name);
        for value in values {
            if value.contains(&0) {
                return Err(io::Error::other("NUL in DHCPv6 command or environment"));
            }
            body.msg_string_bytes("", value);
        }
        body.msg_close(array);
    }
    body.msg_string_bytes("interface", interface);
    if body.payload().len() >= MAX_MSGLEN {
        return Err(io::Error::other("DHCPv6 setup request exceeds ubus limit"));
    }
    Ok(body)
}
