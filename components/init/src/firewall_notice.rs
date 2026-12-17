//! Revalidate the firewall zone through the existing fw4 authority. A
//! network status reply supplies data, never shell assignments to evaluate.
use crate::wire::request;
use owrt_ubus::{BlobBuf, json::Json};
use std::io;
use std::process::{Command, Stdio};

fn eligible(action: &str, address_delta: bool, data_delta: bool) -> bool {
    action == "ifup" || action == "ifupdate" && (address_delta || data_delta)
}

fn zone(reply: &Json) -> Option<&str> {
    reply
        .get("data")?
        .get("zone")?
        .as_str()
        .filter(|v| !v.is_empty())
}

fn fw4(kind: &str, key: &str) -> bool {
    Command::new("/sbin/fw4")
        .args(["-q", kind, key])
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn run() -> io::Result<u8> {
    let action = std::env::var("ACTION").unwrap_or_default();
    if !eligible(
        &action,
        std::env::var_os("IFUPDATE_ADDRESSES").is_some_and(|s| !s.is_empty()),
        std::env::var_os("IFUPDATE_DATA").is_some_and(|s| !s.is_empty()),
    ) {
        return Ok(0);
    }
    let interface = std::env::var("INTERFACE").unwrap_or_default();
    if interface.is_empty()
        || !interface
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return Ok(0);
    }
    if !Command::new("/etc/init.d/firewall")
        .arg("enabled")
        .status()
        .is_ok_and(|s| s.success())
    {
        return Ok(0);
    }
    if !fw4("network", &interface)
        && !request(
            &format!("network.interface.{interface}"),
            "status",
            &BlobBuf::new(),
        )
        .is_ok_and(|reply| zone(&reply).is_some_and(|name| fw4("zone", name)))
    {
        return Ok(0);
    }
    let device = std::env::var("DEVICE").unwrap_or_default();
    let _ = Command::new("/usr/bin/logger")
        .args(["-t", "firewall"])
        .arg(format!(
            "Reloading firewall due to {action} of {interface} ({device})"
        ))
        .status();
    crate::boot::status(Command::new("/sbin/fw4").args(["-q", "reload"]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;

    #[test]
    fn only_a_relevant_interface_event_and_explicit_zone_are_accepted() {
        assert!(eligible("ifup", false, false));
        assert!(eligible("ifupdate", true, false));
        assert!(eligible("ifupdate", false, true));
        assert!(!eligible("ifupdate", false, false));
        assert!(!eligible("ifdown", true, true));
        for (src, expected) in [
            (r#"{"data":{"zone":"lan"}}"#, Some("lan")),
            (r#"{"data":{"zone":""}}"#, None),
            (r#"{"data":{"zone":4}}"#, None),
            (r#"{"zone":"not-in-data"}"#, None),
        ] {
            assert_eq!(zone(&parse(src).unwrap()), expected);
        }
    }
}
