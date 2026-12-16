//! Parse the caller's existing snapshot. Never refresh it or invoke ubus here.
use owrt_ubus::json::{self, Json};
use std::io::{self, Write};

pub const ACTION: &str = "--network-device-query";

fn append_value(out: &mut Vec<u8>, value: &Json) {
    match value {
        Json::Null => {}
        Json::Bool(value) => out.push(if *value { b'1' } else { b'0' }),
        Json::Int(value) => out.extend(value.to_string().bytes()),
        Json::Float(value) => out.extend(format!("{value:.6}").bytes()),
        Json::Str(_) | Json::Bytes(_) => {
            if let Some(value) = value.as_bytes() {
                out.extend(value.split(|byte| *byte == 0).next().unwrap_or_default());
            }
        }
        Json::Array(values) => {
            for index in 0..values.len() {
                if index > 0 {
                    out.push(b' ');
                }
                out.extend(index.to_string().bytes());
            }
        }
        Json::Object(values) => {
            for (index, (key, _)) in values.iter().enumerate() {
                if index > 0 {
                    out.push(b' ');
                }
                out.extend(key.as_bytes());
            }
        }
    }
}

fn lookup(snapshot: &[u8], interface: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let root = json::parse_bytes(if snapshot.is_empty() { b"{}" } else { snapshot })?;
    let Some(statuses) = root.get("interface") else {
        return Ok(None);
    };
    if interface.is_empty() {
        return Ok(statuses.get("l3_device").map(|device| {
            let mut out = Vec::new();
            append_value(&mut out, device);
            out
        }));
    }
    let Some(statuses) = statuses.as_array() else {
        return Ok(None);
    };
    let mut result = None::<Vec<u8>>;
    for status in statuses {
        if status.get("interface").and_then(Json::as_bytes) != Some(interface) {
            continue;
        }
        let Some(device) = status.get("l3_device") else {
            continue;
        };
        if let Some(out) = &mut result {
            out.push(b' ');
        }
        append_value(result.get_or_insert_with(Vec::new), device);
    }
    Ok(result)
}

pub fn run(snapshot: &[u8], interface: &[u8], mut stdout: impl Write) -> io::Result<u8> {
    let Some(value) = lookup(snapshot, interface).map_err(io::Error::other)? else {
        return Ok(1);
    };
    stdout.write_all(&value)?;
    stdout.flush()?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_snapshot_status_order_empty_and_nonstring_values() {
        let snapshot = br#"{"interface":[
{"interface":"wan","l3_device":"eth0.35","device":"eth0"},
{"interface":"dup","l3_device":""},{"interface":"dup","l3_device":"e1"},{"interface":"dup","l3_device":""},
{"interface":"empty","l3_device":""},{"interface":"null","l3_device":null},{"interface":"missing"},
{"interface":"number","l3_device":4294967296},{"interface":"float","l3_device":1.25},
{"interface":"bool","l3_device":false},{"interface":"array","l3_device":["e1","e2"]},
{"interface":"object","l3_device":{"a":"e1","b":"e2"}},{"interface":"quoted","l3_device":"a' b\n"}
]}"#;
        for (selector, expected) in [
            ("wan", Some("eth0.35")),
            ("dup", Some(" e1 ")),
            ("empty", Some("")),
            ("null", Some("")),
            ("missing", None),
            ("absent", None),
            ("", None),
            ("number", Some("4294967296")),
            ("float", Some("1.250000")),
            ("bool", Some("0")),
            ("array", Some("0 1")),
            ("object", Some("a b")),
            ("quoted", Some("a' b\n")),
        ] {
            let mut out = Vec::new();
            assert_eq!(
                run(snapshot, selector.as_bytes(), &mut out).unwrap(),
                u8::from(expected.is_none())
            );
            assert_eq!(out, expected.unwrap_or_default().as_bytes());
        }
        assert_eq!(
            lookup(br#"{"interface":{"l3_device":"plain"}}"#, b"").unwrap(),
            Some(b"plain".to_vec())
        );
        assert!(lookup(b"{oops", b"wan").is_err());
    }
}
