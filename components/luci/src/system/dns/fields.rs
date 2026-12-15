//! A closed option set shared by rendering and UCI staging. Flags
//! distinguish omitted-on-default from explicit zero; dropdown lists
//! and free-form lists have different storage and validation rules.
use super::Json;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Control {
    Input(&'static str),
    List(&'static str),
    Networks,
    Addresses,
    Types,
    Mac,
    Facility,
    On,
    Off,
    Keep,
}
use Control::*;

pub(super) struct Field {
    pub name: &'static str,
    pub title: &'static str,
    pub control: Control,
}

const fn field(name: &'static str, title: &'static str, control: Control) -> Field {
    Field {
        name,
        title,
        control,
    }
}

impl Field {
    pub fn active(&self, row: &Json) -> bool {
        let get = |key| row.get(key).and_then(Json::as_str).unwrap_or_default();
        match self.name {
            "minport" | "maxport" => get("queryport").is_empty(),
            "rebind_localhost" | "rebind_domain" => get("rebind_protection") == "1",
            "resolvfile" => get("noresolv") != "1",
            _ => true,
        }
    }
}

pub(super) struct Tab {
    pub name: &'static str,
    pub title: &'static str,
    pub fields: &'static [Field],
}
pub(super) const TABS: &[Tab] = &[
    Tab {
        name: "general",
        title: "General",
        fields: &[
            field(
                "local",
                "Resolve these locally",
                Input("/internal.example.com/private.example.com/example.org"),
            ),
            field("domain", "Local domain", Input("")),
            field("expandhosts", "Expand hosts", Off),
            field(
                "address",
                "Addresses",
                List("/router.local/router.lan/192.168.0.1"),
            ),
            field("allservers", "All servers", Off),
        ],
    },
    Tab {
        name: "cache",
        title: "Cache",
        fields: &[field("cache_rr", "Cache arbitrary RR", Types)],
    },
    Tab {
        name: "devices",
        title: "Devices &amp; Ports",
        fields: &[
            field("nonwildcard", "Non-wildcard", On),
            field("interface", "Listen interfaces", Networks),
            field("listen_address", "Listen addresses", Addresses),
            field("notinterface", "Exclude interfaces", Networks),
            field("port", "DNS server port", Input("53")),
            field("queryport", "DNS query port", Input("any")),
            field("minport", "Minimum source port #", Input("1024")),
            field("maxport", "Maximum source port #", Input("50000")),
        ],
    },
    Tab {
        name: "dnsrecords",
        title: "DNS Records",
        fields: &[],
    },
    Tab {
        name: "dnssecopt",
        title: "DNSSEC",
        fields: &[
            field("dnssec", "DNSSEC", Off),
            field("dnsseccheckunsigned", "DNSSEC check unsigned", On),
        ],
    },
    Tab {
        name: "filteropts",
        title: "Filter",
        fields: &[
            field("domainneeded", "Domain required", Off),
            field("rebind_protection", "Rebind protection", Keep),
            field("rebind_localhost", "Allow localhost", Off),
            field(
                "rebind_domain",
                "Domain whitelist",
                List("ihost.netflix.com"),
            ),
            field("localservice", "Local service only", Keep),
            field("boguspriv", "Filter private", On),
            field("filterwin2k", "Filter SRV/SOA service discovery", Off),
            field("filter_aaaa", "Filter IPv6 AAAA records", Off),
            field("filter_a", "Filter IPv4 A records", Off),
            field("filter_rr", "Filter arbitrary RR", Types),
            field("localise_queries", "Localise queries", Off),
            field("nonegcache", "No negative cache", Off),
            field(
                "bogusnxdomain",
                "IPs to override with {nxdomain}",
                List("64.94.110.11"),
            ),
        ],
    },
    Tab {
        name: "forward",
        title: "Forwards",
        fields: &[
            field("server", "DNS Forwards", List("/*.example.org/10.1.2.3")),
            field(
                "serversfile",
                "Additional servers file",
                Input("/etc/dnsmasq.servers"),
            ),
            field("addmac", "Add requestor MAC", Mac),
            field(
                "stripmac",
                "Remove MAC address before forwarding query",
                Off,
            ),
            field("addsubnet", "Add subnet address to forwards", Input("")),
            field(
                "stripsubnet",
                "Remove subnet address before forwarding query",
                Off,
            ),
        ],
    },
    Tab {
        name: "limits",
        title: "Limits",
        fields: &[
            field("ednspacket_max", "Max. EDNS0 packet size", Input("1280")),
            field("dnsforwardmax", "Max. concurrent queries", Input("150")),
            field("cachesize", "Size of DNS query cache", Input("150")),
            field("min_cache_ttl", "Min cache TTL", Input("60")),
            field("max_cache_ttl", "Max cache TTL", Input("3600")),
        ],
    },
    Tab {
        name: "logging",
        title: "Log",
        fields: &[
            field("logqueries", "Log queries", Off),
            field("logfacility", "Log facility", Facility),
        ],
    },
    Tab {
        name: "files",
        title: "Resolv &amp; Hosts Files",
        fields: &[
            field("noresolv", "Ignore resolv file", Off),
            field(
                "resolvfile",
                "Resolv file",
                Input("/tmp/resolv.conf.d/resolv.conf.auto"),
            ),
            field("strictorder", "Strict order", Off),
            field("ignore_hosts_dir", "Ignore hosts files directory", Off),
            field("nohosts", "Ignore {etc_hosts} file", Off),
            field(
                "addnhosts",
                "Additional hosts files",
                List("/etc/dnsmasq.hosts"),
            ),
        ],
    },
    Tab {
        name: "ipsets",
        title: "IP Sets",
        fields: &[],
    },
];

pub(super) const TYPES: [&str; 27] = [
    "ANY",
    "A",
    "AAAA",
    "ALIAS",
    "CAA",
    "CERT",
    "CNAME",
    "DS",
    "HINFO",
    "HIP",
    "HTTPS",
    "KEY",
    "LOC",
    "MX",
    "NAPTR",
    "NS",
    "OPENPGPKEY",
    "PTR",
    "RP",
    "SIG",
    "SOA",
    "SRV",
    "SSHFP",
    "SVCB",
    "TLSA",
    "TXT",
    "URI",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Record {
    Host,
    Srv,
    Mx,
    Alias,
    Raw,
    Set,
}

impl Record {
    pub const ALL: [Self; 6] = [
        Self::Host,
        Self::Srv,
        Self::Mx,
        Self::Alias,
        Self::Raw,
        Self::Set,
    ];
    pub fn parse(kind: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.kind() == kind)
    }
    pub fn kind(self) -> &'static str {
        match self {
            Self::Host => "domain",
            Self::Srv => "srvhost",
            Self::Mx => "mxhost",
            Self::Alias => "cname",
            Self::Raw => "dnsrr",
            Self::Set => "ipset",
        }
    }
    pub fn tab(self) -> (&'static str, &'static str) {
        match self {
            Self::Host => ("hosts", "Hostnames"),
            Self::Srv => ("srvhosts", "SRV"),
            Self::Mx => ("mxhosts", "MX"),
            Self::Alias => ("cnamehosts", "CNAME"),
            Self::Raw => ("dnsrr", "DNS-RR"),
            Self::Set => ("ipsets", "IP Sets"),
        }
    }
    pub fn inline(self) -> bool {
        matches!(self, Self::Srv | Self::Mx | Self::Alias)
    }

    pub const fn columns(self) -> &'static [Column] {
        match self {
            Self::Host => {
                const {
                    &[
                        required("name", "Hostname", ""),
                        required("ip", "IP address", ""),
                    ]
                }
            }
            Self::Srv => {
                const {
                    &[
                        required("srv", "SRV", "_sip._tcp.example.com."),
                        required("target", "Target", "sip.example.com."),
                        required("port", "Port", "5060"),
                        optional("class", "Priority", "10"),
                        optional("weight", "Weight", "50"),
                    ]
                }
            }
            Self::Mx => {
                const {
                    &[
                        required("domain", "Domain", "example.com."),
                        required("relay", "Relay", "relay.example.com."),
                        optional("pref", "Priority", "0"),
                    ]
                }
            }
            Self::Alias => {
                const {
                    &[
                        required("cname", "Domain", "www.example.com."),
                        required("target", "Target", "example.com."),
                    ]
                }
            }
            Self::Raw => {
                const {
                    &[
                        required("rrname", "Resource Record Name", "svcb.example.com."),
                        required("rrnumber", "Resource Record Number", "64"),
                        optional("hexdata", "Hex Data", ""),
                    ]
                }
            }
            Self::Set => {
                const {
                    &[
                        required("name", "Name of the set", ""),
                        required("domain", "FQDN", ""),
                        optional("table", "Netfilter table name", "fw4"),
                        optional("table_family", "Table IP family", ""),
                    ]
                }
            }
        }
    }
}

pub(super) struct Column {
    pub name: &'static str,
    pub title: &'static str,
    pub placeholder: &'static str,
    pub required: bool,
}
const fn required(name: &'static str, title: &'static str, placeholder: &'static str) -> Column {
    Column {
        name,
        title,
        placeholder,
        required: true,
    }
}
const fn optional(name: &'static str, title: &'static str, placeholder: &'static str) -> Column {
    Column {
        required: false,
        ..required(name, title, placeholder)
    }
}
