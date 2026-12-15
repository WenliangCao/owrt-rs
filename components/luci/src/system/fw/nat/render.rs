//! The installed Bootstrap page. Shared DOM templates contain no session
//! values other than the explicitly projected fields and permitted hints.
use super::super::super::render::{actions, devices, dropdown_end, edit_actions, message_set};
use super::super::summary;
use super::{Json, Kind, Network, Page, Rows, fw, members, text, values, zones};
use crate::{
    overview::{natural, zone_style},
    page::escape,
};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::net::IpAddr;

const TITLE: &str = "Firewall - NAT Rules";
const INTRO: &str = "NAT rules allow fine grained control over the source IP to use for outbound or forwarded traffic.";
const ISSUES: &[&str] = &[
    "Unnamed NAT",
    "Unnamed forward",
    "valid MAC address",
    "non-empty value",
    r#"Unknown or not installed conntrack helper "%s""#,
    fw::FORWARD_MISMATCH,
    "Potential negation of: %s",
    "valid port or port range (port1-port2)",
    "valid IP address",
    "valid network in address/netmask notation",
    "valid firewall mark",
    "Invalid limit value",
    "valid time (HH:MM:SS)",
    "valid date (YYYY-MM-DD)",
    "Unrecognized protocol",
    fw::MISMATCH,
    fw::REQUIRED,
];

fn labels(kind: Kind, key: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    if kind == Kind::Forward {
        let forward = match key {
            "name" => ("Name", "", "Unnamed forward", "Value"),
            "src" => ("Source zone", "", "", "ZoneSelect"),
            "dest" => ("Destination zone", "", "", "ZoneSelect"),
            "src_dport" => (
                "External port",
                "Match incoming traffic directed at the given destination port or port range on this host",
                "",
                "Value",
            ),
            "dest_ip" => (
                "Internal IP address",
                "Redirect matched incoming traffic to the specified internal host",
                "",
                "Value",
            ),
            "dest_port" => (
                "Internal port",
                "Redirect matched incoming traffic to the given port on the internal host",
                "any",
                "Value",
            ),
            "ipset" => ("Use ipset", "", "", "Value"),
            "src_mac" => (
                "Source MAC address",
                "Only match incoming traffic from these MACs.",
                "-- add MAC --",
                "DynamicList",
            ),
            "src_ip" => (
                "Source IP address",
                "Only match incoming traffic from this IP or range.",
                "",
                "Value",
            ),
            "src_port" => (
                "Source port",
                "Only match incoming traffic originating from the given source port or port range on the client host",
                "any",
                "Value",
            ),
            "src_dip" => (
                "External IP address",
                "Only match incoming traffic directed at the given IP address.",
                "any",
                "Value",
            ),
            "reflection" => ("Enable NAT Loopback", "", "", "FlagValue"),
            "reflection_src" => (
                "Loopback source IP",
                "Specifies whether to use the external or the internal IP address for reflected traffic.",
                "",
                "ListValue",
            ),
            "reflection_zone" => (
                "Reflection zones",
                "Zones from which reflection rules shall be created. If unset, only the destination zone is used.",
                "",
                "ZoneSelect",
            ),
            "helper" => (
                "Match helper",
                "Match traffic using the specified connection tracking helper.",
                "any",
                "Value",
            ),
            "log_limit" => ("Limit log messages", "", "10/minute", "Value"),
            _ => return common(key),
        };
        return forward;
    }
    common(key)
}

fn common(key: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    match key {
        "name" => ("Name", "", "Unnamed NAT", "Value"),
        "family" => ("Restrict to address family", "", "", "ListValue"),
        "proto" => ("Protocol", "", "", "ProtocolSelect"),
        "src" => ("Outbound zone", "", "", "ZoneSelect"),
        "src_ip" => (
            "Source address",
            "Match forwarded traffic from this IP or range.",
            "",
            "Value",
        ),
        "src_port" => (
            "Source port",
            "Match forwarded traffic originating from the given source port or port range.",
            "any",
            "Value",
        ),
        "dest_ip" => (
            "Destination address",
            "Match forwarded traffic directed at the given IP address.",
            "",
            "Value",
        ),
        "dest_port" => (
            "Destination port",
            "Match forwarded traffic directed at the given destination port or port range.",
            "any",
            "Value",
        ),
        "target" => ("Action", "", "", "ListValue"),
        "snat_ip" => (
            "Rewrite IP address",
            "Rewrite matched traffic to the specified source IP address.",
            "",
            "Value",
        ),
        "snat_port" => (
            "Rewrite port",
            "Rewrite matched traffic to the specified source port or port range.",
            "do not rewrite",
            "Value",
        ),
        "device" => (
            "Outbound device",
            "Matches forwarded traffic using the specified outbound network device.",
            "",
            "DeviceSelect",
        ),
        "mark" => (
            "Match mark",
            "Matches a specific firewall mark or a range of different marks.",
            "",
            "Value",
        ),
        "limit" => (
            "Limit matching",
            "Limits traffic matching to the specified rate.",
            "",
            "Value",
        ),
        "limit_burst" => (
            "Limit burst",
            "Maximum initial number of packets to match: this number gets recharged by one every time the limit specified above is not reached, up to this number.",
            "5",
            "Value",
        ),
        "log" => (
            "Enable logging",
            "Log matched packets to syslog.",
            "",
            "FlagValue",
        ),
        "weekdays" => ("Week Days", "", "", "MultiValue"),
        "monthdays" => ("Month Days", "", "", "MultiValue"),
        "start_time" => ("Start Time (hh:mm:ss)", "", "", "Value"),
        "stop_time" => ("Stop Time (hh:mm:ss)", "", "", "Value"),
        "start_date" => ("Start Date (yyyy-mm-dd)", "", "", "Value"),
        "stop_date" => ("Stop Date (yyyy-mm-dd)", "", "", "Value"),
        "utc_time" => ("Time in UTC", "", "", "FlagValue"),
        _ => unreachable!("static NAT field"),
    }
}

pub(super) struct Form<'a> {
    pub(super) kind: Kind,
    pub(super) helpers: &'a Json,
    pub(super) p: &'a Page<'a>,
    pub(super) rows: &'a Rows,
    pub(super) links: &'a Network,
    pub(super) hosts: &'a Json,
    pub(super) disabled: &'static str,
}

fn select(p: &Page, out: &mut String, disabled: &str, items: &[(&str, &str)]) {
    let _ = write!(out, r#"<select class="cbi-input-select"{disabled}>"#);
    for (key, label) in items {
        let _ = write!(out, r#"<option value="{key}">{}</option>"#, p.t(label));
    }
    out.push_str("</select>");
}

fn checkbox(out: &mut String, key: &str, label: &str) {
    let _ = write!(
        out,
        r#"<li data-value="{key}"><form><input type="checkbox" tabindex="-1"></form><label>{label}</label></li>"#
    );
}

impl Form<'_> {
    fn title(&self) -> &'static str {
        match self.kind {
            Kind::Source => TITLE,
            Kind::Forward => "Firewall - Port Forwards",
        }
    }

    fn zones(&self, out: &mut String, key: &str) {
        let p = self.p;
        if key == "dest" {
            let _ = write!(
                out,
                r#"<li data-value=""><span class="zonebadge" style="{}"><em>{}</em></span></li>"#,
                zone_style(""),
                p.t("unspecified")
            );
        } else if self.kind == Kind::Source {
            let _ = write!(
                out,
                r#"<li data-value="*"><span class="zonebadge" style="{}"><strong>{}</strong></span></li>"#,
                zone_style("*"),
                p.t("Any zone")
            );
        }
        let multi = key == "reflection_zone";
        for (name, row) in zones(self.rows) {
            let style = zone_style(name);
            let name = escape(name);
            let _ = write!(out, r#"<li data-value="{name}">"#);
            if multi {
                out.push_str(r#"<form><input type="checkbox" tabindex="-1"></form><label>"#);
            }
            let _ = write!(
                out,
                r#"<span class="zonebadge" style="{style}"><strong>{name}</strong>"#
            );
            let mut empty = true;
            for network in values(row, "network") {
                if let Some((_, dev)) = self.links.interfaces().find(|(k, _)| *k == network) {
                    empty = false;
                    let _ = write!(out, r#"<span class="ifacebadge">{}: "#, escape(network));
                    if dev.is_empty() {
                        let _ = write!(out, "<em>{}</em>", p.t("(empty)"));
                    } else {
                        let (icon, title) = self.links.badge(p, dev, true);
                        let _ = write!(
                            out,
                            r#"<img title="{title}" src="/luci-static/resources/icons/{icon}.svg">"#
                        );
                    }
                    out.push_str("</span>");
                }
            }
            if empty {
                let _ = write!(out, "<em>{}</em>", p.t("(empty)"));
            }
            out.push_str(if multi {
                "</span></label></li>"
            } else {
                "</span></li>"
            });
        }
    }

    fn addresses(&self, out: &mut String, local: bool) {
        let mut hints = Vec::new();
        if local {
            let mut names = self.links.physical_names().collect::<Vec<_>>();
            names.sort_unstable_by(|a, b| natural(a, b));
            for name in names {
                let dev = self.links.device(name);
                for key in ["ipaddrs", "ip6addrs"] {
                    for item in dev.get(key).and_then(Json::as_array).unwrap_or_default() {
                        if let Some(addr) =
                            text(item, "address").and_then(|v| v.parse::<IpAddr>().ok())
                        {
                            hints.push((addr, name));
                        }
                    }
                }
            }
            if hints.is_empty() {
                let _ = write!(
                    out,
                    r#"<div><input type="text" class="cbi-input-text" placeholder="{}"{}></div>"#,
                    self.p.t(if self.kind == Kind::Forward {
                        "any"
                    } else {
                        ""
                    }),
                    self.disabled
                );
                return;
            }
        } else {
            let mut named = BTreeMap::new();
            for (mac, host) in members(self.hosts) {
                let label = text(host, "name").filter(|s| !s.is_empty()).unwrap_or(mac);
                for (key, alias) in [("ipaddrs", "ipv4"), ("ip6addrs", "ipv6")] {
                    for address in values(host, if host.get(key).is_some() { key } else { alias }) {
                        if let Ok(ip) = address.parse::<IpAddr>() {
                            named.insert(ip, label);
                        }
                    }
                }
            }
            hints.extend(named);
        }
        let _ = write!(
            out,
            r#"<div class="cbi-dropdown" optional tabindex="0"{}><ul tabindex="-1"><li placeholder>{}</li>"#,
            self.disabled,
            if local && self.kind == Kind::Source {
                String::new()
            } else {
                self.p.t("any")
            }
        );
        for (ip, label) in hints {
            let family = if local {
                ""
            } else if ip.is_ipv4() {
                r#" data-family="ipv4""#
            } else {
                r#" data-family="ipv6""#
            };
            let _ = write!(
                out,
                r#"<li data-value="{ip}"{family}>{ip} (<strong>{}</strong>)</li>"#,
                escape(label)
            );
        }
        self.custom(out, false);
        dropdown_end(out, "");
    }

    fn custom(&self, out: &mut String, multi: bool) {
        let (before, after) = if multi {
            (
                r#"<form><input type="checkbox" tabindex="-1"></form><label>"#,
                "</label>",
            )
        } else {
            ("", "")
        };
        let _ = write!(
            out,
            r#"<li data-value="-" unselectable>{before}<input type="text" class="create-item-input" placeholder="{}" inputmode="text" enterkeyhint="done"{}>{after}</li>"#,
            self.p.t("-- custom --"),
            self.disabled
        );
    }

    fn dropdown(&self, out: &mut String, key: &str) {
        let p = self.p;
        let attrs = match key {
            "src" if self.kind == Kind::Forward => " data-bounded",
            "src" => "",
            "dest" => " optional data-bounded",
            "proto" => r#" multiple data-protocol data-display="10""#,
            "monthdays" => r#" multiple optional data-display="15""#,
            "limit" | "helper" | "ipset" => " optional",
            _ => " multiple optional",
        };
        let empty = if key == "reflection_zone" {
            format!(r#" data-empty="{}""#, p.t("unspecified"))
        } else {
            String::new()
        };
        let _ = write!(
            out,
            r#"<div class="cbi-dropdown"{attrs}{empty} tabindex="0"{}><ul tabindex="-1">"#,
            self.disabled
        );
        match key {
            "weekdays" => {
                for (id, name) in super::WEEK.into_iter().zip([
                    "Sunday",
                    "Monday",
                    "Tuesday",
                    "Wednesday",
                    "Thursday",
                    "Friday",
                    "Saturday",
                ]) {
                    checkbox(out, id, &p.t(name));
                }
            }
            "monthdays" => {
                for i in 1..=31 {
                    let day = i.to_string();
                    checkbox(out, &day, &day);
                }
            }
            "proto" => {
                checkbox(out, "all", &p.t("Any"));
                for (id, label) in [("tcp", "TCP"), ("udp", "UDP"), ("icmp", "ICMP")] {
                    checkbox(out, id, label);
                }
                self.custom(out, true);
            }
            "src" | "dest" | "reflection_zone" => self.zones(out, key),
            "helper" => {
                let _ = write!(out, "<li placeholder>{}</li>", p.t("any"));
                for row in self
                    .helpers
                    .get("result")
                    .and_then(Json::as_array)
                    .unwrap_or_default()
                {
                    let Some(name) = text(row, "name") else {
                        continue;
                    };
                    let _ = write!(
                        out,
                        r#"<li data-value="{}" data-helper>{} ({})</li>"#,
                        escape(name),
                        escape(text(row, "description").unwrap_or(name)),
                        escape(&name.to_ascii_uppercase())
                    );
                }
                self.custom(out, false);
            }
            "ipset" => {
                let _ = write!(out, "<li placeholder><em>{}</em></li>", p.t("unspecified"));
                for (_, row) in self
                    .rows
                    .iter()
                    .filter(|(_, r)| text(r, ".type") == Some("ipset"))
                {
                    let Some(name) = text(row, "name").map(escape) else {
                        continue;
                    };
                    let _ = write!(out, r#"<li data-value="{name}">{name}"#);
                    if let Some(comment) = text(row, "comment").filter(|c| !c.is_empty()) {
                        let _ = write!(out, " ({})", escape(comment));
                    }
                    out.push_str("</li>");
                }
                self.custom(out, false);
            }
            "limit" => {
                let _ = write!(out, "<li placeholder>{}</li>", p.t("unlimited"));
                for id in ["10/second", "60/minute", "3/hour", "500/day"] {
                    let _ = write!(out, r#"<li data-value="{id}">{id}</li>"#);
                }
                self.custom(out, false);
            }
            _ => unreachable!(),
        }
        dropdown_end(out, "");
    }

    fn field(&self, out: &mut String, key: &str) {
        let (title, description, hint, widget) = labels(self.kind, key);
        let p = self.p;
        let disabled = self.disabled;
        let default = match key {
            "target" => "SNAT",
            "proto" => self.kind.default_proto(),
            "reflection" => "1",
            "reflection_src" => "internal",
            "src" if self.kind == Kind::Forward => "wan",
            "dest" => "lan",
            "src" if zones(self.rows).iter().any(|(name, _)| *name == "lan") => "lan",
            "src" => "*",
            _ => "",
        };
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-default="{default}" data-name="{key}" data-widget="CBI.{widget}"><label class="cbi-value-title">{}</label><div class="cbi-value-field">"#,
            p.t(title)
        );
        match key {
            "family" => select(
                p,
                out,
                disabled,
                &[
                    ("", "automatic"),
                    ("any", "IPv4 and IPv6"),
                    ("ipv4", "IPv4 only"),
                    ("ipv6", "IPv6 only"),
                ],
            ),
            "target" => select(
                p,
                out,
                disabled,
                &[
                    ("SNAT", "SNAT - Rewrite to specific source IP or port"),
                    (
                        "MASQUERADE",
                        "MASQUERADE - Automatically rewrite to outbound interface IP",
                    ),
                    ("ACCEPT", "ACCEPT - Disable address rewriting"),
                ],
            ),
            "src" | "dest" | "reflection_zone" | "proto" | "limit" | "weekdays" | "monthdays" => {
                self.dropdown(out, key)
            }
            "ipset"
                if self.rows.iter().any(|(_, row)| {
                    text(row, ".type") == Some("ipset") && text(row, "name").is_some()
                }) =>
            {
                self.dropdown(out, key)
            }
            "helper"
                if self
                    .helpers
                    .get("result")
                    .and_then(Json::as_array)
                    .is_some_and(|v| !v.is_empty()) =>
            {
                self.dropdown(out, key)
            }
            "src_mac" => self.macs(out),
            "reflection_src" => select(
                p,
                out,
                disabled,
                &[
                    ("internal", "Use internal IP address"),
                    ("external", "Use external IP address"),
                ],
            ),
            "device" => devices(p, Some(self.links), disabled, out),
            "src_ip" | "dest_ip" | "snat_ip" | "src_dip" => {
                self.addresses(out, matches!(key, "snat_ip" | "src_dip"))
            }
            "utc_time" | "log" | "reflection" => {
                let _ = write!(
                    out,
                    r#"<div class="cbi-checkbox"><input type="checkbox" value="1"{disabled}><label></label></div>"#
                );
            }
            _ => {
                let _ = write!(
                    out,
                    r#"<div><input type="text" class="cbi-input-text" placeholder="{}"{disabled}></div>"#,
                    p.t(hint)
                );
            }
        }
        if !description.is_empty() {
            let _ = write!(
                out,
                r#"<div class="cbi-value-description">{}</div>"#,
                p.t(description)
            );
        }
        out.push_str("</div></div>");
    }

    fn macs(&self, out: &mut String) {
        let hints = members(self.hosts);
        let disabled = self.disabled;
        let _ = write!(
            out,
            r#"<div class="cbi-dynlist"{disabled}><div class="add-item control-group">"#
        );
        if hints.is_empty() {
            let _ = write!(
                out,
                r#"<input type="text" class="cbi-input-text" placeholder="{}"{disabled}><div class="btn cbi-button cbi-button-add">+</div>"#,
                self.p.t("-- add MAC --")
            );
        } else {
            let _ = write!(
                out,
                r#"<div class="cbi-dropdown" optional tabindex="0"{disabled}><ul tabindex="-1"><li placeholder selected display="0">{}</li>"#,
                self.p.t("-- add MAC --")
            );
            let mut list = hints.iter().collect::<Vec<_>>();
            list.sort_unstable_by_key(|(mac, _)| mac);
            for (mac, host) in list {
                let desc = text(host, "name")
                    .or_else(|| {
                        ["ipaddrs", "ipv4", "ip6addrs", "ipv6"]
                            .iter()
                            .find_map(|k| values(host, k).first().copied())
                    })
                    .unwrap_or("?");
                let mac = escape(mac);
                let _ = write!(
                    out,
                    r#"<li data-value="{mac}">{mac} (<strong>{}</strong>)</li>"#,
                    escape(desc)
                );
            }
            self.custom(out, false);
            dropdown_end(out, "");
        }
        out.push_str("</div></div>");
    }

    fn modal(&self, out: &mut String) {
        let p = self.p;
        let _ = write!(
            out,
            r#"<template id="{}-edit"><h4>{} - </h4><div class="cbi-map"><div class="cbi-section"><ul class="cbi-tabmenu">"#,
            self.kind.section(),
            p.t(self.title())
        );
        for (key, title, _) in self.kind.tabs().iter().copied() {
            let class = if key == "general" {
                "cbi-tab"
            } else {
                "cbi-tab-disabled"
            };
            let _ = write!(
                out,
                r##"<li class="{class}" data-tab="{key}"><a href="#">{}</a></li>"##,
                p.t(title)
            );
        }
        out.push_str(r#"</ul><div class="cbi-section-node cbi-section-node-tabbed" data-initialized="true">"#);
        for (key, title, fields) in self.kind.tabs().iter().copied() {
            let active = if key == "general" { "true" } else { "false" };
            let _ = write!(
                out,
                r#"<div data-tab="{key}" data-tab-title="{}" data-tab-active="{active}">"#,
                p.t(title)
            );
            for field in fields {
                self.field(out, field);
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
    pub(super) fn view(&self, token: &str) -> String {
        let (p, rows, disabled, kind) = (self.p, self.rows, self.disabled, self.kind);
        let (heading, description, unnamed, action) = match kind {
            Kind::Source => ("NAT Rules", INTRO, "Unnamed NAT", "_target"),
            Kind::Forward => (
                "Port Forwards",
                "Port forwarding allows remote computers on the Internet to connect to a specific computer or service within the private LAN.",
                "Unnamed forward",
                "_dest",
            ),
        };
        let section = kind.section();
        let mut out = format!(
            r#"<div id="view" data-nat data-token="{}" data-before="{}" data-values="{}" data-messages="{}"><div id="cbi-firewall" class="cbi-map"><h2 name="content">{}</h2><div class="cbi-map-descr">{}</div><div id="cbi-firewall-{section}" class="cbi-section cbi-tblsection" data-grid="{section}"><h3>{}</h3><table class="table cbi-section-table"><thead class="thead cbi-section-thead"><tr class="tr cbi-section-table-titles named">"#,
            escape(token),
            kind.revision(rows),
            escape(&kind.projection(rows).to_compact()),
            message_set(p, ISSUES),
            p.t(self.title()),
            p.t(description),
            p.t(heading)
        );
        for (key, title, widget) in [
            ("name", "Name", "Value"),
            ("_match", "Match", "DummyValue"),
            (action, "Action", "ListValue"),
            ("enabled", "Enable", "FlagValue"),
        ] {
            let _ = write!(
                out,
                r#"<th class="th cbi-section-table-cell" data-name="{key}" data-widget="CBI.{widget}" data-sortable-row>{}</th>"#,
                p.t(title)
            );
        }
        out.push_str(r#"<th class="th cbi-section-table-cell cbi-section-actions"></th></tr></thead><tbody class="tbody cbi-section-tbody">"#);
        let mut empty = true;
        for (id, row) in kind.rows_of(rows) {
            empty = false;
            // LuCI sorts the title and computed cells by their absent UCI keys,
            // not the rendered text. A constant key preserves the rule order.
            let title = escape(
                text(row, "name")
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| p.lang.tr(unnamed)),
            );
            let _ = write!(
                out,
                r#"<tr id="cbi-firewall-{id}" class="tr cbi-section-table-row" data-sid="{id}" data-title="{title}" data-section-id="{id}"><td class="td cbi-value-field cbi-section-table-titles" data-name="name" data-raw="">{title}</td>"#
            );
            let description = summary::matches(p, row, kind, self.helpers, self.hosts);
            let target = match kind {
                Kind::Source => summary::nat_action(p, row),
                Kind::Forward => summary::forward_action(p, row),
            };
            for (key, name, summary) in
                [("_match", "Match", description), (action, "Action", target)]
            {
                let _ = write!(
                    out,
                    r#"<td class="td cbi-value-field" data-name="{key}" data-raw="" data-title="{}" data-widget="CBI.DummyValue">{summary}</td>"#,
                    p.t(name)
                );
            }
            let on = matches!(text(row, "enabled"), None | Some("1"));
            let checked = if on { " checked" } else { "" };
            let _ = write!(
                out,
                r#"<td class="td cbi-value-field" data-name="enabled" data-widget="CBI.FlagValue" data-title="{}" data-raw="{}"><div><div class="cbi-checkbox"><input type="checkbox" value="1" id="enabled-{id}"{checked}{disabled}><label for="enabled-{id}"></label></div></div></td>"#,
                p.t("Enable"),
                u8::from(on)
            );
            edit_actions(p, disabled, &mut out, true);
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
            r#"</tbody></table><div class="cbi-section-create cbi-tblsection-create"><button class="cbi-button cbi-button-add" title="{add}"{disabled}>{add}</button></div></div></div>"#
        );
        actions(p, disabled, &mut out);
        self.modal(&mut out);
        out.push_str("</div>");
        out
    }
}
