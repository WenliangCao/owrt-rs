//! The tab list is also the server's field allowlist. DHCP shares
//! dnsmasq instances with DNS, but not its record editors or DNS flags.
use super::super::instances::{Control::*, Tab, field};

pub(super) const DNSMASQ: &[Tab] = &[
    Tab {
        name: "general",
        title: "General",
        fields: &[
            field("authoritative", "Authoritative", Off),
            field("domain", "Local domain", Input("")),
            field("sequential_ip", "Allocate IPs sequentially", Off),
            field("dhcpleasemax", "Max. DHCP leases", Input("150")),
            field("address_as_local", "Resolve addresses locally", Off),
        ],
    },
    Tab {
        name: "devices",
        title: "Devices &amp; Ports",
        fields: &[
            field("nonwildcard", "Non-wildcard", On),
            field("interface", "Listen interfaces", Networks),
            field("listen_address", "Listen addresses", Addresses),
            field("notinterface", "Exclude interfaces", Networks),
        ],
    },
    Tab {
        name: "logging",
        title: "Log",
        fields: &[
            field("logdhcp", "Extra DHCP logging", Off),
            field("logfacility", "Log facility", Facility),
            field("quietdhcp", "Suppress logging", Off),
        ],
    },
    Tab {
        name: "files",
        title: "Files",
        fields: &[
            field("readethers", "Use %s", Off),
            field("leasefile", "Lease file", Input("")),
        ],
    },
    Tab {
        name: "relay",
        title: "Relay",
        fields: &[],
    },
    Tab {
        name: "tagsparent",
        title: "Tags",
        fields: &[],
    },
    Tab {
        name: "pxe_tftp",
        title: "PXE/TFTP",
        fields: &[
            field("enable_tftp", "Enable TFTP server", Off),
            field("tftp_root", "TFTP server root", Input("/")),
            field("dhcp_boot", "Network boot image", Input("pxelinux.0")),
        ],
    },
];

pub(super) const ODHCPD: &[Tab] = &[
    Tab {
        name: "general",
        title: "General",
        fields: &[
            field("maindhcp", "DHCPv4", Off),
            field("leasefile", "Lease file", Input("")),
            field("leasetrigger", "Lease trigger", Input("")),
            field("hostsdir", "Hosts file", Input("")),
            field("piodir", "PIO directory", Input("")),
            field("loglevel", "Log level", Levels),
        ],
    },
    Tab {
        name: "pxe6",
        title: "PXE over IPv6",
        fields: &[],
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Grid {
    Host,
    Relay,
    Tag,
    Match,
    Vendor,
    User,
    Boot,
    Boot6,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Cell {
    Text(&'static str),
    Options(&'static str),
    Choice,
    Tokens,
    Flag,
    Local,
    Network,
}

pub(super) struct Column {
    pub name: &'static str,
    pub title: &'static str,
    pub cell: Cell,
    pub required: bool,
}

const fn col(name: &'static str, title: &'static str, cell: Cell, required: bool) -> Column {
    Column {
        name,
        title,
        cell,
        required,
    }
}

impl Grid {
    pub const ALL: [Self; 8] = [
        Self::Host,
        Self::Relay,
        Self::Tag,
        Self::Match,
        Self::Vendor,
        Self::User,
        Self::Boot,
        Self::Boot6,
    ];
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|g| g.kind() == s)
    }
    pub fn kind(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Relay => "relay",
            Self::Tag => "tag",
            Self::Match => "match",
            Self::Vendor => "vendorclass",
            Self::User => "userclass",
            Self::Boot => "boot",
            Self::Boot6 => "boot6",
        }
    }
    pub fn inline(self) -> bool {
        !matches!(self, Self::Host | Self::Boot)
    }
    pub fn columns(self) -> &'static [Column] {
        use Cell::*;
        match self {
            Self::Host => {
                const {
                    &[
                        col("name", "Hostname", Text(""), false),
                        col("mac", "MAC Addresses", Tokens, false),
                        col("ip", "IPv4 address", Choice, false),
                        col("leasetime", "Lease time", Choice, false),
                        col("duid", "DUID/IAIDs", Tokens, false),
                        col("hostid", "IPv6 Token", Text(""), false),
                        col("tag", "Set Tag", Tokens, false),
                        col("match_tag", "Match Tag", Tokens, false),
                        col("instance", "Instance", Choice, false),
                        col("broadcast", "Broadcast", Flag, false),
                        col("dns", "Forward/reverse DNS", Flag, false),
                    ]
                }
            }
            Self::Relay => {
                const {
                    &[
                        col("local_addr", "Relay from", Local, true),
                        col(
                            "server_addr",
                            "Relay to address",
                            Text("192.168.10.1#535"),
                            true,
                        ),
                        col("interface", "Only accept replies via", Network, false),
                    ]
                }
            }
            Self::Tag => {
                const {
                    &[
                        col(
                            "dhcp_option",
                            "Apply these DHCP Options",
                            Options("3,192.168.10.1,10.10.10.1"),
                            false,
                        ),
                        col("force", "Force", Flag, false),
                    ]
                }
            }
            Self::Match => {
                const {
                    &[
                        col(
                            "match",
                            "Match this client option(+value)",
                            Text("61,8c:80:90:01:02:03"),
                            true,
                        ),
                        col("networkid", "In order to Set this Tag", Choice, true),
                        col("force", "Force", Flag, false),
                    ]
                }
            }
            Self::Vendor => {
                const {
                    &[
                        col("vendorclass", "Match this Vendor Class", Text(""), true),
                        col("networkid", "In order to set this Tag", Choice, true),
                        col("force", "Force", Flag, false),
                    ]
                }
            }
            Self::User => {
                const {
                    &[
                        col("userclass", "Match this User Class", Text(""), true),
                        col("networkid", "In order to set this Tag", Choice, true),
                        col("force", "Force", Flag, false),
                    ]
                }
            }
            Self::Boot => {
                const {
                    &[
                        col("filename", "Filename", Text("pxelinux.0"), false),
                        col("servername", "Server name", Text("myNAS"), false),
                        col(
                            "serveraddress",
                            "Server address",
                            Text("192.168.1.2"),
                            false,
                        ),
                        col(
                            "dhcp_option",
                            "DHCP Options",
                            Options("option:root-path,192.168.1.2:/data/netboot/root"),
                            false,
                        ),
                        col("networkid", "Match this Tag", Text(""), false),
                        col("force", "Force", Flag, false),
                        col("instance", "Instance", Choice, false),
                    ]
                }
            }
            Self::Boot6 => {
                const {
                    &[
                        col("url", "URL", Text("tftp://[fd11::1]/pxe.efi"), false),
                        col("arch", "Architecture", Choice, false),
                    ]
                }
            }
        }
    }
}

// The installed view registers 39 twice; both entries display the last
// label and submit 39. Keep that observable binding, including the
// duplicate, rather than reinterpreting a selected or stored value as 40.
pub(super) const ARCH: &[(&str, &str)] = &[
    ("0", "00: x86 BIOS"),
    ("6", "06: x86 UEFI (IA32)"),
    ("7", "07: x64 UEFI"),
    ("10", "10: ARM 32-bit UEFI"),
    ("11", "11: ARM 64-bit UEFI"),
    ("15", "15: x86 UEFI boot from HTTP"),
    ("16", "16: x64 UEFI boot from HTTP"),
    ("17", "17: ebc boot from HTTP"),
    ("18", "18: ARM UEFI 32 boot from HTTP"),
    ("19", "19: ARM UEFI 64 boot from HTTP"),
    ("20", "20: pc/at bios boot from HTTP"),
    ("21", "21: ARM 32 uboot"),
    ("22", "22: ARM 64 uboot"),
    ("23", "23: ARM uboot 32 boot from HTTP"),
    ("24", "24: ARM uboot 64 boot from HTTP"),
    ("25", "25: RISC-V 32-bit UEFI"),
    ("26", "26: RISC-V 32-bit UEFI boot from HTTP"),
    ("27", "27: RISC-V 64-bit UEFI"),
    ("28", "28: RISC-V 64-bit UEFI boot from HTTP"),
    ("29", "29: RISC-V 128-bit UEFI"),
    ("30", "30: RISC-V 128-bit UEFI boot from HTTP"),
    ("31", "31: s390 Basic"),
    ("32", "32: s390 Extended"),
    ("33", "33: MIPS 32-bit UEFI"),
    ("34", "34: MIPS 64-bit UEFI"),
    ("35", "35: Sunway 32-bit UEFI"),
    ("36", "36: Sunway 64-bit UEFI"),
    ("37", "37: LoongArch 32-bit UEFI"),
    ("38", "38: LoongArch 32-bit UEFI boot from HTTP"),
    ("39", "40: LoongArch 64-bit UEFI boot from HTTP"),
    ("39", "40: LoongArch 64-bit UEFI boot from HTTP"),
    ("41", "41: ARM rpiboot"),
];
