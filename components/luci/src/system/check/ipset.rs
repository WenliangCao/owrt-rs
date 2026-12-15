//! fw4's LuCI form accepts both v4 and v6 literals independently of the
//! family selector. It also accepts MAC addresses but not transport ports.
use super::routing::network;

pub(super) fn mac(s: &str) -> bool {
    let pair = |s: &str| s.len() == 2 && s.bytes().all(|c| c.is_ascii_hexdigit());
    // LuCI coerces the first octet as a decimal JS number. A letter
    // therefore makes it NaN, not a hexadecimal multicast check.
    s.len() == 17
        && s.split(':').all(pair)
        && s.split(':').count() == 6
        && !s[..2].parse::<u8>().is_ok_and(|v| v & 1 != 0)
}

fn name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'_' | b'.'))
        && b.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'/' | b'_' | b'.' | b'-'))
}

pub fn invalid(key: &str, s: &str) -> Option<&'static str> {
    match key {
        "name" if s.is_empty() => Some("non-empty value"),
        "name" if !name(s) => Some("Invalid set name"),
        "maxelem" => super::invalid("log_port", s),
        "entry"
            if !s.is_empty() && !mac(s) && !network(s, false, true) && !network(s, true, true) =>
        {
            Some("One of the following: %s")
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn value_boundaries() {
        for ok in ["a", "_1", "a/b-c", ".x"] {
            assert_eq!(invalid("name", ok), None);
        }
        for bad in ["", "9", "x ", "*", "a\n", "/x", "网络"] {
            assert!(invalid("name", bad).is_some());
        }
        for ok in [
            "192.0.2.1/32",
            "2001:db8::1",
            "::/128",
            "192.0.2.1/255.255.255.0",
            "02:00:00:00:00:01",
            "ff:ff:ff:ff:ff:ff",
        ] {
            assert_eq!(invalid("entry", ok), None);
        }
        for bad in [
            "192.0.2.1/33",
            "::/129",
            "::/",
            "53:59",
            "02:00:00:00:00",
            "01:00:00:00:00:01",
            "192.0.2.0/+1",
        ] {
            assert!(invalid("entry", bad).is_some());
        }
        assert_eq!(invalid("maxelem", "65535"), None);
        assert!(invalid("maxelem", "65536").is_some());
    }
}
