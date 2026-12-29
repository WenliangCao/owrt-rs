//! Bootstrap strings and widget data from luci-mod-network's Routing view.
//! No UCI file, RPC object or browser-supplied HTML is embedded here.
use super::super::render::{
    badge, description, dropdown_end, edit_actions, item, message_set, network, ordered_actions,
};
use super::{Bindings, Config, Json, Kind, Page, TABLES, target, text};
use crate::page::escape;
use std::fmt::Write as _;

const INTRO: [&str; 3] = [
    "Routing defines over which interface and gateway a certain host or network can be reached.",
    "Routes go in routing tables and define the specific path to reach destinations.",
    "Rules determine which routing table to use, based on conditions like source address or interface.",
];
const ISSUES: &[&str] = &[
    "non-empty value",
    "valid string",
    "valid IPv4 CIDR",
    "valid IPv6 CIDR",
    "valid IPv6 address",
    "valid IPv4 address",
    "valid IPv6 address or prefix",
    "valid IPv4 address or network",
    "value between %f and %f",
    "valid port or port range (port1-port2)",
    "valid IPv6 prefix value (0-128)",
    "valid IPv4 prefix value (0-32)",
];
const ALIAS: &str = "A numeric table index, or symbol alias declared in %s. Special aliases local (255), main (254) and default (253) are also valid";
const PROTOCOLS: &[(u8, &str)] = &[
    (0, "HOPOPT"),
    (1, "ICMP"),
    (2, "IGMP"),
    (3, "GGP"),
    (4, "IP-ENCAP"),
    (5, "ST"),
    (6, "TCP"),
    (8, "EGP"),
    (9, "IGP"),
    (12, "PUP"),
    (17, "UDP"),
    (20, "HMP"),
    (22, "XNS-IDP"),
    (27, "RDP"),
    (29, "ISO-TP4"),
    (33, "DCCP"),
    (36, "XTP"),
    (37, "DDP"),
    (38, "IDPR-CMTP"),
    (41, "IPv6"),
    (43, "IPv6-Route"),
    (44, "IPv6-Frag"),
    (45, "IDRP"),
    (46, "RSVP"),
    (47, "GRE"),
    (50, "IPSEC-ESP"),
    (51, "IPSEC-AH"),
    (57, "SKIP"),
    (58, "IPv6-ICMP"),
    (59, "IPv6-NoNxt"),
    (60, "IPv6-Opts"),
    (73, "CPHB"),
    (81, "VMTP"),
    (88, "EIGRP"),
    (89, "OSPFIGP"),
    (93, "AX.25"),
    (94, "IPIP"),
    (97, "ETHERIP"),
    (98, "ENCAP"),
    (103, "PIM"),
    (108, "IPCOMP"),
    (112, "VRRP"),
    (115, "L2TP"),
    (124, "ISIS"),
    (132, "SCTP"),
    (133, "FC"),
    (135, "Mobility-Header"),
    (136, "UDPLite"),
    (137, "MPLS-in-IP"),
    (138, "MANET"),
    (139, "HIP"),
    (140, "Shim6"),
    (141, "WESP"),
    (142, "ROHC"),
];

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Self::Route => "Static IPv4 Routes",
            Self::Route6 => "Static IPv6 Routes",
            Self::Rule => "IPv4 Rules",
            Self::Rule6 => "IPv6 Rules",
        }
    }
    fn columns(self) -> &'static [&'static str] {
        if self.route() {
            &[
                "interface",
                "target",
                "gateway",
                "metric",
                "table",
                "disabled",
            ]
        } else {
            &[
                "priority", "in", "src", "ipproto", "out", "dest", "lookup", "disabled",
            ]
        }
    }
}

fn copy(key: &str) -> (&'static str, &'static [&'static str]) {
    match key {
        "interface" => (
            "Interface",
            &[
                "Specifies the logical interface name of the parent (or master) interface this route belongs to",
            ],
        ),
        "type" => ("Route type", &["Specifies the route type to be created"]),
        "target" => ("Target", &["Network address"]),
        "gateway" => (
            "Gateway",
            &[
                "Specifies the network gateway. If omitted, the gateway from the parent interface is taken if any, otherwise creates a link scope route. If set to 0.0.0.0 no gateway will be specified for the route",
            ],
        ),
        "metric" => (
            "Metric",
            &["Ordinal: routes with the lowest metric match first"],
        ),
        "mtu" => ("MTU", &["Packets exceeding this value may be fragmented"]),
        "table" => (
            "Table",
            &[
                "Routing table into which to insert this rule.",
                ALIAS,
                "Only interfaces using this table (via override) will use this route.",
            ],
        ),
        "source" => (
            "Source",
            &[
                "Specifies the preferred source address when sending to destinations covered by the target",
                "This is only used if no default route matches the destination gateway",
            ],
        ),
        "onlink" => (
            "On-link",
            &[
                "When enabled, gateway is on-link even if the gateway does not match any interface prefix",
            ],
        ),
        "disabled" => ("Disable", &[]),
        "priority" => (
            "Priority",
            &["Execution order of this IP rule: lower numbers go first"],
        ),
        "action" => ("Rule type", &["Specifies the rule target routing action"]),
        "in" => ("Incoming interface", &["Match traffic from this interface"]),
        "src" => (
            "Source",
            &["Match traffic from this source subnet (CIDR notation)"],
        ),
        "ipproto" => ("IP Protocol", &["Match traffic IP protocol type"]),
        "out" => (
            "Outgoing interface",
            &["Match traffic destined to this interface"],
        ),
        "dest" => (
            "Destination",
            &["Match traffic destined to this subnet (CIDR notation)"],
        ),
        "lookup" => (
            "Table",
            &[
                "Routing table to use for traffic matching this rule.",
                ALIAS,
                "Matched traffic re-targets to an interface using this table.",
            ],
        ),
        "goto" => (
            "Jump to rule",
            &["Jumps to another rule specified by its priority value"],
        ),
        "mark" => (
            "Firewall mark",
            &[
                "Specifies the fwmark and optionally its mask to match, e.g. 0xFF to match mark 255 or 0x0/0x1 to match any even mark value",
            ],
        ),
        "sport" => (
            "Source port",
            &["Match traffic from this source port (range)"],
        ),
        "dport" => (
            "Destination port",
            &["Match traffic from this destination port (range)"],
        ),
        "tos" => (
            "Type of service",
            &["Specifies the TOS value to match in IP headers"],
        ),
        "uidrange" => (
            "User identifier",
            &[
                "Specifies an individual UID or range of UIDs to match, e.g. 1000 to match corresponding UID or 1000-1005 to inclusively match all UIDs within the corresponding range",
            ],
        ),
        "suppress_prefixlength" => (
            "Prefix suppressor",
            &[
                "Reject routing decisions that have a prefix length less than or equal to the specified value",
                "Prevents overly broad routes being considered. Setting 16 would consider /17, /24, /28 or more specific routes yet ignore /16, /8, /0 (default) routes",
            ],
        ),
        "invert" => (
            "Invert match",
            &["If set, the meaning of the match options is inverted"],
        ),
        _ => ("", &[]),
    }
}

fn widget(key: &str) -> &'static str {
    match key {
        "interface" | "in" | "out" => "NetworkSelect",
        "onlink" | "invert" | "disabled" => "FlagValue",
        "type" | "action" => "ListValue",
        _ => "Value",
    }
}
fn hint(key: &str, v6: bool) -> &'static str {
    match key {
        "target" | "src" | "dest" => {
            if v6 {
                "::/0"
            } else {
                "0.0.0.0/0"
            }
        }
        "gateway" => {
            if v6 {
                "fe80::1"
            } else {
                "192.168.0.1"
            }
        }
        "metric" => "0",
        "mtu" => "1500",
        "priority" => "30000",
        "goto" => "80000",
        "mark" => "0x1/0xf",
        "sport" | "dport" => "0-65535",
        "tos" => "10",
        "uidrange" => "1000-1005",
        "suppress_prefixlength" => {
            if v6 {
                "64"
            } else {
                "24"
            }
        }
        _ => "",
    }
}

pub(super) fn aliases(data: &str) -> impl Iterator<Item = (&str, u32)> {
    data.lines().filter_map(|line| {
        let mut parts = line.split_whitespace();
        let number = parts.next()?;
        let name = parts.next()?;
        if parts.next().is_some() || !number.bytes().all(|n| n.is_ascii_digit()) {
            return None;
        }
        let id = number.parse::<u32>().ok()?;
        (id > 0).then_some((name, id))
    })
}

struct View<'a> {
    p: &'a Page<'a>,
    nets: &'a Bindings,
    disabled: &'static str,
    tables: &'a str,
}

impl View<'_> {
    fn select(&self, out: &mut String, key: &str, v6: bool) {
        let p = self.p;
        let _ = write!(
            out,
            r#"<div class="cbi-dropdown" optional tabindex="0"{}><ul tabindex="-1"><li placeholder><em>{}</em></li>"#,
            self.disabled,
            p.t("unspecified")
        );
        let mut option = |value: &str, label: &str| item(out, value, "", &escape(label));
        match key {
            "ipproto" => {
                for (n, label) in PROTOCOLS {
                    option(&n.to_string(), label)
                }
            }
            "source" => {
                for addr in self.addresses(v6) {
                    option(addr, addr)
                }
            }
            _ => {
                for (name, id) in aliases(self.tables) {
                    option(name, &format!("{name} ({id})"))
                }
            }
        }
        let _ = write!(
            out,
            r#"<li data-value="-" unselectable><input type="text" class="create-item-input" placeholder="{}" inputmode="text" enterkeyhint="done"{}></li>"#,
            p.t("-- custom --"),
            self.disabled
        );
        dropdown_end(out, "");
    }

    fn addresses(&self, v6: bool) -> impl Iterator<Item = &str> {
        let links = &self.nets.links;
        let key = if v6 { "ip6addrs" } else { "ipaddrs" };
        links
            .physical_names()
            .filter_map(move |name| links.device(name).get(key)?.as_array())
            .flatten()
            .filter_map(|ip| text(ip, "address"))
    }

    fn field(&self, out: &mut String, kind: Kind, key: &str) {
        let p = self.p;
        let (title, help) = copy(key);
        let disabled = self.disabled;
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-name="{key}" data-widget="CBI.{}"><label class="cbi-value-title">{}</label><div class="cbi-value-field">"#,
            widget(key),
            p.t(title)
        );
        match key {
            "in" | "out" | "interface" => network(p, disabled, Some(self.nets), out, key, ""),
            "onlink" | "invert" => {
                let _ = write!(
                    out,
                    r#"<div class="cbi-checkbox"><input type="checkbox" value="1"{disabled}><label></label></div>"#
                );
            }
            "action" | "type" => {
                let _ = write!(
                    out,
                    r#"<div><select class="cbi-input-select"{disabled}><option value="">unicast</option>"#
                );
                for name in kind.actions() {
                    let _ = write!(out, r#"<option value="{name}">{name}</option>"#);
                }
                out.push_str("</select></div>");
            }
            "lookup" | "table" if aliases(self.tables).next().is_some() => {
                self.select(out, key, kind.v6())
            }
            "ipproto" => self.select(out, key, kind.v6()),
            "source" if self.addresses(kind.v6()).next().is_some() => {
                self.select(out, key, kind.v6())
            }
            _ => {
                let _ = write!(
                    out,
                    r#"<div><input type="text" class="cbi-input-text" placeholder="{}"{disabled}></div>"#,
                    hint(key, kind.v6())
                );
            }
        }
        if !help.is_empty() {
            let desc = help
                .iter()
                .map(|s| description(p.lang.tr(s)).replace("%s", &format!("<code>{TABLES}</code>")))
                .collect::<Vec<_>>()
                .join("<br>");
            let _ = write!(out, r#"<div class="cbi-value-description">{desc}</div>"#);
        }
        out.push_str("</div></div>");
    }

    fn modal(&self, out: &mut String, kind: Kind) {
        let p = self.p;
        let _ = write!(
            out,
            r##"<template id="{}-edit"><h4>{}</h4><div class="cbi-map"><div class="cbi-section"><ul class="cbi-tabmenu"><li class="cbi-tab" data-tab="general"><a href="#">{}</a></li><li class="cbi-tab-disabled" data-tab="advanced"><a href="#">{}</a></li></ul><div class="cbi-section-node cbi-section-node-tabbed" data-initialized="true">"##,
            kind.name(),
            p.t("Routing"),
            p.t("General Settings"),
            p.t("Advanced Settings")
        );
        for (name, fields) in [("general", kind.general()), ("advanced", kind.advanced())] {
            let _ = write!(
                out,
                r#"<div data-tab="{name}" data-tab-title="{}" data-tab-active="{}">"#,
                p.t(if name == "general" {
                    "General Settings"
                } else {
                    "Advanced Settings"
                }),
                name == "general"
            );
            for k in fields {
                self.field(out, kind, k)
            }
            out.push_str("</div>");
        }
        let _ = write!(
            out,
            r#"</div></div></div><div class="button-row"><button class="btn cbi-button">{}</button> <button class="btn cbi-button cbi-button-positive important"{}>{}</button></div></template>"#,
            p.t("Dismiss"),
            self.disabled,
            p.t("Save")
        );
    }

    fn cell(&self, out: &mut String, kind: Kind, id: &str, key: &str, row: &Json) {
        let p = self.p;
        let raw = text(row, key).unwrap_or_default();
        let (title, help) = copy(key);
        let desc = help
            .iter()
            .map(|s| p.t(s).replace("%s", TABLES))
            .collect::<Vec<_>>()
            .join("\n");
        let class = if key == "disabled" {
            "FlagValue"
        } else {
            "DummyValue"
        };
        let sort = row.get(key).and_then(Json::as_str).unwrap_or("null");
        let _ = write!(
            out,
            r#"<td class="td cbi-value-field" data-title="{}" data-description="{desc}" data-name="{key}" data-widget="CBI.{class}" data-raw="{}">"#,
            p.t(title),
            escape(sort)
        );
        if key == "disabled" {
            let checked = if raw == "1" { " checked" } else { "" };
            let _ = write!(
                out,
                r#"<div><div class="cbi-checkbox"><input type="checkbox" value="1" id="disable-{id}"{checked}{}><label for="disable-{id}"></label></div></div>"#,
                self.disabled
            );
        } else if raw.is_empty() {
            let fallback = match key {
                "interface" | "in" | "out" => "unspecified",
                "table" | "metric" | "priority" => "auto",
                "src" | "dest" => "any",
                _ => "none",
            };
            let _ = write!(out, "<em>{}</em>", p.t(fallback));
        } else if matches!(key, "interface" | "in" | "out") {
            let dev = self
                .nets
                .bindings()
                .find(|(n, _)| *n == raw)
                .map_or("", |(_, dev)| dev);
            out.push_str(&badge(p, Some(self.nets), raw, dev));
        } else if key == "target" {
            out.push_str(&escape(&target(row, kind.v6())));
        } else {
            out.push_str(&escape(raw));
        }
        out.push_str("</td>");
    }

    fn grid(&self, out: &mut String, cfg: &Config, kind: Kind) {
        let p = self.p;
        let name = kind.name();
        let title = p.t(kind.title());
        let _ = write!(
            out,
            r#"<div id="cbi-network-{name}" class="cbi-section cbi-tblsection" data-grid="{name}" data-tab="{name}" data-tab-title="{title}"><h3>{title}</h3><table class="table cbi-section-table"><thead class="thead cbi-section-thead"><tr class="tr cbi-section-table-titles anonymous">"#
        );
        for k in kind.columns() {
            let _ = write!(
                out,
                r#"<th class="th cbi-section-table-cell" data-widget="CBI.{}" data-name="{k}" data-sortable-row>{}</th>"#,
                widget(k),
                p.t(copy(k).0)
            );
        }
        out.push_str(r#"<th class="th cbi-section-table-cell cbi-section-actions"></th></tr></thead><tbody class="tbody cbi-section-tbody">"#);
        let mut empty = true;
        for (id, _, row) in cfg.entries().filter(|(_, k, _)| *k == kind) {
            empty = false;
            let _ = write!(
                out,
                r#"<tr id="cbi-network-{id}" class="tr cbi-section-table-row" data-sid="{id}" data-section-id="{id}">"#
            );
            for key in kind.columns() {
                self.cell(out, kind, id, key, row);
            }
            edit_actions(p, self.disabled, out, true);
        }
        if empty {
            let _ = write!(
                out,
                r#"<tr class="tr cbi-section-table-row placeholder"><td class="td"><em>{}</em></td></tr>"#,
                p.t("This section contains no values yet")
            );
        }
        let add = p.t("Add");
        let _ = write!(
            out,
            r#"</tbody></table><div class="cbi-section-create cbi-tblsection-create"><button class="cbi-button cbi-button-add" title="{add}"{}>{add}</button></div></div>"#,
            self.disabled
        );
    }
}

pub(super) fn view(
    p: &Page,
    cfg: &Config,
    nets: &Bindings,
    tables: &str,
    token: &str,
    write: bool,
) -> String {
    let disabled = if write { "" } else { " disabled" };
    let v = View {
        p,
        nets,
        tables,
        disabled,
    };
    let mut out = format!(
        r#"<div id="view" data-routes data-token="{}" data-before="{}" data-values="{}" data-messages="{}"><div id="cbi-network" class="cbi-map"><h2 name="content">{}</h2><div class="cbi-map-descr">{}</div><ul class="cbi-tabmenu">"#,
        escape(token),
        cfg.revision,
        escape(&cfg.values().to_compact()),
        message_set(p, ISSUES),
        p.t("Routing"),
        INTRO.map(|s| p.t(s)).join("<br>")
    );
    for k in Kind::ALL {
        let _ = write!(
            out,
            r##"<li data-tab="{}"><a href="#">{}</a></li>"##,
            k.name(),
            p.t(k.title())
        );
    }
    out.push_str(r#"</ul><div class="cbi-map-tabbed" data-initialized="true">"#);
    for k in Kind::ALL {
        v.grid(&mut out, cfg, k)
    }
    out.push_str("</div></div>");
    ordered_actions(p, disabled, &mut out);
    for k in Kind::ALL {
        v.modal(&mut out, k)
    }
    out.push_str("</div>");
    out
}

#[test]
fn table_indices_are_positive_decimal_pairs() {
    assert_eq!(
        aliases("0 off\n10 duplicate words\n  37 custom  \n128\tprelocal\n+1 plus\n#bad\n")
            .collect::<Vec<_>>(),
        [("custom", 37), ("prelocal", 128)]
    );
}
