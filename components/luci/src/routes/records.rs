//! BusyBox prints alternating key/value tokens. iproute2 uses JSON;
//! in particular the two tools disagree about metrics, route types,
//! incomplete neighbours and the information carried by a rule.
use super::{Cell, Family, Json, View, field};
use std::fmt::Write as _;

fn link_local(address: &str) -> bool {
    matches!(
        address.as_bytes(),
        [b'f', b'e', b'8'..=b'9' | b'a'..=b'f', _, b':', ..]
    )
}

#[derive(Default)]
struct Flags<'a> {
    device: &'a str,
    lladdr: &'a str,
    via: Option<&'a str>,
    src: Option<&'a str>,
    from: Option<&'a str>,
    metric: Option<&'a str>,
    table: Option<&'a str>,
    protocol: Option<&'a str>,
}

fn flags(tokens: &str) -> Flags<'_> {
    let mut words = tokens.split_ascii_whitespace();
    let mut out = Flags::default();
    while let (Some(name), Some(word)) = (words.next(), words.next()) {
        match name {
            "dev" => out.device = word,
            "lladdr" => out.lladdr = word,
            "via" => out.via = Some(word),
            "src" => out.src = Some(word),
            "from" => out.from = Some(word),
            "metric" => out.metric = Some(word),
            "proto" => out.protocol = Some(word),
            "table" => out.table = Some(word),
            _ => {}
        }
    }
    out
}

pub(super) fn rule(line: &str) -> [Cell; 2] {
    let (priority, body) = line
        .split_once(':')
        .filter(|(p, b)| {
            !p.is_empty()
                && p.bytes().all(|v| v.is_ascii_digit())
                && b.starts_with(char::is_whitespace)
        })
        .unwrap_or_default();
    [Cell::text(priority), Cell::text(body.trim_start())]
}

fn scalar(entry: &Json, key: &str) -> Option<String> {
    match entry.get(key)? {
        Json::Str(text) if !text.is_empty() => Some(text.clone()),
        Json::Int(n) if *n != 0 => Some(n.to_string()),
        _ => None,
    }
}

fn show(entry: &Json, key: &str, fallback: &str) -> String {
    scalar(entry, key).unwrap_or_else(|| fallback.into())
}

fn protocol(raw: &str) -> &'static str {
    let Some(number) = raw.split('-').nth(1).and_then(|n| n.parse::<u8>().ok()) else {
        return "-";
    };
    match number {
        0 => "HOPOPT",
        1 => "ICMP",
        2 => "IGMP",
        3 => "GGP",
        4 => "IP-ENCAP",
        5 => "ST",
        6 => "TCP",
        8 => "EGP",
        9 => "IGP",
        12 => "PUP",
        17 => "UDP",
        20 => "HMP",
        22 => "XNS-IDP",
        27 => "RDP",
        29 => "ISO-TP4",
        33 => "DCCP",
        36 => "XTP",
        37 => "DDP",
        38 => "IDPR-CMTP",
        41 => "IPv6",
        43 => "IPv6-Route",
        44 => "IPv6-Frag",
        45 => "IDRP",
        46 => "RSVP",
        47 => "GRE",
        50 => "IPSEC-ESP",
        51 => "IPSEC-AH",
        57 => "SKIP",
        58 => "IPv6-ICMP",
        59 => "IPv6-NoNxt",
        60 => "IPv6-Opts",
        73 => "CPHB",
        81 => "VMTP",
        88 => "EIGRP",
        89 => "OSPFIGP",
        93 => "AX.25",
        94 => "IPIP",
        97 => "ETHERIP",
        98 => "ENCAP",
        103 => "PIM",
        108 => "IPCOMP",
        112 => "VRRP",
        115 => "L2TP",
        124 => "ISIS",
        132 => "SCTP",
        133 => "FC",
        135 => "Mobility-Header",
        136 => "UDPLite",
        137 => "MPLS-in-IP",
        138 => "MANET",
        139 => "HIP",
        140 => "Shim6",
        141 => "WESP",
        142 => "ROHC",
        _ => "-",
    }
}

impl View<'_> {
    fn device(&self, dev: &str, addr: &str) -> Cell {
        Cell::Badge(self.networks.label(dev, addr))
    }
    fn mac(&self, address: &str) -> Cell {
        if address.is_empty() {
            return Cell::text("undefined");
        }
        let mut label = address.to_ascii_uppercase();
        if let Some(vendor) = self
            .fingerprints
            .get(address)
            .map(|v| field(v, "vendor"))
            .filter(|s| !s.is_empty())
        {
            let _ = write!(label, " ({vendor})");
        }
        Cell::Text(label)
    }

    pub(super) fn neighbour(&self, line: &str) -> Option<[Cell; 3]> {
        let (addr, fields) = line.split_once(' ')?;
        let values = flags(fields);
        if link_local(addr) || values.lladdr.is_empty() {
            return None;
        }
        Some([
            Cell::text(addr),
            self.mac(values.lladdr),
            self.device(values.device, addr),
        ])
    }

    pub(super) fn json_neighbour(&self, entry: &Json) -> Option<[Cell; 4]> {
        let addr = field(entry, "dst");
        if addr.is_empty()
            || link_local(addr)
            || entry
                .get("state")
                .and_then(Json::as_array)
                .is_some_and(|state| state.iter().any(|s| s.as_str() == Some("FAILED")))
        {
            return None;
        }
        let mut fragments = Vec::new();
        if let Some(nud) = scalar(entry, "nud") {
            fragments.push(format!("; {}: {nud}", self.page.lang.tr("NUD")));
        }
        if entry.get("proxy") == Some(&Json::Null) {
            fragments.push(format!("; {}: ✅", self.page.lang.tr("Proxy")));
        }
        if entry.get("nomaster") == Some(&Json::Null) {
            fragments.push(format!(";  {} : ✅", self.page.lang.tr("No master")));
        }
        if let Some(vrf) = scalar(entry, "vrf") {
            fragments.push(format!("; {}: {vrf}", self.page.lang.tr("VRF")));
        }
        Some([
            Cell::Details {
                fragments,
                tooltip: entry.to_compact(),
            },
            Cell::text(addr),
            self.mac(field(entry, "lladdr")),
            self.device(field(entry, "dev"), addr),
        ])
    }

    pub(super) fn route(&self, family: Family, line: &str) -> Option<[Cell; 7]> {
        let (first, fields) = line
            .strip_prefix("unicast ")
            .unwrap_or(line)
            .split_once(' ')?;
        let dest = destination(family, first)?;
        if dest.split('/').next()?.parse::<std::net::IpAddr>().is_err() {
            return None;
        }
        let value = flags(fields);
        Some([
            self.device(value.device, dest),
            Cell::text(dest),
            Cell::text(value.via.unwrap_or("-")),
            Cell::text(value.src.or(value.from).unwrap_or("-")),
            Cell::text(value.metric.unwrap_or("0")),
            Cell::text(value.table.unwrap_or("main")),
            value.protocol.map_or(Cell::Missing, Cell::text),
        ])
    }

    pub(super) fn json_route(&self, family: Family, entry: &Json) -> Option<[Cell; 7]> {
        let dest = destination(family, field(entry, "dst"))?;
        let source = scalar(entry, "prefsrc").unwrap_or_else(|| show(entry, "from", "-"));
        Some([
            self.device(field(entry, "dev"), dest),
            Cell::text(dest),
            Cell::Text(show(entry, "gateway", "-")),
            Cell::Text(source),
            Cell::Text(show(entry, "metric", "-")),
            Cell::Text(show(entry, "table", "main")),
            match entry.get("protocol") {
                Some(Json::Str(text)) => Cell::text(text),
                Some(Json::Int(id)) => Cell::Text(id.to_string()),
                _ => Cell::Missing,
            },
        ])
    }

    pub(super) fn json_rule(&self, entry: &Json) -> [Cell; 11] {
        let mut fragments = Vec::new();
        for (key, name) in [("not", "Not"), ("nop", "No-op"), ("l3mdev", "L3Mdev")] {
            if entry.get(key) == Some(&Json::Null) {
                fragments.push(format!("; {}: ✅", self.page.lang.tr(name)));
            }
        }
        for (key, name) in [
            ("fwmark", "Fwmark"),
            ("from", "From"),
            ("to", "To"),
            ("tos", "ToS"),
            ("dsfield", "DSCP"),
            ("uidrange", "UID-range"),
            ("goto", "goto"),
            ("nat", "NAT"),
        ] {
            if let Some(value) = scalar(entry, key) {
                fragments.push(format!("; {}:{value}", self.page.lang.tr(name)));
            }
        }
        let interface = |name| scalar(entry, name).map_or_else(|| Cell::text("-"), Cell::Badge);
        let addr = |name, mask| match scalar(entry, name) {
            Some(value) => {
                if let Some(bits) = scalar(entry, mask) {
                    Cell::Text(format!("{value}/{bits}"))
                } else {
                    Cell::Text(value)
                }
            }
            None => Cell::text(self.page.lang.tr("any")),
        };
        let priority = match entry.get("priority") {
            Some(Json::Int(n)) => Cell::Text(n.to_string()),
            _ => Cell::text(field(entry, "priority")),
        };
        [
            Cell::Details {
                fragments,
                tooltip: entry.to_compact(),
            },
            priority,
            interface("iif"),
            addr("src", "srclen"),
            Cell::Text(show(entry, "sport", "-")),
            Cell::Text(show(entry, "action", "-")),
            Cell::text(protocol(field(entry, "ipproto"))),
            interface("oif"),
            addr("dst", "dstlen"),
            Cell::Text(show(entry, "dport", "-")),
            Cell::Text(show(entry, "table", "-")),
        ]
    }
}

fn destination(family: Family, target: &str) -> Option<&str> {
    match target {
        "" | "fe80::/64" | "ff00::/8" => None,
        "default" => Some(family.default()),
        other => Some(other),
    }
}
