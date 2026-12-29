//! Only the fields consumed by the zone editor are projected into the
//! page. Runtime device labels are not part of the UCI write model.
use super::super::super::render::{
    badge, description, dropdown_end, edit_actions, message_set, ordered_actions,
};
use super::{Flow, Json, Page, Rows, Snapshot, Verdict, enabled, text, typed, values};
use crate::{
    overview::{Network, natural, zone_style},
    page::escape,
};
use std::fmt::Write as _;

const TITLE: &str = "Firewall - Zone Settings";
const ISSUES: &[&str] = &[
    "this new zone",
    "non-empty value",
    "valid fw4 zone name UCI identifier",
    "valid UCI identifier",
    "valid IPv4 or IPv6 CIDR",
    "Potential negation of: %s",
    "One of the following: %s",
    "valid network in address/netmask notation",
];

fn image(out: &mut String, icon: &str, title: &str) {
    let _ = write!(
        out,
        r#"<img title="{title}" src="/luci-static/resources/icons/{icon}.svg">"#
    );
}

fn interface_badges(p: &Page, links: &Network, row: &Json, out: &mut String) -> bool {
    let mut found = false;
    for network in values(row, "network") {
        let Some((_, dev)) = links.interfaces().find(|(k, _)| *k == network) else {
            continue;
        };
        found = true;
        let status = if links.interface_up(network) {
            " ifacebadge-active"
        } else {
            ""
        };
        let _ = write!(
            out,
            r#"<span class="ifacebadge{status}">{}: "#,
            escape(network)
        );
        if dev.is_empty() {
            let _ = write!(out, "<em>{}</em>", p.t("(empty)"));
        } else {
            let (icon, title) = links.badge(p, dev, true);
            image(out, &icon, &title);
        }
        out.push_str("</span>");
    }
    found
}

pub(in crate::system::fw) fn options(
    p: &Page,
    rows: &Rows,
    links: &Network,
    out: &mut String,
    multi: bool,
) {
    for (name, row) in super::choices(rows) {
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
        if !interface_badges(p, links, row, out) {
            let _ = write!(out, "<em>{}</em>", p.t("(empty)"));
        }
        out.push_str(if multi {
            "</span></label></li>"
        } else {
            "</span></li>"
        });
    }
}

fn zone(p: &Page, state: &Snapshot, row: &Json, out: &mut String) {
    let name = text(row, "name").unwrap_or_default();
    let _ = write!(
        out,
        r#"<label class="zonebadge cbi-tooltip-container" style="{}"><strong>{}</strong><div class="cbi-tooltip">"#,
        zone_style(name),
        escape(name)
    );
    let links = &state.bindings.links;
    let mut found = interface_badges(p, links, row, out);
    for dev in values(row, "device") {
        out.push_str(r#"<span class="ifacebadge">"#);
        if matches!(links.device(dev), Json::Null) {
            image(out, "ethernet_disabled", &p.t("Absent Interface"));
        } else {
            let (icon, title) = links.badge(p, dev, true);
            image(out, &icon, &title);
        }
        let _ = write!(out, "{}</span>", escape(dev));
        found = true;
    }
    let subnets = values(row, "subnet").join("; ");
    if !subnets.is_empty() {
        let _ = write!(
            out,
            r#"<span class="ifacebadge">{{ {} }}</span>"#,
            escape(&subnets)
        );
    } else if !found {
        let _ = write!(
            out,
            r#"<span class="ifacebadge"><em>{}</em></span>"#,
            p.t("(empty)")
        );
    }
    out.push_str("</div></label>");
}

fn forwards(p: &Page, state: &Snapshot, row: &Json, out: &mut String) {
    out.push_str(r#"<div class="zone-forwards"><div class="zone-src">"#);
    zone(p, state, row, out);
    out.push_str(r#"</div><span>⇒</span><div class="zone-dest">"#);
    let mut suffix = "";
    for name in state.partners(row, true) {
        if let Some((_, other)) =
            typed(state.rows, "zone").find(|(_, r)| text(r, "name") == Some(name))
        {
            zone(p, state, other, out);
            // Upstream intentionally uses a literal, even when translated.
            suffix = " all others";
        }
    }
    let fallback = Verdict::configured(state.defaults(), "forward").name();
    let _ = write!(
        out,
        r#"<label class="zonebadge zonebadge-empty"><strong>{fallback}{suffix}</strong></label></div></div>"#
    );
}

fn field_info(key: &str) -> (&'static str, &'static str, &'static str) {
    match key {
        "synflood_protect" => ("Enable SYN-flood protection", "", "FlagValue"),
        "drop_invalid" => ("Drop invalid packets", "", "FlagValue"),
        "input" => ("Input", "", "ListValue"),
        "output" => ("Output", "", "ListValue"),
        "forward" => ("Intra zone forward", "", "ListValue"),
        "name" => ("Name", "", "Value"),
        "_info" => ("Zone ⇒ Forwards", "", "ZoneForwards"),
        "masq" => (
            "IPv4 Masquerading",
            "Enable network address and port translation IPv4 (NAT4 or NAPT4) for outbound traffic on this zone. This is typically enabled on the <em>wan</em> zone.",
            "FlagValue",
        ),
        "mtu_fix" => ("MSS clamping", "", "FlagValue"),
        "network" => ("Covered networks", "", "NetworkSelect"),
        "device" => (
            "Covered devices",
            "Use this option to classify zone traffic by raw, non-<em>uci</em> managed network devices.",
            "DeviceSelect",
        ),
        "subnet" => (
            "Covered subnets",
            "Use this option to classify zone traffic by source or destination subnet instead of networks or devices.",
            "DynamicList",
        ),
        "masq6" => (
            "IPv6 Masquerading",
            "Enable network address and port translation IPv6 (NAT6 or NAPT6) for outbound traffic on this zone.",
            "FlagValue",
        ),
        "family" => ("Restrict to address family", "", "ListValue"),
        "masq_src" => (
            "Restrict Masquerading to given source subnets",
            "",
            "DynamicList",
        ),
        "masq_dest" => (
            "Restrict Masquerading to given destination subnets",
            "",
            "DynamicList",
        ),
        "masq_allow_invalid" => (
            "Allow \"invalid\" traffic",
            "Do not install extra rules to reject forwarded traffic with conntrack state <em>invalid</em>. This may be required for complex asymmetric route setups.",
            "FlagValue",
        ),
        "auto_helper" => (
            "Automatic helper assignment",
            "Automatically assign conntrack helpers based on traffic protocol and port",
            "FlagValue",
        ),
        "helper" => (
            "Conntrack helpers",
            "Explicitly choses allowed connection tracking helpers for zone traffic",
            "MultiValue",
        ),
        "log" => (
            "Enable logging",
            "Log matched packets on the selected tables to syslog.",
            "MultiValue",
        ),
        "log_limit" => ("Limit log messages", "", "Value"),
        "out" => (
            "Allow forward to <em>destination zones</em>:",
            "",
            "ZoneSelect",
        ),
        "in" => (
            "Allow forward from <em>source zones</em>:",
            "",
            "ZoneSelect",
        ),
        _ => unreachable!("unknown field"),
    }
}

fn flag(out: &mut String, id: &str, on: bool, disabled: &str, warning: &str) {
    let checked = if on { " checked" } else { "" };
    let _ = write!(
        out,
        r#"<div class="cbi-checkbox"><input type="checkbox" id="{id}" value="1"{checked}{disabled}><label for="{id}"></label>"#
    );
    if !warning.is_empty() {
        let _ = write!(
            out,
            r#"<label class="cbi-tooltip-container">⚠️<div class="cbi-tooltip">{warning}</div></label>"#
        );
    }
    out.push_str("</div>");
}

fn policies(p: &Page, out: &mut String, id: &str, disabled: &str, current: &str) {
    let _ = write!(
        out,
        r#"<select id="{id}" class="cbi-input-select"{disabled}>"#
    );
    for code in ["REJECT", "DROP", "ACCEPT"] {
        let selected = if current == code { " selected" } else { "" };
        let _ = write!(
            out,
            r#"<option value="{code}"{selected}>{}</option>"#,
            p.t(&code.to_ascii_lowercase())
        );
    }
    out.push_str("</select>");
}

fn limited(row: &Json) -> bool {
    ["masq_src", "masq_dest"]
        .iter()
        .any(|k| row.get(k).is_some())
}

fn defaults(p: &Page, state: &Snapshot, out: &mut String, disabled: &str) {
    let _ = write!(
        out,
        r#"<div id="cbi-firewall-defaults" class="cbi-section"><h3>{}</h3>"#,
        p.t("General Settings")
    );
    for (id, row) in state.default_rows() {
        let _ = write!(
            out,
            r#"<div class="cbi-section-node" data-section-id="{id}" data-zone-id="{id}">"#
        );
        for key in [
            "synflood_protect",
            "drop_invalid",
            "input",
            "output",
            "forward",
        ] {
            let (mut label, _, widget) = field_info(key);
            if key == "forward" {
                label = "Forward";
            }
            let control = format!("widget.cbid.firewall.{id}.{key}");
            let _ = write!(
                out,
                r#"<div class="cbi-value" data-name="{key}" data-widget="CBI.{widget}"><label class="cbi-value-title" for="{control}">{}</label><div class="cbi-value-field">"#,
                p.t(label)
            );
            if widget == "FlagValue" {
                flag(out, &control, enabled(row, key), disabled, "");
            } else {
                policies(
                    p,
                    out,
                    &control,
                    disabled,
                    text(row, key).unwrap_or_default(),
                );
            }
            out.push_str("</div></div>");
        }
        out.push_str("</div>");
    }
    out.push_str("</div>");
    if state.offload {
        let _ = write!(
            out,
            r#"<div id="cbi-firewall-defaults" class="cbi-section"><h3>{}</h3><div class="cbi-section-descr">{}</div>"#,
            p.t("Routing/NAT Offloading"),
            p.t("Not fully compatible with QoS/SQM.")
        );
        for (id, row) in state.default_rows() {
            let value = Flow::from_row(row).code();
            let _ = write!(
                out,
                r#"<div class="cbi-section-node" data-zone-id="{id}"><div class="cbi-value" data-name="offloading_type" data-widget="CBI.RichListValue"><label class="cbi-value-title" for="flow-{id}">{}</label><div class="cbi-value-field"><div id="flow-{id}" class="cbi-dropdown" tabindex="0"{disabled}><ul tabindex="-1">"#,
                p.t("Flow offloading type")
            );
            for (code, title, detail) in [
                ("0", "None", String::new()),
                (
                    "1",
                    "Software flow offloading",
                    p.t("Software based offloading for routing/NAT."),
                ),
                (
                    "2",
                    "Hardware flow offloading",
                    format!(
                        "{} {}",
                        p.t("Hardware based offloading for routing with/without NAT."),
                        p.t(" Requires hardware NAT support.")
                    ),
                ),
            ] {
                let selected = if code == value {
                    r#" selected display="0""#
                } else {
                    ""
                };
                let label = p.t(title);
                let _ = write!(out, r#"<li data-value="{code}"{selected}>"#);
                if detail.is_empty() {
                    out.push_str(&label);
                } else {
                    let _ = write!(
                        out,
                        r#"<span class="hide-open">{label}</span><div class="hide-close" style="min-width:25vw"><strong>{label}</strong><br><span style="white-space:normal">{detail}</span></div>"#
                    );
                }
                out.push_str("</li>");
            }
            dropdown_end(out, value);
            out.push_str("</div></div></div>");
        }
        out.push_str("</div>");
    }
}

struct Editor<'a, 'b> {
    p: &'a Page<'a>,
    state: &'a Snapshot<'b>,
    disabled: &'static str,
}

fn entry(out: &mut String, id: &str, label: &str) {
    let _ = write!(
        out,
        r#"<li data-value="{}"><form><input type="checkbox" tabindex="-1"></form><label>{label}</label></li>"#,
        escape(id)
    );
}

impl Editor<'_, '_> {
    fn network_choices(&self, out: &mut String) {
        let bindings = &self.state.bindings;
        let mut names: Vec<_> = bindings.bindings().collect();
        names.sort_unstable_by(|a, b| natural(a.0, b.0));
        for (name, device) in names {
            entry(out, name, &badge(self.p, Some(bindings), name, device));
        }
    }

    fn device_choices(&self, out: &mut String) {
        let links = &self.state.bindings.links;
        let mut devices: Vec<_> = links.physical_names().collect();
        devices.sort_unstable_by(|a, b| natural(a, b));
        for name in devices {
            let (icon, title) = links.badge(self.p, name, true);
            let attached = links
                .bindings()
                .filter(|(_, device)| *device == name)
                .map(|(network, _)| escape(network))
                .collect::<Vec<_>>()
                .join(", ");
            let suffix = if attached.is_empty() {
                String::new()
            } else {
                format!(" ({attached})")
            };
            entry(
                out,
                name,
                &format!(
                    r#"<img title="{title}" src="/luci-static/resources/icons/{icon}.svg"><span class="hide-open">{}</span><span class="hide-close">{title}{suffix}</span>"#,
                    escape(name)
                ),
            );
        }
    }

    fn dropdown(&self, out: &mut String, key: &str) {
        let p = self.p;
        let disabled = self.disabled;
        let extra = match key {
            "log" => r#"data-plain data-empty="No table selected""#.to_owned(),
            "helper" => format!(r#"data-plain data-empty="{}""#, p.t("-- Please choose --")),
            "device" => format!(
                r#"data-absent="{}" data-custom="{}" data-empty="{}""#,
                p.t("Absent Interface"),
                p.t("Custom Interface"),
                p.t("unspecified")
            ),
            "network" => format!(
                r#"data-new-network="{}" data-empty="{}""#,
                p.t("create"),
                p.t("unspecified")
            ),
            _ => format!(r#"data-empty="{}""#, p.t("unspecified")),
        };
        let _ = write!(
            out,
            r#"<div class="cbi-dropdown" {extra} multiple optional tabindex="0"{disabled}><ul tabindex="-1">"#
        );
        match key {
            "log" => {
                for name in ["filter", "mangle"] {
                    entry(out, name, name);
                }
            }
            "helper" => {
                for item in self.state.helpers() {
                    let Some(name) = text(item, "name") else {
                        continue;
                    };
                    let upper = escape(&name.to_ascii_uppercase());
                    let detail = escape(text(item, "description").unwrap_or_default());
                    entry(
                        out,
                        name,
                        &format!(
                            r#"<span><span class="hide-close">{detail} ({upper})</span><span class="hide-open">{upper}</span></span>"#
                        ),
                    );
                }
            }
            "device" | "network" => {
                if key == "device" {
                    self.device_choices(out);
                } else {
                    self.network_choices(out);
                }
                let _ = write!(
                    out,
                    r#"<li data-value="-" unselectable><form><input type="checkbox" tabindex="-1"></form><label><input type="text" class="create-item-input" placeholder="{}" inputmode="text" enterkeyhint="done"{disabled}></label></li>"#,
                    p.t("-- custom --")
                );
            }
            _ => options(p, self.state.rows, &self.state.bindings.links, out, true),
        }
        dropdown_end(out, "");
    }

    fn note(&self, out: &mut String, key: &str) {
        let general = key == "_generalinfo";
        let template = if general {
            "This section defines common properties of %q. The <em>input</em> and <em>output</em> options set the default policies for traffic entering and leaving this zone while the <em>forward</em> option describes the policy for forwarded traffic between different networks within the zone. <em>Covered networks</em> specifies which available networks are members of this zone."
        } else {
            "The options below control the forwarding policies between this zone (%s) and other zones. <em>Destination zones</em> cover forwarded traffic <strong>originating from %q</strong>. <em>Source zones</em> match forwarded traffic from other zones <strong>targeted at %q</strong>. The forwarding rule is <em>unidirectional</em>, e.g. a forward from lan to wan does <em>not</em> imply a permission to forward from wan to lan as well."
        };
        let name = r#"<span data-zone-caption></span>"#;
        let quoted = if general {
            format!("&quot;{name}&quot;")
        } else {
            name.to_owned()
        };
        let content = description(self.p.lang.tr(template))
            .replace("%q", &quoted)
            .replace("%s", name);
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-name="{key}" data-widget="CBI.DummyValue"><output>{content}</output></div>"#
        );
    }

    fn field(&self, out: &mut String, key: &str) {
        let p = self.p;
        let disabled = self.disabled;
        let (title, details, widget) = field_info(key);
        let initial = match key {
            "auto_helper" => "1",
            _ => "",
        };
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-default="{initial}" data-name="{key}" data-widget="CBI.{widget}"><label class="cbi-value-title">{}</label><div class="cbi-value-field">"#,
            description(p.lang.tr(title))
        );
        match key {
            "input" | "output" | "forward" => policies(p, out, "", disabled, ""),
            "family" => {
                let _ = write!(out, r#"<select class="cbi-input-select"{disabled}>"#);
                for (id, label) in [
                    ("", "IPv4 and IPv6"),
                    ("ipv4", "IPv4 only"),
                    ("ipv6", "IPv6 only"),
                ] {
                    let _ = write!(out, r#"<option value="{id}">{}</option>"#, p.t(label));
                }
                out.push_str("</select>");
            }
            "name" | "log_limit" => {
                let hint = if key == "name" {
                    p.t("Unnamed zone")
                } else {
                    "10/minute".to_owned()
                };
                let _ = write!(
                    out,
                    r#"<div><input type="text" class="cbi-input-text" placeholder="{hint}"{disabled}></div>"#
                );
            }
            "subnet" | "masq_src" | "masq_dest" => {
                let hint = if key == "subnet" { "" } else { "0.0.0.0/0" };
                let _ = write!(
                    out,
                    r#"<div class="cbi-dynlist"{disabled}><div class="add-item control-group"><input type="text" class="cbi-input-text" placeholder="{hint}"{disabled}><div class="btn cbi-button cbi-button-add">+</div></div></div>"#
                );
            }
            "network" | "out" | "in" | "device" | "log" | "helper" => self.dropdown(out, key),
            "masq" | "masq6" => flag(
                out,
                "",
                false,
                disabled,
                &p.t("Limited masquerading enabled"),
            ),
            _ => flag(out, "", false, disabled, ""),
        }
        if !details.is_empty() {
            let _ = write!(
                out,
                r#"<div class="cbi-value-description">{}</div>"#,
                description(p.lang.tr(details))
            );
        }
        out.push_str("</div></div>");
    }

    fn modal(&self, out: &mut String) {
        let p = self.p;
        let _ = write!(
            out,
            r#"<template id="zone-edit"><h4>{}</h4><div class="cbi-map"><div class="cbi-section"><ul class="cbi-tabmenu">"#,
            p.t(TITLE)
        );
        let tabs = [
            ("general", "General Settings", &super::GENERAL[..]),
            ("advanced", "Advanced Settings", &super::ADVANCED[..]),
            ("conntrack", "Conntrack Settings", &super::TRACKING[..]),
            ("extra", "Extra iptables arguments", &[][..]),
        ];
        for (tab, label, _) in tabs {
            let class = if tab == "general" {
                "cbi-tab"
            } else {
                "cbi-tab-disabled"
            };
            let hide = if tab == "extra" {
                r#" style="display:none""#
            } else {
                ""
            };
            let _ = write!(
                out,
                r##"<li class="{class}" data-tab="{tab}"{hide}><a href="#">{}</a></li>"##,
                p.t(label)
            );
        }
        out.push_str(r#"</ul><div class="cbi-section-node cbi-section-node-tabbed" data-initialized="true">"#);
        for (tab, label, fields) in tabs {
            let _ = write!(
                out,
                r#"<div data-tab="{tab}" data-tab-title="{}" data-tab-active="{}">"#,
                p.t(label),
                tab == "general"
            );
            if tab == "general" {
                self.note(out, "_generalinfo");
            }
            if tab == "advanced" {
                self.note(out, "_advancedinfo");
            }
            for &key in fields {
                if key == "out" {
                    self.note(out, "_forwardinfo");
                }
                self.field(out, key);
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

const COLUMNS: [&str; 5] = ["_info", "input", "output", "forward", "masq"];

fn warning(row: &Json, key: &str) -> bool {
    limited(row)
        && text(row, "family")
            .is_none_or(|family| family.is_empty() || family.contains('6') == (key == "masq6"))
}

impl Editor<'_, '_> {
    fn grid(&self, out: &mut String) {
        let p = self.p;
        let disabled = self.disabled;
        let _ = write!(
            out,
            r#"<div id="cbi-firewall-zone" class="cbi-section cbi-tblsection" data-grid="zone"><h3>{}</h3><table class="table cbi-section-table"><thead class="thead cbi-section-thead"><tr class="tr cbi-section-table-titles anonymous">"#,
            p.t("Zones")
        );
        for key in COLUMNS {
            let (label, _, widget) = field_info(key);
            let _ = write!(
                out,
                r#"<th class="th cbi-section-table-cell" data-name="{key}" data-widget="CBI.{widget}" data-sortable-row>{}</th>"#,
                p.t(label)
            );
        }
        out.push_str(r#"<th class="th cbi-section-table-cell cbi-section-actions"></th></tr></thead><tbody class="tbody cbi-section-tbody">"#);
        let mut empty = true;
        for (id, row) in typed(self.state.rows, "zone") {
            empty = false;
            let _ = write!(
                out,
                r#"<tr id="cbi-firewall-{id}" class="tr cbi-section-table-row" data-sid="{id}" data-zone-id="{id}" data-section-id="{id}">"#
            );
            for key in COLUMNS {
                let (title, _, widget) = field_info(key);
                let current = match key {
                    "_info" => text(row, "name").unwrap_or_default(),
                    "masq" => {
                        if enabled(row, key) {
                            "1"
                        } else {
                            "0"
                        }
                    }
                    _ => text(row, key)
                        .unwrap_or_else(|| Verdict::configured(self.state.defaults(), key).name()),
                };
                let sort = if key == "_info" {
                    current
                } else {
                    text(row, key).unwrap_or("undefined")
                };
                let _ = write!(
                    out,
                    r#"<td class="td cbi-value-field" data-title="{}" data-name="{key}" data-raw="{}" data-widget="CBI.{widget}"><div>"#,
                    p.t(title),
                    escape(sort)
                );
                let control = format!("widget.cbid.firewall.{id}.{key}");
                match key {
                    "_info" => forwards(p, self.state, row, out),
                    "masq" => {
                        let label = if warning(row, key) {
                            p.t("Limited masquerading enabled")
                        } else {
                            String::new()
                        };
                        flag(out, &control, current == "1", disabled, &label);
                    }
                    _ => {
                        out.push_str("<div>");
                        policies(p, out, &control, disabled, current);
                        out.push_str("</div>");
                    }
                }
                out.push_str("</div></td>");
            }
            edit_actions(p, disabled, out, false);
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
    }
}

pub(super) fn view(p: &Page, state: &Snapshot, token: &str, write: bool) -> String {
    let disabled = if write { "" } else { " disabled" };
    let editor = Editor { p, state, disabled };
    let fields = Json::Object(
        typed(state.rows, "zone")
            .map(|(id, row)| {
                let mut values = state.project(row);
                if let Json::Object(ref mut list) = values {
                    for key in ["masq", "masq6"] {
                        if warning(row, key) {
                            list.push((format!("warn_{key}"), crate::bus::string("1")));
                        }
                    }
                }
                (id.to_owned(), values)
            })
            .collect(),
    );
    let initial = Json::Object(
        super::POLICIES
            .into_iter()
            .map(|key| {
                (
                    key.to_owned(),
                    crate::bus::string(Verdict::configured(state.defaults(), key).name()),
                )
            })
            .collect(),
    );
    let mut out=format!(r#"<div id="view" data-policy data-zones data-token="{}" data-before="{}" data-values="{}" data-zone-defaults="{}" data-messages="{}"><div id="cbi-firewall" class="cbi-map"><h2 name="content">{}</h2><div class="cbi-map-descr">{}</div>"#,escape(token),state.revision(),escape(&fields.to_compact()),escape(&initial.to_compact()),message_set(p,ISSUES),p.t(TITLE),p.t("The firewall creates zones over your network interfaces to control network traffic flow."));
    defaults(p, state, &mut out, disabled);
    editor.grid(&mut out);
    ordered_actions(p, disabled, &mut out);
    editor.modal(&mut out);
    out.push_str("</div>");
    out
}
