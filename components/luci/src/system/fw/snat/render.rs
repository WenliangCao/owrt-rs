//! The installed Bootstrap page. Shared DOM templates contain no session
//! values other than the explicitly projected fields and permitted hints.
use super::super::super::render::{actions, devices, dropdown_end, edit_actions, message_set};
use super::super::summary;
use super::{
    Json, Network, Page, Rows, TABS, TYPES, fw, members, projection, rows_of, text, values, zones,
};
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

fn labels(key: &str) -> (&'static str, &'static str, &'static str, &'static str) {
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

struct Form<'a> {
    p: &'a Page<'a>,
    rows: &'a Rows,
    links: &'a Network,
    hosts: &'a Json,
    disabled: &'static str,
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
    fn zones(&self, out: &mut String) {
        let p = self.p;
        let _ = write!(
            out,
            r#"<li data-value="*"><span class="zonebadge" style="{}"><strong>{}</strong></span></li>"#,
            zone_style("*"),
            p.t("Any zone")
        );
        for (name, row) in zones(self.rows) {
            let style = zone_style(name);
            let name = escape(name);
            let _ = write!(
                out,
                r#"<li data-value="{name}"><span class="zonebadge" style="{style}"><strong>{name}</strong>"#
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
            out.push_str("</span></li>");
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
                    r#"<input type="text" class="cbi-input-text"{}>"#,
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
            if local {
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
            "src" => "",
            "proto" => r#" multiple data-protocol data-display="10""#,
            "monthdays" => r#" multiple optional data-display="15""#,
            "limit" => " optional",
            _ => " multiple optional",
        };
        let _ = write!(
            out,
            r#"<div class="cbi-dropdown"{attrs} tabindex="0"{}><ul tabindex="-1">"#,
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
            "src" => self.zones(out),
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
        let (title, description, hint, widget) = labels(key);
        let p = self.p;
        let disabled = self.disabled;
        let default = match key {
            "target" => "SNAT",
            "proto" => "all",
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
            "src" | "proto" | "limit" | "weekdays" | "monthdays" => self.dropdown(out, key),
            "device" => devices(p, Some(self.links), disabled, out),
            "src_ip" | "dest_ip" | "snat_ip" => self.addresses(out, key == "snat_ip"),
            "utc_time" | "log" => {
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

    fn modal(&self, out: &mut String) {
        let p = self.p;
        let _ = write!(
            out,
            r#"<template id="nat-edit"><h4>{} - </h4><div class="cbi-map"><div class="cbi-section"><ul class="cbi-tabmenu">"#,
            p.t(TITLE)
        );
        for (key, title, _) in TABS {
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
        for (key, title, fields) in TABS {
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
}

pub(super) fn view(
    p: &Page,
    rows: &Rows,
    links: &Network,
    hosts: &Json,
    token: &str,
    write: bool,
) -> String {
    let disabled = if write { "" } else { " disabled" };
    let form = Form {
        p,
        rows,
        links,
        hosts,
        disabled,
    };
    let mut out = format!(
        r#"<div id="view" data-nat data-token="{}" data-before="{}" data-values="{}" data-messages="{}"><div id="cbi-firewall" class="cbi-map"><h2 name="content">{}</h2><div class="cbi-map-descr">{}</div><div id="cbi-firewall-nat" class="cbi-section cbi-tblsection" data-grid="nat"><h3>{}</h3><table class="table cbi-section-table"><thead class="thead cbi-section-thead"><tr class="tr cbi-section-table-titles named">"#,
        escape(token),
        rows.revision(TYPES),
        escape(&projection(rows).to_compact()),
        message_set(p, ISSUES),
        p.t(TITLE),
        p.t(INTRO),
        p.t("NAT Rules")
    );
    for (key, title, widget) in [
        ("name", "Name", "Value"),
        ("_match", "Match", "DummyValue"),
        ("_target", "Action", "ListValue"),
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
    for (id, row) in rows_of(rows) {
        empty = false;
        // LuCI sorts the title and computed cells by their absent UCI keys,
        // not the rendered text. A constant key preserves the rule order.
        let title = escape(
            text(row, "name")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| p.lang.tr("Unnamed NAT")),
        );
        let _ = write!(
            out,
            r#"<tr id="cbi-firewall-{id}" class="tr cbi-section-table-row" data-sid="{id}" data-title="{title}" data-section-id="{id}"><td class="td cbi-value-field cbi-section-table-titles" data-name="name" data-raw="">{title}</td>"#
        );
        for (key, name, summary) in [
            ("_match", "Match", summary::nat_match(p, row)),
            ("_target", "Action", summary::nat_action(p, row)),
        ] {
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
    form.modal(&mut out);
    out.push_str("</div>");
    out
}
