//! Construct one odhcp6c prefix hint. Never start the process or assign a prefix.
use crate::iaid;
use std::net::Ipv6Addr;

fn length(value: &[u8]) -> bool {
    std::str::from_utf8(value)
        .ok()
        .and_then(|value| value.parse::<u8>().ok())
        .is_some_and(|value| value <= 128)
}

fn network(value: &[u8]) -> bool {
    let Some(slash) = value.iter().position(|&byte| byte == b'/') else {
        return false;
    };
    let (address, prefix) = value.split_at(slash);
    length(&prefix[1..])
        && std::str::from_utf8(address).is_ok_and(|address| address.parse::<Ipv6Addr>().is_ok())
}

pub(super) fn choose(interface: &[u8], requested: &[u8]) -> Option<(Vec<u8>, bool)> {
    if requested == b"no" {
        return None;
    }
    let raw = if requested.is_empty() || requested == b"auto" {
        b"0".as_slice()
    } else {
        requested
    };
    let explicit = raw
        .iter()
        .rposition(|&byte| byte == b':')
        .map(|colon| (&raw[..colon], &raw[colon + 1..]))
        .filter(|(_, suffix)| {
            (1..=8).contains(&suffix.len()) && suffix.iter().all(u8::is_ascii_hexdigit)
        });
    let default_iaid;
    let (body, id) = match explicit {
        Some(pair) => pair,
        None => {
            default_iaid = iaid::hex(interface);
            (raw, default_iaid.as_slice())
        }
    };
    let numeric = body.strip_prefix(b"/").unwrap_or(body);
    let (hint, warned) = if length(numeric) {
        (numeric, false)
    } else if network(body) {
        (body, false)
    } else {
        // Do not hand a negative length, bare IPv6 address, or a token
        // containing whitespace to the existing shell argument assembly.
        (b"0".as_slice(), true)
    };
    Some(([hint, b":", id].concat(), warned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_dispatch_keeps_original_valid_forms_and_warns_on_malformed_argv() {
        let cases = [
            ("", "0:0c93fa56", false),
            ("auto", "0:0c93fa56", false),
            ("no", "", false),
            ("/56", "56:0c93fa56", false),
            ("128", "128:0c93fa56", false),
            ("129", "0:0c93fa56", true),
            ("-1", "0:0c93fa56", true),
            ("/-1", "0:0c93fa56", true),
            ("+48", "+48:0c93fa56", false),
            ("0056", "0056:0c93fa56", false),
            ("56:aBcD", "56:aBcD", false),
            ("56:123456789", "0:0c93fa56", true),
            ("2001:db8::/56", "2001:db8::/56:0c93fa56", false),
            ("2001:db8::/56:AbC", "2001:db8::/56:AbC", false),
            ("2001:db8::/129", "0:0c93fa56", true),
            ("2001:db8::1", "0:1", true),
            ("2001:db8::", "0:0c93fa56", true),
            (" 56 ", "0:0c93fa56", true),
            ("56 :1", "0:1", true),
            ("/56:C", "56:C", false),
            ("garbage:12", "0:12", true),
            ("56|1", "0:0c93fa56", true),
            ("18446744073709551616", "0:0c93fa56", true),
        ];
        for (requested, expected, warning) in cases {
            let (out, warned) = choose(b"eth0.35", requested.as_bytes()).unwrap_or_default();
            assert_eq!(out.as_slice(), expected.as_bytes(), "{requested}");
            assert_eq!(warned, warning, "{requested}");
        }
    }

    #[test]
    fn all_valid_lengths_keep_the_same_explicit_iaid() {
        for length in 0..=128 {
            let length = length.to_string();
            let (output, warned) =
                choose(b"ignored", format!("/{length}:Ab0001").as_bytes()).unwrap();
            assert!(!warned);
            assert_eq!(output, format!("{length}:Ab0001").as_bytes());
        }
    }
}
