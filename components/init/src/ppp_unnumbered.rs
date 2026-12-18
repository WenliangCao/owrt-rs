//! Choose a local IPv4 endpoint directly from the cached netifd snapshot.
//! Do not turn addresses and prefix lengths into a positional string first.
use owrt_ubus::json::Json;
use std::net::Ipv4Addr;

#[derive(Clone, Copy)]
struct Candidate {
    address: Ipv4Addr,
    prefix: u8,
}

impl Candidate {
    fn parse(record: &Json) -> Option<Self> {
        let address = record.get("address")?.as_str()?.parse().ok()?;
        let prefix = match record.get("mask")? {
            Json::Int(value) => u8::try_from(*value).ok()?,
            value => {
                let digits = value.as_str()?;
                if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                digits.parse().ok()?
            }
        };
        (prefix <= 32).then_some(Self { address, prefix })
    }

    fn rank(self) -> (bool, u8) {
        // Prefer a usable shared subnet over a host-only address, then
        // longest prefix. Strict comparison keeps the first equal choice.
        (self.prefix != 32, self.prefix)
    }
}

pub(super) fn select(root: &Json, interface: &[u8]) -> Option<Ipv4Addr> {
    let statuses = root.get("interface").and_then(Json::as_array)?;
    let mut best: Option<Candidate> = None;
    for status in statuses {
        if status.get("interface").and_then(Json::as_bytes) != Some(interface) {
            continue;
        }
        let Some(addresses) = status.get("ipv4-address").and_then(Json::as_array) else {
            continue;
        };
        for candidate in addresses.iter().filter_map(Candidate::parse) {
            if best.is_none_or(|current| candidate.rank() > current.rank()) {
                best = Some(candidate);
            }
        }
    }
    best.map(|candidate| candidate.address)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn select_bytes(snapshot: &[u8], interface: &[u8]) -> Result<Option<Ipv4Addr>, String> {
        owrt_ubus::json::parse_bytes(if snapshot.is_empty() { b"{}" } else { snapshot })
            .map(|value| select(&value, interface))
    }

    #[test]
    fn all_prefix_pairs_choose_first_tie_or_longest_non_host_prefix() {
        for a in 0..=32 {
            for b in 0..=32 {
                let snapshot = format!(
                    r#"{{"interface":[{{"interface":"wan","ipv4-address":[{{"address":"192.0.2.1","mask":{a}}},{{"address":"192.0.2.2","mask":{b}}}]}}]}}"#
                );
                let pick_second = b != 32 && (a == 32 || b > a);
                let octet = if pick_second { 2 } else { 1 };
                assert_eq!(
                    select_bytes(snapshot.as_bytes(), b"wan").unwrap(),
                    Some(Ipv4Addr::new(192, 0, 2, octet)),
                    "{a} vs {b}"
                );
            }
        }
    }

    #[test]
    fn malformed_records_never_supply_cross_record_or_non_ip_values() {
        let snapshot = br#"{"interface":[
{"interface":"wrong","ipv4-address":[{"address":"198.51.100.1","mask":31}]},
{"interface":"wan","ipv4-address":[{"mask":24},{"address":"192.0.2.2"},
{"address":"24","mask":31},{"address":"::1","mask":31},{"address":"192.0.2.3","mask":33},
{"address":"192.0.2.4","mask":-1},{"address":"192.0.2.5","mask":true},
{"address":"192.0.2.6","mask":" 31"},{"mask":"26","address":"192.0.2.7"}]},
{"interface":"wan","ipv4-address":[{"mask":26,"address":"192.0.2.8"}]},
{"interface":"invalid","ipv4-address":[{"address":"192.0.2.1","mask":null}]}
]}"#;
        assert_eq!(
            select_bytes(snapshot, b"wan").unwrap(),
            Some(Ipv4Addr::new(192, 0, 2, 7))
        );
        for (input, name) in [
            (snapshot.as_slice(), b"invalid".as_slice()),
            (snapshot, b"absent"),
            (b"", b"wan"),
            (br#"{"interface":[{"interface":"wan","ipv4-address":{"unrelated":{"address":"192.0.2.1","mask":24}}}]}"#, b"wan"),
        ] {
            assert_eq!(select_bytes(input, name).unwrap(), None);
        }
        assert!(select_bytes(b"{oops", b"wan").is_err());
    }
}
