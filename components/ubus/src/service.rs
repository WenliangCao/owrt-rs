//! Native producers of procd `service.set` / `service.add` declarations.
//! This is a wire adapter only. The supervisor owns registration order and
//! duplicate handling; validation rules are opaque strings on the bus.
use crate::{blob::pad4, msg::MAX_MSGLEN, BlobBuf};

/// Append one table to an already open `validate` array. Pass name/rule
/// pairs, not defaults or shell source (e.g. `Field::registered_description`
/// for existing UCI declarations). Repeated declarations keep their order.
///
/// Fails without modifying the buffer on embedded NUL, an unencodable key
/// or exceeding the ubus field buffer limit. The enclosing request still
/// needs its normal transport-level size check.
pub fn append_validator(
    out: &mut BlobBuf,
    package: &str,
    section_type: &str,
    rules: &[(&str, &str)],
) -> std::io::Result<()> {
    // Each table costs a blob header plus its aligned blobmsg name.
    // Preflight so an error never publishes a partially written table.
    let mut total = out.payload().len() + 4 + pad4(2 + 1) + 4 + pad4(2 + 4 + 1);
    let headers = [("package", package), ("type", section_type)];
    for &(key, value) in headers.iter().chain(rules) {
        if key.len() > u16::MAX as usize
            || value.len() > MAX_MSGLEN
            || key.contains('\0')
            || value.contains('\0')
        {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        total += 4 + pad4(2 + key.len() + 1) + pad4(value.len() + 1);
        if total > MAX_MSGLEN {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
    }

    let item = out.msg_open_table("");
    for (name, value) in headers {
        out.msg_string(name, value);
    }
    let data = out.msg_open_table("data");
    for &(name, rule) in rules {
        out.msg_string(name, rule);
    }
    out.msg_close(data);
    out.msg_close(item);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_legacy_service_set_wire_shape_without_json() {
        let json = crate::json::parse(r#"{
            "name":"demo",
            "validate":[
                {"package":"system","type":"system","data":{"log_proto":"or(tcp, udp)","debug":"bool"}},
                {"package":"network","type":"switch_vlan","data":{"ports":"list(ports)"}},
                {"package":"system","type":"other","data":{}}
            ]
        }"#).unwrap();
        let mut b = BlobBuf::new();
        b.msg_string("name", "demo");
        let array = b.msg_open_array("validate");
        append_validator(
            &mut b,
            "system",
            "system",
            &[("log_proto", "or(tcp, udp)"), ("debug", "bool")],
        )
        .unwrap();
        append_validator(
            &mut b,
            "network",
            "switch_vlan",
            &[("ports", "list(ports)")],
        )
        .unwrap();
        append_validator(&mut b, "system", "other", &[]).unwrap();
        b.msg_close(array);
        assert_eq!(b.payload(), crate::convert::object_to_payload(&json));
    }

    #[test]
    fn the_preflight_includes_headers_terminators_and_alignment() {
        let mut sample = BlobBuf::new();
        let _array = sample.msg_open_array("validate");
        append_validator(&mut sample, "cfg", "kind", &[("key", "")]).unwrap();
        // Empty value + NUL already occupies four bytes.
        let longest = MAX_MSGLEN - sample.payload().len() + 3;
        for extra in 0..=4 {
            let rule = "a".repeat(longest + extra);
            let mut out = BlobBuf::new();
            let array = out.msg_open_array("validate");
            let previous = out.payload().len();
            let appended = append_validator(&mut out, "cfg", "kind", &[("key", &rule)]);
            assert_eq!(appended.is_ok(), extra == 0);
            assert_eq!(
                out.payload().len(),
                if extra == 0 { MAX_MSGLEN } else { previous }
            );
            out.msg_close(array);
        }
    }

    #[test]
    fn failed_append_leaves_the_previous_declaration_intact() {
        let mut b = BlobBuf::new();
        let array = b.msg_open_array("validate");
        append_validator(&mut b, "a", "b", &[("key", "bool")]).unwrap();
        let before = b.payload().to_vec();
        let long = "x".repeat(65536);
        let full = "x".repeat(MAX_MSGLEN);
        for pair in [
            ("bad\0key", "ok"),
            ("ok", "bad\0value"),
            (&long, "bool"),
            ("ok", &full),
        ] {
            assert!(append_validator(&mut b, "c", "d", &[("first", "string"), pair]).is_err());
            assert_eq!(b.payload(), before);
        }
        b.msg_close(array);
        let field = crate::blob::fields(b.payload()).next().unwrap();
        assert_eq!(field.children().count(), 1);
    }
}
