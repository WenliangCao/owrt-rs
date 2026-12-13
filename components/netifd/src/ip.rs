//! Delegated prefixes and how they are carved up between interfaces.
//!
//! This is `interface_update_prefix_assignments` and `interface_prefix_assign`
//! from interface-ip.c. The algorithm is a first-fit walk over a list kept in
//! ascending order of the assigned offset, with a sentinel entry marking the
//! end of the prefix. Both the resulting offsets and the order the assignments
//! are reported in come out of that list, so the list discipline is
//! reproduced rather than replaced with a sort.

use std::net::Ipv6Addr;

/// A prefix netifd can assign out of: the ULA from `globals`, or one
/// delegated to an interface by DHCPv6-PD.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevicePrefix {
    pub addr: Ipv6Addr,
    pub length: u8,
    pub preferred_until: Option<u32>,
    pub valid_until: Option<u32>,
    /// The excluded prefix (RFC 6603), if the upstream sent one.
    pub excl: Option<(Ipv6Addr, u8)>,
    /// `pclass`: the uplink interface's name, or `local` for the ULA.
    pub class: String,
    /// The uplink, or `None` for the ULA.
    pub iface: Option<String>,
}

impl DevicePrefix {
    /// `interface_ip_add_device_prefix` clears the host part below `length`
    /// before storing the prefix.
    pub fn new(addr: Ipv6Addr, length: u8, class: &str, iface: Option<&str>) -> Self {
        Self {
            addr: clear_if_addr(addr, length),
            length,
            preferred_until: None,
            valid_until: None,
            excl: None,
            class: class.to_string(),
            iface: iface.map(|s| s.to_string()),
        }
    }
    // prefix_cmp compares addr through length within one owner's vlist.
    fn same_network(&self, other: &Self) -> bool {
        self.addr == other.addr && self.length == other.length
    }
}

/// IUF_PREFIX and null routes to withdraw before swapping an owner's prefixes.
pub fn delegated_changes(
    prefixes: &[DevicePrefix],
    iface: &str,
    fresh: &[DevicePrefix],
    keep: bool,
) -> (bool, Vec<(Ipv6Addr, u8)>) {
    let owned = || {
        prefixes
            .iter()
            .filter(|p| p.iface.as_deref() == Some(iface))
    };
    let departing: Vec<_> = owned()
        .filter(|p| !keep && !fresh.iter().any(|n| p.same_network(n)))
        .map(|p| (p.addr, p.length))
        .collect();
    // interface_update_prefix latches the bit across all callbacks. For an
    // existing key, any deadline change (even a change back) entails some
    // input differing from the original pair. Class and exclusion are
    // payload, not part of this notification predicate.
    let changed = !departing.is_empty()
        || fresh.iter().any(|n| {
            !owned().any(|p| {
                p.same_network(n)
                    && p.preferred_until == n.preferred_until
                    && p.valid_until == n.valid_until
            })
        });
    (changed, departing)
}

/// Replace one owner's prefixes in protocol callback order. The reference
/// `interface_update_prefix` unlinks the old node and uses list_add at the
/// head even on renewal. This order is observable: network_get_ipaddr6 uses
/// the first prefix assignment when the interface has no explicit address.
pub fn replace_prefixes(
    prefixes: &mut Vec<DevicePrefix>,
    iface: Option<&str>,
    fresh: Vec<DevicePrefix>,
) -> usize {
    let before = prefixes.len();
    prefixes.retain(|p| p.iface.as_deref() != iface);
    let removed = before - prefixes.len();
    if let Some(iface) = iface {
        // A single replacement can renew the same key more than once.
        update_prefixes(prefixes, iface, fresh);
    } else {
        for prefix in fresh {
            prefixes.insert(0, prefix);
        }
    }
    removed
}

/// The same callback order when the update keeps what it does not mention: a
/// renewed prefix moves to the head, every other one stays where it was.
pub fn update_prefixes(prefixes: &mut Vec<DevicePrefix>, iface: &str, fresh: Vec<DevicePrefix>) {
    for prefix in fresh {
        prefixes.retain(|p| p.iface.as_deref() != Some(iface) || !p.same_network(&prefix));
        prefixes.insert(0, prefix);
    }
}

/// `clear_if_addr`: zero every bit below the prefix length.
pub fn clear_if_addr(addr: Ipv6Addr, length: u8) -> Ipv6Addr {
    let mut o = addr.octets();
    let len = length.min(128) as usize;
    for (i, b) in o.iter_mut().enumerate() {
        let bit = i * 8;
        if bit >= len {
            *b = 0;
        } else if bit + 8 > len {
            let keep = len - bit;
            *b &= !0u8 << (8 - keep);
        }
    }
    Ipv6Addr::from(o)
}

/// What an interface asks for out of a prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssignRequest {
    pub name: String,
    /// `ip6assign`; only 48..=64 takes part in assignment at all.
    pub length: u8,
    /// `ip6hint`, already shifted the way netifd stores it; `None` is the
    /// "anywhere" request the C spells as -1.
    pub hint: Option<u32>,
    /// `ip6weight`.
    pub weight: i32,
    /// `ip6class`: when non-empty, the prefix's class must be in it.
    pub classes: Vec<String>,
}

/// One placed assignment. `assigned` is the offset within the prefix, in units
/// of the 32 bits that follow the first 32 — the C stores it in
/// `addr.s6_addr32[1]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assignment {
    pub name: String,
    pub length: u8,
    pub assigned: u32,
}

/// A list entry during placement: the real assignments plus the two synthetic
/// entries (the end sentinel and the excluded prefix).
#[derive(Clone, Debug)]
struct Entry {
    name: String,
    length: u8,
    /// `int32_t` in the C: -1 means "not yet placed".
    assigned: i64,
}

/// `interface_prefix_assign`: first fit. With `assigned` already chosen the
/// entry has to land in a hole that contains it; with `assigned == -1` the
/// next aligned hole is taken. Returns the index the entry was inserted at.
fn prefix_assign(list: &mut Vec<Entry>, e: &mut Entry) -> bool {
    let asize: i64 = (1i64 << (64 - e.length)) - 1;
    let mut current: i64 = 0;
    for i in 0..list.len() {
        let c_assigned = list[i].assigned;
        if e.assigned != -1 {
            if e.assigned >= current && e.assigned + asize < c_assigned {
                list.insert(i, e.clone());
                return true;
            }
        } else {
            current = (current + asize) & !asize;
            if current + asize < c_assigned {
                e.assigned = current;
                list.insert(i, e.clone());
                return true;
            }
        }
        current = list[i].assigned + (1i64 << (64 - list[i].length));
    }
    false
}

/// `prefix_assignment_cmp`: shortest assignment first, then highest weight,
/// then interface name.
fn later_order(a: &(AssignRequest, Entry), b: &(AssignRequest, Entry)) -> std::cmp::Ordering {
    a.1.length
        .cmp(&b.1.length)
        .then(b.0.weight.cmp(&a.0.weight))
        .then(a.0.name.cmp(&b.0.name))
}

/// `interface_update_prefix_assignments`.
///
/// `requests` must be in netifd's interface order, which is its vlist order:
/// by interface name. The returned assignments are in the list's own order,
/// which is what `ipv6-prefix-assignment` and the `assigned` table report.
/// Returns no assignments when the parent or exclusion cannot be represented
/// by the signed subnet-offset model; a zero-length exclusion is absent.
pub fn assign(prefix: &DevicePrefix, requests: &[AssignRequest]) -> Vec<Assignment> {
    // The signed offset model needs a positive end sentinel. A /1 would
    // require 2^63, and lengths above /64 cannot contain an assignable subnet.
    // Fail closed for unrepresentable exclusions too: ignoring one could hand
    // out a subnet explicitly withheld by the upstream. The pinned C uses
    // undefined shifts for these lengths; normal /48../64 behavior is retained.
    if !(2..=64).contains(&prefix.length)
        || prefix
            .excl
            .is_some_and(|(_, length)| length == 1 || length > 64)
    {
        return Vec::new();
    }
    // Only the second 32-bit word is writable by assignment_address.
    // A wider parent must not let offset 2^32 wrap back to zero.
    let offset_bits = 64 - prefix.length;
    let end = 1i64 << offset_bits.min(32);
    let mut list = vec![Entry {
        name: String::new(),
        length: 64,
        assigned: end,
    }];

    // the excluded prefix, inserted at the head as the C's list_add does
    if let Some((excl_addr, excl_length)) = prefix.excl.filter(|(_, length)| *length != 0) {
        // Locate the exclusion in the *whole* parent before intersecting
        // it with the representable window. Do not alias distant subnets.
        let network = (u128::from(excl_addr) >> 64) as u64;
        let assigned = (network & ((1u64 << offset_bits) - 1)) as i64;
        if assigned < end {
            list.insert(
                0,
                Entry {
                    name: "!excluded".to_string(),
                    length: excl_length,
                    assigned,
                },
            );
        }
    }

    let mut later: Vec<(AssignRequest, Entry)> = Vec::new();
    for r in requests {
        if r.length < 48 || r.length > 64 {
            continue;
        }
        if !r.classes.is_empty() && !r.classes.contains(&prefix.class) {
            continue;
        }
        let mut e = Entry {
            name: r.name.clone(),
            length: r.length,
            assigned: r.hint.map(|h| h as i64).unwrap_or(-1),
        };
        if e.assigned == -1 || !prefix_assign(&mut list, &mut e) {
            // a hint that would not fit is downgraded to "anywhere", exactly
            // as the C does after warning about it
            e.assigned = -1;
            later.push((r.clone(), e));
        }
    }

    later.sort_by(later_order);
    for (_, mut e) in later {
        loop {
            if prefix_assign(&mut list, &mut e) {
                break;
            }
            e.length += 1;
            if e.length > 64 {
                break;
            }
            e.assigned = -1;
        }
    }

    list.into_iter()
        .filter(|e| !e.name.is_empty() && e.name != "!excluded")
        .map(|e| Assignment {
            name: e.name,
            length: e.length,
            assigned: e.assigned as u32, // placement requires 0 <= assigned < end <= 2^32
        })
        .collect()
}

/// The address an assignment covers: the prefix with the offset OR-ed into the
/// second 32-bit word, as `interface_ip_dump_prefix_assignment_list` computes.
pub fn assignment_address(prefix: &DevicePrefix, assigned: u32) -> Ipv6Addr {
    let mut o = prefix.addr.octets();
    let word1 = u32::from_be_bytes([o[4], o[5], o[6], o[7]]) | assigned;
    o[4..8].copy_from_slice(&word1.to_be_bytes());
    Ipv6Addr::from(o)
}

/// `generate_ifaceid` with the default `IFID_FIXED` selection, whose fixed id
/// is `::1`: keep the prefix and set the low 64 bits from the fixed id.
pub fn local_address(prefix_addr: Ipv6Addr, fixed_iface_id: Ipv6Addr) -> Ipv6Addr {
    let mut o = prefix_addr.octets();
    o[8..16].copy_from_slice(&fixed_iface_id.octets()[8..16]);
    Ipv6Addr::from(o)
}

/// `eui64_ifaceid`: derive the low 64 bits from an Ethernet MAC address
/// (`mac[0] ^ 0x02, mac[1], mac[2], 0xff, 0xfe, mac[3], mac[4], mac[5]`).
pub fn eui64_address(prefix_addr: Ipv6Addr, mac: [u8; 6]) -> Ipv6Addr {
    let mut o = prefix_addr.octets();
    o[8..16].copy_from_slice(&[
        mac[0] ^ 0x02,
        mac[1],
        mac[2],
        0xff,
        0xfe,
        mac[3],
        mac[4],
        mac[5],
    ]);
    Ipv6Addr::from(o)
}

/// `random_ifaceid`: fill the low 64 bits from `/dev/urandom`, falling back
/// to a non-zero monotonic-clock + PID mix if `/dev/urandom` cannot be read.
pub fn random_address(prefix_addr: Ipv6Addr) -> Ipv6Addr {
    use std::io::Read;
    let mut host = [0u8; 8];
    let ok = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut host))
        .is_ok();
    if !ok {
        let mut x = crate::clock::now_ms().wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ (std::process::id() as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x ^= x >> 30;
        x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x ^= x >> 27;
        x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^= x >> 31;
        host = x.to_be_bytes();
    }
    if host == [0; 8] {
        host[7] = 1;
    }
    let mut o = prefix_addr.octets();
    o[8..16].copy_from_slice(&host);
    Ipv6Addr::from(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(name: &str, length: u8) -> AssignRequest {
        AssignRequest {
            name: name.into(),
            length,
            hint: None,
            weight: 0,
            classes: vec![],
        }
    }

    #[test]
    fn delegated_callbacks_match_versioned_keys_and_sticky_notifications() {
        use std::collections::BTreeMap;

        let pd =
            |addr: &str, len| DevicePrefix::new(addr.parse().unwrap(), len, "wan", Some("wan"));
        let a = pd("2001:db8:1::", 56);
        let b = pd("2001:db8:1::", 64);
        let mut other = a.clone();
        other.iface = Some("wan2".into());
        let mut renamed = pd("2001:db8:1::123", 56);
        renamed.class = "guest".into();
        let mut preferred = a.clone();
        preferred.preferred_until = Some(5);
        let mut valid = a.clone();
        valid.valid_until = Some(8);
        let mut excluded = a.clone();
        excluded.excl = Some((a.addr, 64));
        let alphabet = [a.clone(), b.clone(), renamed, preferred, valid, excluded];

        // Versioned last-writer map, compared to the production list. Vary
        // initial ownership, generation, every word of up to four callbacks,
        // and a second owner sharing the same network.
        let key = |p: &DevicePrefix| (p.addr, p.length);
        for mask in 0..4 {
            let mut initial = vec![other.clone()];
            if mask & 1 != 0 {
                initial.insert(0, a.clone());
            }
            if mask & 2 != 0 {
                initial.push(b.clone());
            }
            for keep in [false, true] {
                for len in 0..=4 {
                    for mut word in 0..alphabet.len().pow(len) {
                        let mut model = BTreeMap::new();
                        for (clock, p) in initial.iter().rev().enumerate() {
                            if p.iface.as_deref() == Some("wan") {
                                model.insert(key(p), (clock, p));
                            }
                        }
                        let mut changed = false;
                        let mut fresh = Vec::new();
                        for clock in 0..len {
                            let p = &alphabet[word % alphabet.len()];
                            word /= alphabet.len();
                            if let Some((_, old)) =
                                model.insert(key(p), (initial.len() + clock as usize, p))
                            {
                                changed |= old.preferred_until != p.preferred_until
                                    || old.valid_until != p.valid_until;
                            } else {
                                changed = true;
                            }
                            fresh.push(p.clone());
                        }
                        let mut deleted = Vec::new();
                        model.retain(|&k, (clock, _)| {
                            if !keep && *clock < initial.len() {
                                changed = true;
                                deleted.push(k);
                                return false;
                            }
                            true
                        });
                        let mut order: Vec<_> = model.into_values().collect();
                        order.push((initial.len() - 1 - usize::from(mask & 1 != 0), &other));
                        order.sort_by_key(|(clock, _)| std::cmp::Reverse(*clock));
                        let expected: Vec<_> = order.into_iter().map(|(_, p)| p.clone()).collect();
                        let (notify, mut departing) =
                            delegated_changes(&initial, "wan", &fresh, keep);
                        departing.sort();
                        assert_eq!(
                            (notify, departing),
                            (changed, deleted),
                            "{initial:?} -> {fresh:?}, keep={keep}"
                        );
                        let mut actual = initial.clone();
                        if keep {
                            update_prefixes(&mut actual, "wan", fresh);
                        } else {
                            replace_prefixes(&mut actual, Some("wan"), fresh);
                        }
                        assert_eq!(actual, expected);
                    }
                }
            }
        }
    }

    #[test]
    fn a_wide_parent_never_wraps_an_assignment_into_an_exclusion() {
        let address = "2001:db8::".parse().unwrap();
        let mut prefix = DevicePrefix::new(address, 31, "wan", Some("wan"));
        prefix.excl = Some((address, 32));
        assert!(assign(&prefix, &[req("lan", 64)]).is_empty());
        // The other /32, however, has no overlap with encodable offsets.
        prefix.excl = Some(("2001:db9::".parse().unwrap(), 32));
        assert_eq!(assign(&prefix, &[req("lan", 64)])[0].assigned, 0);
    }

    #[test]
    fn delegated_prefix_precedes_ula_in_the_address_selected_by_network_sh() {
        let ula = DevicePrefix::new("fd00:1234::".parse().unwrap(), 48, "local", None);
        let pd = DevicePrefix::new("2001:db8:1::".parse().unwrap(), 64, "wan6", Some("wan6"));
        let mut prefixes = Vec::new();
        replace_prefixes(&mut prefixes, None, vec![ula]);
        replace_prefixes(&mut prefixes, Some("wan6"), vec![pd]);

        // Project the assignments through the real status encoder. On this
        // LAN ipv6-address is empty and network.sh selects assignment[0].
        let mut lan = crate::interface::Interface::new("lan");
        lan.state = crate::interface::State::Up;
        for p in &prefixes {
            for assignment in assign(p, &[req("lan", 60)]) {
                let addr = assignment_address(p, assignment.assigned);
                lan.prefix_assignments
                    .push(crate::interface::PrefixAssignment {
                        addr,
                        length: assignment.length,
                        preferred_until: None,
                        valid_until: None,
                        local: Some((
                            local_address(addr, "::1".parse().unwrap()),
                            assignment.length,
                        )),
                        owner: Some((p.iface.clone(), p.addr, p.length)),
                        route: None,
                    });
            }
        }
        let mut buf = owrt_ubus::BlobBuf::new();
        lan.dump_status_with(&mut buf, 0, &lan.proto_ip.prefixes);
        let status = owrt_ubus::convert::fields_to_json(buf.payload()).unwrap();
        let owrt_ubus::json::Json::Array(addresses) = status.get("ipv6-address").unwrap() else {
            panic!()
        };
        assert!(addresses.is_empty());
        let owrt_ubus::json::Json::Array(assignments) =
            status.get("ipv6-prefix-assignment").unwrap()
        else {
            panic!()
        };
        assert_eq!(assignments.len(), 2);
        let first = assignments[0].get("local-address").unwrap();
        assert_eq!(
            first.get("address").and_then(owrt_ubus::json::Json::as_str),
            Some("2001:db8:1::1")
        );
    }

    #[test]
    fn renewal_ula_replacement_and_withdrawal_follow_c_list_add_order() {
        let prefix = |addr: &str, iface: Option<&str>| {
            DevicePrefix::new(addr.parse().unwrap(), 64, iface.unwrap_or("local"), iface)
        };
        let ula = prefix("fd00::", None);
        let wan = prefix("2001:db8:1::", Some("wan6"));
        let other = prefix("2001:db8:2::", Some("other6"));
        let mut prefixes = Vec::new();
        replace_prefixes(&mut prefixes, None, vec![ula.clone()]);
        replace_prefixes(&mut prefixes, Some("wan6"), vec![wan.clone()]);
        replace_prefixes(&mut prefixes, Some("other6"), vec![other.clone()]);
        assert_eq!(prefixes, vec![other.clone(), wan.clone(), ula.clone()]);
        // Even an unchanged PD renewal moves that owner's node to the head.
        assert_eq!(
            replace_prefixes(&mut prefixes, Some("wan6"), vec![wan.clone()]),
            1
        );
        assert_eq!(prefixes, vec![wan.clone(), other.clone(), ula]);
        let new_ula = prefix("fd01::", None);
        replace_prefixes(&mut prefixes, None, vec![new_ula.clone()]);
        assert_eq!(prefixes, vec![new_ula.clone(), wan, other.clone()]);
        assert_eq!(replace_prefixes(&mut prefixes, Some("wan6"), vec![]), 1);
        assert_eq!(prefixes, vec![new_ula, other]);
    }

    #[test]
    fn multiple_pd_callbacks_are_prepended_in_notification_order() {
        let first = DevicePrefix::new("2001:db8:1::".parse().unwrap(), 64, "wan6", Some("wan6"));
        let last = DevicePrefix::new("2001:db8:2::".parse().unwrap(), 64, "wan6", Some("wan6"));
        let mut prefixes = Vec::new();
        replace_prefixes(
            &mut prefixes,
            Some("wan6"),
            vec![first.clone(), last.clone()],
        );
        assert_eq!(prefixes, vec![last, first]);
    }

    #[test]
    fn a_kept_update_adds_or_renews_without_withdrawing() {
        let pd = |addr: &str, iface: &str| {
            DevicePrefix::new(addr.parse().unwrap(), 64, iface, Some(iface))
        };
        let first = pd("2001:db8:1::", "wan6");
        let other = pd("2001:db8:2::", "other6");
        let mut prefixes = vec![other.clone(), first.clone()];
        update_prefixes(&mut prefixes, "wan6", vec![]);
        assert_eq!(prefixes, vec![other.clone(), first.clone()]);
        let second = pd("2001:db8:3::", "wan6");
        update_prefixes(&mut prefixes, "wan6", vec![second.clone()]);
        assert_eq!(prefixes, vec![second.clone(), other.clone(), first.clone()]);
        let mut renewed = first;
        renewed.valid_until = Some(60);
        update_prefixes(&mut prefixes, "wan6", vec![renewed.clone()]);
        assert_eq!(prefixes, vec![renewed, second, other]);
    }

    #[test]
    fn clearing_a_prefix_zeroes_below_the_length() {
        let a: Ipv6Addr = "2001:db8:1:2:3:4:5:6".parse().unwrap();
        assert_eq!(
            clear_if_addr(a, 48),
            "2001:db8:1::".parse::<Ipv6Addr>().unwrap()
        );
        assert_eq!(
            clear_if_addr(a, 60),
            "2001:db8:1::".parse::<Ipv6Addr>().unwrap()
        );
        assert_eq!(
            clear_if_addr(a, 64),
            "2001:db8:1:2::".parse::<Ipv6Addr>().unwrap()
        );
        assert_eq!(clear_if_addr(a, 0), Ipv6Addr::UNSPECIFIED);
    }

    #[test]
    fn unrepresentable_prefixes_never_allocate_or_panic() {
        let address = "2001:db8::".parse().unwrap();
        for length in [0, 1, 65, 128, 255] {
            let prefix = DevicePrefix::new(address, length, "wan", Some("wan"));
            assert!(assign(&prefix, &[req("lan", 64)]).is_empty());
        }
        for length in [1, 65, 80, 128, 255] {
            let mut prefix = DevicePrefix::new(address, 56, "wan", Some("wan"));
            prefix.excl = Some((address, length));
            assert!(assign(&prefix, &[req("lan", 64)]).is_empty());
        }
    }

    #[test]
    fn normal_prefix_range_and_zero_length_exclusion_keep_their_assignments() {
        for length in 48..=64 {
            let mut prefix =
                DevicePrefix::new("2001:db8::".parse().unwrap(), length, "wan", Some("wan"));
            let expected = vec![Assignment {
                name: "lan".into(),
                length: 64,
                assigned: 0,
            }];
            assert_eq!(assign(&prefix, &[req("lan", 64)]), expected);
            // The C tests excl_length > 0: /0 means no exclusion.
            prefix.excl = Some(("2001:db8::".parse().unwrap(), 0));
            assert_eq!(assign(&prefix, &[req("lan", 64)]), expected);
        }
    }

    #[test]
    fn a_lone_60_out_of_a_48_lands_at_offset_zero() {
        let p = DevicePrefix::new("fd11:2233:4455::".parse().unwrap(), 48, "local", None);
        let got = assign(&p, &[req("lan", 60)]);
        assert_eq!(
            got,
            vec![Assignment {
                name: "lan".into(),
                length: 60,
                assigned: 0
            }]
        );
        assert_eq!(
            assignment_address(&p, 0),
            "fd11:2233:4455::".parse::<Ipv6Addr>().unwrap()
        );
        assert_eq!(
            local_address(assignment_address(&p, 0), "::1".parse().unwrap()),
            "fd11:2233:4455::1".parse::<Ipv6Addr>().unwrap()
        );
    }

    #[test]
    fn a_60_request_out_of_a_64_is_widened_to_a_64() {
        // the device's real case: ip6assign 60 on lan, but wan6 delegates a /64
        let p = DevicePrefix::new("2001:db8:1:2::".parse().unwrap(), 64, "wan6", Some("wan6"));
        let got = assign(&p, &[req("lan", 60)]);
        assert_eq!(
            got,
            vec![Assignment {
                name: "lan".into(),
                length: 64,
                assigned: 0
            }]
        );
    }

    #[test]
    fn two_interfaces_get_adjacent_blocks() {
        let p = DevicePrefix::new("fd00::".parse().unwrap(), 48, "local", None);
        let got = assign(&p, &[req("guest", 60), req("lan", 60)]);
        // both are /60 out of a /48, so the offsets step by 1 << (64-60) = 16
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].assigned, 0);
        assert_eq!(got[1].assigned, 16);
        // sorted by name, so `guest` is placed first and lands lower
        assert_eq!(got[0].name, "guest");
        assert_eq!(got[1].name, "lan");
    }

    #[test]
    fn the_shortest_request_is_placed_first() {
        let p = DevicePrefix::new("fd00::".parse().unwrap(), 48, "local", None);
        // `wide` asks for a /56, `narrow` for a /64; the /56 sorts first
        let got = assign(&p, &[req("narrow", 64), req("wide", 56)]);
        let wide = got.iter().find(|a| a.name == "wide").unwrap();
        let narrow = got.iter().find(|a| a.name == "narrow").unwrap();
        assert_eq!(wide.assigned, 0);
        assert!(narrow.assigned >= 1 << (64 - 56));
    }

    #[test]
    fn a_weight_breaks_a_length_tie_before_the_name_does() {
        let p = DevicePrefix::new("fd00::".parse().unwrap(), 48, "local", None);
        let mut a = req("aaa", 60);
        let mut b = req("bbb", 60);
        b.weight = 10;
        a.weight = 0;
        let got = assign(&p, &[a, b]);
        // higher weight is placed first, so `bbb` gets the lower offset even
        // though `aaa` sorts earlier by name
        assert_eq!(got[0].name, "bbb");
        assert_eq!(got[0].assigned, 0);
    }

    #[test]
    fn a_hint_is_honoured_when_it_fits() {
        let p = DevicePrefix::new("fd00::".parse().unwrap(), 48, "local", None);
        let mut r = req("lan", 60);
        r.hint = Some(0x20);
        let got = assign(&p, &[r]);
        assert_eq!(got[0].assigned, 0x20);
    }

    #[test]
    fn an_unfittable_hint_falls_back_to_first_fit() {
        let p = DevicePrefix::new("fd00::".parse().unwrap(), 60, "local", None);
        let mut r = req("lan", 60);
        // way past the end of a /60 prefix
        r.hint = Some(0xffff);
        let got = assign(&p, &[r]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].assigned, 0);
    }

    #[test]
    fn a_request_outside_48_to_64_takes_no_part() {
        let p = DevicePrefix::new("fd00::".parse().unwrap(), 48, "local", None);
        assert!(assign(&p, &[req("lan", 47)]).is_empty());
        assert!(assign(&p, &[req("lan", 65)]).is_empty());
    }

    #[test]
    fn a_class_that_does_not_match_is_skipped() {
        let p = DevicePrefix::new("fd00::".parse().unwrap(), 48, "local", None);
        let mut r = req("lan", 60);
        r.classes = vec!["wan6".into()];
        assert!(assign(&p, &[r.clone()]).is_empty());
        r.classes = vec!["local".into(), "wan6".into()];
        assert_eq!(assign(&p, &[r]).len(), 1);
    }

    #[test]
    fn an_excluded_prefix_pushes_the_assignment_past_it() {
        let mut p = DevicePrefix::new("2001:db8::".parse().unwrap(), 48, "wan6", Some("wan6"));
        // exclude the first /60 of the prefix
        p.excl = Some(("2001:db8::".parse().unwrap(), 60));
        let got = assign(&p, &[req("lan", 60)]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].name, "lan");
        assert!(got[0].assigned >= 16, "{got:?}");
    }

    #[test]
    fn assignment_address_ors_into_the_second_word() {
        let p = DevicePrefix::new("fd00::".parse().unwrap(), 48, "local", None);
        assert_eq!(
            assignment_address(&p, 0x10),
            "fd00:0:0:10::".parse::<Ipv6Addr>().unwrap()
        );
    }

    #[test]
    fn eui64_and_random_address_preserve_prefix_and_format_host_bits() {
        let p = "2001:db8:0:1::".parse::<Ipv6Addr>().unwrap();
        let eui = eui64_address(p, [0x02, 0x11, 0x22, 0x33, 0x44, 0x55]);
        assert_eq!(
            eui,
            "2001:db8:0:1:0011:22ff:fe33:4455"
                .parse::<Ipv6Addr>()
                .unwrap()
        );
        let eui_u = eui64_address(p, [0x00, 0xaa, 0xbb, 0xcc, 0xdd, 0xee]);
        assert_eq!(
            eui_u,
            "2001:db8:0:1:02aa:bbff:fecc:ddee"
                .parse::<Ipv6Addr>()
                .unwrap()
        );

        let r1 = random_address(p);
        let r2 = random_address(p);
        assert_eq!(&r1.octets()[..8], &p.octets()[..8]);
        assert_eq!(&r2.octets()[..8], &p.octets()[..8]);
        assert_ne!(r1.octets()[8..16], [0; 8]);
    }
}
