//! Device option and bridge VLAN invariants used by both browser and CGI.
//! The port table does not represent untagged, tagged and PVID with
//! independent flags: a non-member cannot have a PVID.
use super::{interfaces::device, ipset::mac, unsigned};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Membership {
    Absent,
    Untagged,
    Tagged,
    UntaggedPrimary,
    TaggedPrimary,
}

impl Membership {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "-" => Self::Absent,
            "u" => Self::Untagged,
            "t" => Self::Tagged,
            "u*" => Self::UntaggedPrimary,
            "t*" => Self::TaggedPrimary,
            _ => return None,
        })
    }
    pub fn primary(self) -> bool {
        matches!(self, Self::UntaggedPrimary | Self::TaggedPrimary)
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Absent => "-",
            Self::Untagged => "u",
            Self::Tagged => "t",
            Self::UntaggedPrimary => "u*",
            Self::TaggedPrimary => "t*",
        }
    }
    pub fn toggle(self, action: &str) -> Self {
        match (self, action) {
            (_, "-") => Self::Absent,
            (_, "t") if self.primary() => Self::TaggedPrimary,
            (_, "u") if self.primary() => Self::UntaggedPrimary,
            (_, "t") | (Self::TaggedPrimary, "*") => Self::Tagged,
            (_, "u") | (Self::UntaggedPrimary, "*") => Self::Untagged,
            (Self::Tagged, "*") => Self::TaggedPrimary,
            (Self::Untagged, "*") => Self::UntaggedPrimary,
            _ => self,
        }
    }
}

pub fn visible<'a>(key: &str, get: impl Fn(&str) -> Option<&'a str>) -> bool {
    let kind = get("type").unwrap_or_default();
    let vlan = matches!(kind, "8021q" | "8021ad");
    let policy = get("policy");
    let bridge = kind == "bridge";
    let bond = kind == "bonding";
    let arp = bond && get("monitor_mode") == Some("arp");
    match key {
        "name_simple" => kind.is_empty(),
        "name_complex" => !kind.is_empty(),
        "ifname_single" => vlan || kind == "macvlan",
        "vid" | "ingress_qos_mapping" | "egress_qos_mapping" => vlan,
        "mode" => kind == "macvlan",
        "peer_name" | "peer_macaddr" => kind == "veth",
        "ifname_multi-bridge" => bridge || kind == "vrf",
        "table" => kind == "vrf",
        "bridge_empty" | "priority" | "ageing_time" | "stp" | "igmp_snooping"
        | "multicast_querier" | "vlan_filtering" => bridge,
        "hello_time" | "forward_delay" | "max_age" => bridge && get("stp") == Some("1"),
        "hash_max" => bridge && get("igmp_snooping") == Some("1"),
        "robustness" | "query_interval" | "query_response_interval" | "last_member_interval" => {
            bridge && get("multicast_querier") == Some("1")
        }
        "mtu6" | "dadtransmits" | "ip6segmentrouting" | "drop_unsolicited_na" => {
            matches!(get("ipv6"), Some("1" | "1!"))
        }
        "igmpversion"
        | "mldversion"
        | "multicast_router"
        | "multicast_to_unicast"
        | "multicast_fast_leave"
        | "drop_v4_unicast_in_l2_multicast"
        | "drop_v6_unicast_in_l2_multicast" => matches!(get("multicast"), Some("1" | "1!")),
        "ifname_multi-bond" | "policy" | "all_ports_active" | "resend_igmp" | "num_peer_notif"
        | "primary_reselect" | "failover_mac" | "monitor_mode" | "monitor_interval" => bond,
        "_net_device_primary" => bond && policy == Some("active-backup"),
        "xmit_hash_policy" => {
            bond && matches!(policy, Some("balance-xor" | "802.3ad" | "balance-tlb"))
        }
        "dynamic_lb" => bond && policy == Some("balance-tlb"),
        "lp_interval" => bond && matches!(policy, Some("balance-tlb" | "balance-alb")),
        "packets_per_slave" => bond && policy == Some("balance-rr"),
        "ad_actor_system" | "ad_actor_sys_prio" | "ad_select" | "lacp_rate" | "min_links" => {
            bond && policy == Some("802.3ad")
        }
        "arp_target" | "arp_all_targets" => arp,
        "arp_validate" => {
            arp && matches!(
                policy,
                Some("balance-rr" | "active-backup" | "balance-xor" | "broadcast")
            )
        }
        "use_carrier" | "updelay" | "downdelay" => bond && get("monitor_mode") == Some("mii"),
        _ => true,
    }
}
pub fn problem(key: &str, value: &str) -> Option<&'static str> {
    if value.chars().any(char::is_control) {
        return Some("valid string");
    }
    if value.is_empty() {
        return matches!(
            key,
            "vid" | "name_simple" | "name_complex" | "ifname_single" | "vlan"
        )
        .then_some("non-empty value");
    }
    let range = |low: u32, high: u32| {
        (!unsigned(value)
            || !value
                .parse::<u32>()
                .is_ok_and(|n| (low..=high).contains(&n)))
        .then_some("value between %f and %f")
    };
    match key {
        "name_simple"
        | "name_complex"
        | "ifname_single"
        | "peer_name"
        | "ifname_multi-bond"
        | "ifname_multi-bridge"
        | "_net_device_primary"
            if value.starts_with('@') || value == "-" || !device(value) =>
        {
            Some("valid device name")
        }
        "mtu" => range(576, 9200),
        "mtu6" => range(0, 9200),
        "vlan" | "vid" => range(1, 4094),
        "priority" => range(0, 65535),
        "hello_time" => range(1, 10),
        "forward_delay" => range(2, 30),
        "max_age" => range(6, 40),
        "robustness" => range(1, u32::MAX),
        "ad_actor_sys_prio" | "packets_per_slave" => range(1, 65535),
        "resend_igmp" | "num_peer_notif" => range(0, 255),
        "macaddr" | "ad_actor_system" | "peer_macaddr" if !mac(value) => Some("valid MAC address"),
        "arp_target" if value.parse::<std::net::IpAddr>().is_err() => Some("valid IP address"),
        "ingress_qos_mapping" | "egress_qos_mapping" => {
            let priority = |val: &str| unsigned(val) && val.parse::<u32>().is_ok();
            (!value
                .split_once(':')
                .is_some_and(|(a, b)| priority(a) && priority(b)))
            .then_some("Expecting two priority values separated by a colon")
        }
        "ageing_time"
        | "hash_max"
        | "query_interval"
        | "query_response_interval"
        | "last_member_interval"
        | "txqueuelen"
        | "dadtransmits"
        | "neighreachabletime"
        | "neighgcstaletime"
        | "neighlocktime"
        | "pse_power_limit"
        | "min_links"
        | "lp_interval"
        | "monitor_interval"
        | "updelay"
        | "downdelay"
            if !unsigned(value) =>
        {
            Some("positive integer value")
        }
        _ => None,
    }
}
