//! Device option catalogue. Labels follow luci-mod-network (Apache-2.0).
//! Automatic settings show the kernel default without pinning it in UCI.
use super::super::{check::interfaces::device, values};
use super::{
    Call, Json, Session,
    devices::{self, Kind, Origin},
    display, escape, flag,
    form::{Control::*, Field, Form, Options, field, name},
    string, text,
};
use crate::overview::natural;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Facts<'a> {
    devices: Vec<devices::Device<'a>>,
    mtu: String,
    mac: String,
    queue: String,
    flags: BTreeMap<&'static str, bool>,
    port: bool,
    pse: bool,
    pub parent_mtu: Option<i64>,
}

fn number(node: &Json, key: &str) -> Option<i64> {
    match node.get(key)? {
        Json::Int(n) => Some(*n),
        _ => None,
    }
}

impl<'a> Facts<'a> {
    pub fn read(f: &Form<'a>, row: &Json, bus: &mut impl Call, session: &Session) -> Self {
        let mut facts = Self {
            devices: devices::list(f.cfg, f.live),
            ..Self::default()
        };
        // A bare, offline Ethernet stanza is not a live netdev.
        // LuCI uses conf/default there, but still resolves named virtual
        // devices (such as a configured bridge which has not come up).
        let name = text(row, "name")
            .filter(|n| device(n) && !n.starts_with('@'))
            .filter(|n| facts.devices.iter().any(|d| d.present && d.name == *n));
        let net = &f.live.links;
        if let Some(name) = name {
            let dev = net.device(name);
            if let Some(flags) = dev.get("flags") {
                for key in ["promisc", "multicast"] {
                    facts.flags.insert(key, flag(flags, key));
                }
            }
            facts.port = net
                .physical_names()
                .any(|dev| values(net.device(dev), "bridge").contains(&name));
            if let Some(mtu) = number(dev, "mtu").filter(|n| *n > 0) {
                facts.mtu = mtu.to_string();
            }
            if let Some(qlen) = number(dev, "qlen") {
                facts.queue = qlen.to_string();
            }
            if let Some(mac) = text(dev, "mac") {
                facts.mac = mac.to_ascii_uppercase();
            }
            if matches!(text(row, "type"), Some("8021q" | "8021ad"))
                && let Some(parent) = text(row, "ifname")
            {
                facts.parent_mtu = number(net.device(parent), "mtu").filter(|n| *n > 0);
            }
            facts.pse = session
                .invoke(bus, "network.device", "status", [("name", string(name))])
                .is_ok_and(|reply| reply.get("pse").is_some_and(|p| !matches!(p, Json::Null)));
        }
        let name = name.unwrap_or("default");
        for (key, net, opt) in [
            ("acceptlocal", 4, "accept_local"),
            ("sendredirects", 4, "send_redirects"),
            ("arp_accept", 4, "arp_accept"),
            ("drop_gratuitous_arp", 4, "drop_gratuitous_arp"),
            ("ipv6", 6, "disable_ipv6"),
            ("ip6segmentrouting", 6, "seg6_enabled"),
            ("drop_unsolicited_na", 6, "drop_unsolicited_na"),
            ("learning", 0, "learning"),
            ("unicast_flood", 0, "unicast_flood"),
            ("isolate", 0, "isolated"),
            ("multicast_to_unicast", 0, "multicast_to_unicast"),
            ("multicast_fast_leave", 0, "multicast_fast_leave"),
            (
                "drop_v4_unicast_in_l2_multicast",
                4,
                "drop_unicast_in_l2_multicast",
            ),
            (
                "drop_v6_unicast_in_l2_multicast",
                6,
                "drop_unicast_in_l2_multicast",
            ),
        ] {
            if !facts.port && (net == 0 || key.starts_with("drop_v")) {
                continue;
            }
            let path = if net == 0 {
                format!("/sys/class/net/{name}/brport/{opt}")
            } else {
                format!("/proc/sys/net/ipv{net}/conf/{name}/{opt}")
            };
            if !session.has(bus, "file", &path, "read") {
                continue;
            }
            if let Ok(data) = session.invoke(bus, "file", "read", [("path", string(path))])
                && let Some(raw) = text(&data, "data").map(str::trim)
                && matches!(raw, "0" | "1")
            {
                facts.flags.insert(key, (raw == "1") ^ (key == "ipv6"));
            }
        }
        facts
    }
    fn flag(&self, key: &str) -> Option<bool> {
        self.flags
            .get(key)
            .copied()
            .or_else(|| (!matches!(key, "multicast" | "promisc")).then_some(false))
    }
}

fn choices(f: &Form, row: &Json, facts: &Facts, key: &str) -> Options {
    let own = text(row, "name");
    let ports = key.starts_with("ifname_multi-");
    let current = values(row, name(key));
    let mut result = Options::new();
    for dev in &facts.devices {
        if !dev.present {
            continue;
        }
        let name = dev.name.as_str();
        if key == "name_simple" && matches!(dev.origin, Origin::Configured(..)) && own != Some(name)
        {
            continue;
        }
        if (ports || key == "_net_device_primary")
            && (own == Some(name)
                || matches!(dev.kind, Kind::Bridge | Kind::Bond)
                || flag(f.live.links.device(name), "wireless") && !current.contains(&name)
                || own.is_some_and(|parent| {
                    name.starts_with(parent) && name.as_bytes().get(parent.len()) == Some(&b'.')
                }))
        {
            continue;
        }
        result.push((
            dev.name.clone(),
            display::choice(f.page, f.live, &f.cfg.network, name, false),
        ));
    }
    result.sort_by(|a, b| natural(&a.0, &b.0));
    for name in current {
        if !result.iter().any(|(v, _)| v == name) {
            result.push((
                name.into(),
                display::choice(f.page, f.live, &f.cfg.network, name, true),
            ));
        }
    }
    result
}

fn package(f: &Form, id: &str, label: &str) -> String {
    let label = f.tr(label).replace("%s", &format!("<code>{id}</code>"));
    format!(r#"<a href="/cgi-bin/luci/admin/system/package-manager?query={id}">{label}</a>"#)
}

/// Tab order is presentation-only. LuCI appends options in registration
/// order across tabs, which is visible in the pending UCI change log.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    General,
    Advanced,
    Port,
    Bridge,
    Power,
}

impl Tab {
    pub(super) const ORDER: [(Self, &'static str, &'static str); 5] = [
        (Self::General, "devgeneral", "General device options"),
        (Self::Advanced, "devadvanced", "Advanced device options"),
        (Self::Port, "brport", "Bridge port specific options"),
        (Self::Bridge, "bridgevlan", "Bridge VLAN filtering"),
        (Self::Power, "devpse", "PoE / PSE options"),
    ];
}

pub(super) fn layout(
    f: &Form,
    row: &Json,
    new: bool,
    facts: &Facts,
    has_vlans: bool,
) -> Vec<(Tab, Field)> {
    use Tab::*;
    let mut types = f.options(&[("", "Network device")]);
    let mut packages = String::new();
    if f.available.has("bonding") {
        types.push(("bonding".into(), f.tr("Bonding/Aggregation device")));
    } else if new {
        packages.push_str(&package(f, "kmod-bonding", "For bonding, install %s"));
        packages.push_str("<br>");
    }
    types.extend(f.options(&[
        ("bridge", "Bridge device"),
        ("8021q", "VLAN (802.1q)"),
        ("8021ad", "VLAN (802.1ad)"),
        ("macvlan", "MAC VLAN"),
        ("veth", "Virtual Ethernet"),
    ]));
    if f.available.has("vrf") && f.available.has("netifd_vrf") {
        types.push(("vrf".into(), f.tr("VRF device")));
    } else if new && !f.available.has("vrf") {
        packages.push_str(&package(f, "kmod-vrf", "For VRF, install %s"));
        packages.push_str("<br>");
    }
    let bridge = text(row, "type") == Some("bridge");
    let (base, vid) = text(row, "name")
        .and_then(|n| n.rsplit_once('.'))
        .filter(|(_, n)| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
        .unwrap_or_default();
    let selected = text(row, "type").unwrap_or_default();
    let bond = if new {
        f.available.has("bonding")
    } else {
        selected == "bonding"
    };
    let vrf = if new {
        f.available.has("vrf") && f.available.has("netifd_vrf")
    } else {
        selected == "vrf"
    };
    let mut fields=vec![
        (General,field("type","Device type",Select(types)).help(packages)),
        (General,field("name_simple","Existing device",Device(choices(f,row,facts,"name_simple")))),
        (General,field("ifname_single","Base device",Device(choices(f,row,facts,"ifname_single"))).default(base)),
        (General,field("vid","VLAN ID",Text).default(vid)),
        (General,field("mode","Mode",Select([("vepa","VEPA (Virtual Ethernet Port Aggregator)"),("private","Private (Prevent communication between MAC VLANs)"),("bridge","Bridge (Support direct communication between MAC VLANs)"),("passthru","Pass-through (Mirror physical device to single MAC VLAN)")].into_iter().map(|(k,v)|(k.into(),escape(f.page.lang.context(v,"MACVLAN mode")))).collect()))),
        (General,field("name_complex","Device name",Text)),
        (Advanced,field("ingress_qos_mapping","Ingress QoS mapping",List).help(f.tr("Defines a mapping of VLAN header priority to the Linux internal packet priority on incoming frames"))),
        (Advanced,field("egress_qos_mapping","Egress QoS mapping",List).help(f.tr("Defines a mapping of Linux internal packet priority to VLAN header priority but for outgoing frames"))),
    ];
    if bond {
        fields.extend([
        (General,field("ifname_multi-bond","Aggregation ports",Ports(choices(f,row,facts,"ifname_multi-bond"))).help(f.tr("Specifies the wired ports to attach to this bonding."))),
        (General,field("policy","Bonding Policy",Select(f.options(&[("active-backup","Active backup"),("balance-rr","Round robin"),("balance-xor","Transmit hash - balance-xor"),("broadcast","Broadcast"),("802.3ad","LACP - 802.3ad"),("balance-tlb","Adaptive transmit load balancing"),("balance-alb","Adaptive load balancing")]))).default("balance-rr")),
        (General,field("all_ports_active","All ports active",Flag).help(f.tr("Allow receiving on inactive ports"))),
        (General,field("_net_device_primary","Primary Device",Device(choices(f,row,facts,"_net_device_primary")))),
        (Advanced,field("xmit_hash_policy","Slave selection hash policy",Select(f.options(&[("",""),("layer2","Layer 2"),("layer2+3","Layer 2+3"),("layer3+4","Layer 3+4"),("encap2+3","Encap 2+3"),("encap3+4","Encap 3+4")])))),
        (Advanced,field("ad_actor_system","MAC address for LACPDUs",Text).help(f.tr("This specifies the mac-address for the actor in protocol packet exchanges (LACPDUs). The value cannot be NULL or multicast."))),
        (Advanced,field("ad_actor_sys_prio","Priority",Text).hint("65535").help(f.tr("This specifies the AD system priority"))),
        (Advanced,field("ad_select","802.3ad aggregation logic",Select(f.options(&[("",""),("stable","Stable"),("bandwidth","Bandwidth"),("count","Count")])))),
        (Advanced,field("lacp_rate","802.3ad LACPDU packet rate",Select(f.options(&[("",""),("slow","Slow (every 30 seconds)"),("fast","Fast (every second)")])))),
        (Advanced,field("min_links","Min Links",Text).hint("1").help(f.tr("Minimum number of active links"))),
        (Advanced,field("packets_per_slave","Packets per slave",Text).hint("1").help(f.tr("Number of packets to transmit through a slave before moving to the next one. Slave is chosen at random when 0."))),
        (Advanced,field("lp_interval","Learning packets Interval",Text).hint("1").help(f.tr("Number of seconds between sent learning packets"))),
        (General,field("dynamic_lb","Dynamic load balance",Flag).help(f.tr("distribute traffic according to port load"))),
        (Advanced,field("resend_igmp","IGMP reports",Text).hint("1").help(f.tr("Specifies the number of IGMP membership reports to be issued after a failover event"))),
        (Advanced,field("num_peer_notif","Peer notifications",Text).hint("1").help(f.tr("Specify the number of peer notifications to be issued after a failover event."))),
        (Advanced,field("primary_reselect","Primary port reselection policy",Select(f.options(&[("",""),("always","Always"),("better","Better"),("failure","Failure")]))).default("always")),
        (Advanced,field("failover_mac","MAC address selection policy",Select(f.options(&[("none","none"),("active","Active"),("follow","Follow")])))),
        (Advanced,field("monitor_mode","Link monitoring mode",Select(f.options(&[("arp","ARP link monitoring"),("mii","MII link monitoring")]))).default("mii").help(package(f,"mii-tool","Install %s"))),
        (Advanced,field("monitor_interval","Monitor Interval",Text).hint("100").help(f.tr("Specifies the link monitoring frequency in milliseconds"))),
        (Advanced,field("arp_target","ARP monitor target IP address",List)),
        (General,field("arp_all_targets","All ARP Targets",Flag).help(f.tr("All ARP targets must be reachable to consider the link valid"))),
        (Advanced,field("arp_validate","ARP validation policy",Select(f.options(&[("none","None"),("active","Active"),("backup","Backup"),("all","All"),("filter","Filter"),("filter_active","Filter active"),("filter_backup","Filter backup")])))),
        (Advanced,field("use_carrier","Use Carrier",Flag).help(f.tr("Use carrier status instead of MII result"))),
        (Advanced,field("updelay","Monitor link-up delay",Text).hint("0").help(f.tr("Delay before enabling port after MII link up event (msec)"))),
        (Advanced,field("downdelay","Monitor link-down delay",Text).hint("0").help(f.tr("Delay before enabling port after MII link down event (msec)"))),
    ]);
    }
    fields.push((General,field("ifname_multi-bridge",if bridge{"Bridge ports"}else{"Ports"},Ports(choices(f,row,facts,"ifname_multi-bridge"))).help(f.tr(if bridge{"Specifies the wired ports to attach to this bridge. In order to attach wireless networks, choose the associated interface as network in the wireless settings."}else{"Specifies the devices to attach to this VRF. In order to attach wireless networks, choose the associated interface as network in the wireless settings."}))));
    if vrf {
        fields.push((
            General,
            field(
                "table",
                "Routing table",
                Combo(
                    f.available
                        .tables
                        .iter()
                        .map(|(name, id)| (name.clone(), format!("{} ({id})", escape(name))))
                        .collect(),
                ),
            ),
        ));
    }
    fields.extend([
        (General,field("bridge_empty","Bring up empty bridge",Flag).help(f.tr("Bring up the bridge interface even if no ports are attached"))),
        (Advanced,field("priority","Priority",Text).hint("32767")),
        (Advanced,field("ageing_time","Ageing time",Text).hint("30").help(f.tr("Timeout in seconds for learned MAC addresses in the forwarding database"))),
        (Advanced,field("stp","Enable <abbr title=\"Spanning Tree Protocol\">STP</abbr>",Flag).help(f.tr("Enables the Spanning Tree Protocol on this bridge"))),
        (Advanced,field("hello_time","Hello interval",Text).hint("1").help(f.tr("Interval in seconds for STP hello packets"))),
        (Advanced,field("forward_delay","Forward delay",Text).hint("8").help(f.tr("Time in seconds to spend in listening and learning states"))),
        (Advanced,field("max_age","Maximum age",Text).hint("10").help(f.tr("Timeout in seconds until topology updates on link loss"))),
        (Advanced,field("igmp_snooping","Enable <abbr title=\"Internet Group Management Protocol\">IGMP</abbr> snooping",Flag).help(f.tr("Enables IGMP snooping on this bridge"))),
        (Advanced,field("hash_max","Maximum snooping table size",Text).hint("512")),
        (Advanced,field("multicast_querier","Enable multicast querier",Flag).default(if text(row,"igmp_snooping")==Some("1"){"1"}else{"0"})),
        (Advanced,field("robustness","Robustness",Text).hint("2").help(f.tr("The robustness value allows tuning for the expected packet loss on the network. If a network is expected to be lossy, the robustness value may be increased. IGMP is robust to (Robustness-1) packet losses"))),
        (Advanced,field("query_interval","Query interval",Text).hint("12500").help(f.tr("Interval in centiseconds between multicast general queries. By varying the value, an administrator may tune the number of IGMP messages on the subnet; larger values cause IGMP Queries to be sent less often"))),
        (Advanced,field("query_response_interval","Query response interval",Text).hint("1000").help(f.tr("The max response time in centiseconds inserted into the periodic general queries. By varying the value, an administrator may tune the burstiness of IGMP messages on the subnet; larger values make the traffic less bursty, as host responses are spread out over a larger interval"))),
        (Advanced,field("last_member_interval","Last member interval",Text).hint("100").help(f.tr("The max response time in centiseconds inserted into group-specific queries sent in response to leave group messages. It is also the amount of time between group-specific query messages. This value may be tuned to modify the \"leave latency\" of the network. A reduced value results in reduced time to detect the loss of the last member of a group"))),
        (General,field("mtu","MTU",Text).hint(&facts.mtu)),
        (General,field("macaddr","MAC address",Text).hint(&facts.mac)),
        (General,field("peer_name","Peer device name",Text).hint("veth0")),
        (General,field("peer_macaddr","Peer MAC address",Text)),
        (General,field("txqueuelen","TX queue length",Text).hint(&facts.queue)),
    ]);
    if facts.pse {
        let state = || Select(f.options(&[("", "Default"), ("1", "Enabled"), ("0", "Disabled")]));
        fields.extend([
        (Power,field("pse","PoE (C33)",state()).help(f.tr("Power over Ethernet (IEEE 802.3af/at/bt) control for this port. Requires PSE hardware support."))),
        (Power,field("pse_podl","PoDL",state()).help(f.tr("Power over Data Lines (IEEE 802.3bu/cg) for single-pair Ethernet."))),
        (Power,field("pse_power_limit","Power limit (mW)",Text).hint(f.page.lang.tr("auto")).help(f.tr("Maximum power budget for this port in milliwatts. Leave empty for default/maximum."))),
        (Power,field("pse_priority","Port priority",Select(f.options(&[("","Default"),("1","Critical"),("2","High"),("3","Low")]))).help(f.tr("Priority level for power allocation when total power budget is exceeded."))),
    ]);
    }
    fields.extend([
        (Advanced,field("promisc","Enable promiscuous mode",Auto(facts.flag("promisc")))),
        (Advanced,field("rpfilter","Reverse path filter",Select(f.options(&[("","disabled"),("loose","Loose filtering"),("strict","Strict filtering")])))),
        (Advanced,field("acceptlocal","Accept local",Auto(facts.flag("acceptlocal"))).help(f.tr("Accept packets with local source addresses"))),
        (Advanced,field("sendredirects","Send ICMP redirects",Auto(facts.flag("sendredirects")))),
        (Advanced,field("arp_accept","Honor gratuitous ARP",Auto(facts.flag("arp_accept"))).help(f.tr("When enabled, new ARP table entries are added from received gratuitous ARP requests or replies, otherwise only preexisting table entries are updated, but no new hosts are learned."))),
        (Advanced,field("drop_gratuitous_arp","Drop gratuitous ARP",Auto(facts.flag("drop_gratuitous_arp"))).help(f.tr("Drop all gratuitous ARP frames, for example if there’s a known good ARP proxy on the network and such frames need not be used or in the case of 802.11, must not be used to prevent attacks."))),
        (Advanced,field("neighreachabletime","Neighbour cache validity",Text).hint("30000").help(f.tr("Time in milliseconds"))),
        (Advanced,field("neighgcstaletime","Stale neighbour cache timeout",Text).hint("60").help(f.tr("Timeout in seconds"))),
        (Advanced,field("neighlocktime","Minimum ARP validity time",Text).hint("0").help(f.tr("Minimum required time in seconds before an ARP entry may be replaced. Prevents ARP cache thrashing."))),
        (General,field("ipv6","Enable IPv6",Auto(facts.flag("ipv6")))),
        (Advanced,field("ip6segmentrouting","Enable IPv6 segment routing",Auto(facts.flag("ip6segmentrouting")))),
        (Advanced,field("drop_unsolicited_na","Drop unsolicited NA",Auto(facts.flag("drop_unsolicited_na"))).help(f.tr("Drop all unsolicited neighbor advertisements, for example if there’s a known good NA proxy on the network and such frames need not be used or in the case of 802.11, must not be used to prevent attacks."))),
        (General,field("mtu6","IPv6 MTU",Text).hint(&facts.mtu)),
        (General,field("dadtransmits","DAD transmits",Text).hint("1").help(f.tr("Amount of Duplicate Address Detection probes to send"))),
        (Advanced,field("multicast","Enable multicast support",Auto(facts.flag("multicast")))),
        (Advanced,field("igmpversion","Force IGMP version",Select(f.options(&[("","No enforcement"),("1","Enforce IGMPv1"),("2","Enforce IGMPv2"),("3","Enforce IGMPv3")])))),
        (Advanced,field("mldversion","Force MLD version",Select(f.options(&[("","No enforcement"),("1","Enforce MLD version 1"),("2","Enforce MLD version 2")])))),
    ]);
    if facts.port {
        fields.extend([
            (
                Port,
                field(
                    "learning",
                    "Enable MAC address learning",
                    Auto(facts.flag("learning")),
                ),
            ),
            (
                Port,
                field(
                    "unicast_flood",
                    "Enable unicast flooding",
                    Auto(facts.flag("unicast_flood")),
                ),
            ),
            (
                Port,
                field("isolate", "Port isolation", Auto(facts.flag("isolate"))).help(
                    f.tr("Only allow communication with non-isolated bridge ports when enabled"),
                ),
            ),
            (
                Port,
                field(
                    "multicast_router",
                    "Multicast routing",
                    Select(f.options(&[("", "Never"), ("1", "Learn"), ("2", "Always")])),
                ),
            ),
            (
                Port,
                field(
                    "multicast_to_unicast",
                    "Multicast to unicast",
                    Auto(facts.flag("multicast_to_unicast")),
                )
                .help(f.tr("Forward multicast packets as unicast packets on this device.")),
            ),
            (
                Port,
                field(
                    "multicast_fast_leave",
                    "Enable multicast fast leave",
                    Auto(facts.flag("multicast_fast_leave")),
                ),
            ),
            (
                Port,
                field(
                    "drop_v4_unicast_in_l2_multicast",
                    "Drop nested IPv4 unicast",
                    Auto(facts.flag("drop_v4_unicast_in_l2_multicast")),
                )
                .help(f.tr("Drop layer 2 multicast frames containing IPv4 unicast packets.")),
            ),
            (
                Port,
                field(
                    "drop_v6_unicast_in_l2_multicast",
                    "Drop nested IPv6 unicast",
                    Auto(facts.flag("drop_v6_unicast_in_l2_multicast")),
                )
                .help(f.tr("Drop layer 2 multicast frames containing IPv6 unicast packets.")),
            ),
        ]);
    }
    fields.push((
        Bridge,
        field("vlan_filtering", "Enable VLAN filtering", Flag).default(if has_vlans {
            "1"
        } else {
            "0"
        }),
    ));
    for (_, opt) in &mut fields {
        opt.immutable = !new
            && matches!(
                opt.key,
                "type" | "name_simple" | "name_complex" | "ifname_single" | "vid"
            );
    }
    fields
}
