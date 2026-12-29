//! The server cards all project the same records. Only the three
//! modal record types need a separate edit projection.
use super::super::instances::{View, container, custom, input, option, tab};
use super::super::render::{dynlist, table_actions};
use super::{
    Config, Json, Page, Record,
    https::{Binding, unhex},
    members, string, text, values,
};
use crate::{overview::natural, page::escape};
use std::fmt::Write as _;

fn spaced(hex: &str) -> String {
    let mut out = String::new();
    for (i, c) in hex.chars().filter(|&c| c != ':').enumerate() {
        out.push(c);
        if i % 2 == 1 {
            out.push(' ')
        }
    }
    out
}

pub(super) fn projection(config: &Config) -> Json {
    Json::Object(
        config
            .rows
            .iter()
            .filter_map(|(id, row)| {
                let kind = Record::parse(text(row, ".type")?).filter(|k| !k.inline())?;
                let mut fields = Vec::new();
                for col in kind.columns() {
                    let name = col.name;
                    let v = text(row, name).unwrap_or_default();
                    let value = match (kind, name) {
                        (Record::Raw, "hexdata") => {
                            if let Some(raw) = unhex(v) {
                                fields.push((
                                    "_hexdata".into(),
                                    string(raw.into_iter().map(char::from).collect::<String>()),
                                ));
                            }
                            if text(row, "rrnumber") == Some("65")
                                && let Some(svc) = Binding::from_hex(v)
                            {
                                fields.push((
                                    "_svc_priority".into(),
                                    string(svc.priority.to_string()),
                                ));
                                fields.push(("_svc_target".into(), string(svc.target)));
                                fields.push(("_svc_params".into(), string(svc.params.join("\n"))));
                            }
                            string(spaced(v))
                        }
                        (Record::Set, "name" | "domain") => {
                            Json::Array(values(row, name).into_iter().map(string).collect())
                        }
                        _ => string(v),
                    };
                    fields.push((name.to_owned(), value));
                }
                Some((id.to_owned(), Json::Object(fields)))
            })
            .collect(),
    )
}

impl Record {
    fn description(self, p: &Page) -> String {
        let t = |s| p.t(s);
        match self{
            Self::Host=>t("Hostnames are used to bind a domain name to an IP address. This setting is redundant for hostnames already configured with static leases, but it can be useful to rebind an FQDN."),
            Self::Srv=>[
                t(r#"Bind service records to a domain name: specify the location of services. See <a href="%s">RFC2782</a>."#)
                .replace("&lt;a href=&quot;%s&quot;&gt;RFC2782&lt;/a&gt;",r#"<a href="https://datatracker.ietf.org/doc/html/rfc2782">RFC2782</a>"#),
                t("_service: _sip, _ldap, _imap, _stun, _xmpp-client, … . (Note: while _http is possible, no browsers support SRV records.)"),
                t("_proto: _tcp, _udp, _sctp, _quic, … ."),
                t("You may add multiple records for the same Target."),
                t("Larger weights (of the same prio) are given a proportionately higher probability of being selected.")
            ].join("<br>"),
            Self::Mx=>[t("Bind service records to a domain name: specify the location of services."),t("You may add multiple records for the same domain.")].join("<br>"),
            Self::Alias=>t("Set an alias for a hostname."),
            Self::Raw=>[t("Set an arbitrary resource record (RR) type."),t("Hexdata is automatically en/decoded on save and load")].join("<br>"),
            Self::Set=>[t("List of IP sets to populate with the IPs of DNS lookup results of the FQDNs also specified here."),t("The netfilter components below are only regarded when running fw4.")].join("<br>"),
        }
    }

    fn hint(self, p: &Page, key: &str) -> String {
        match (self, key) {
            (Self::Srv, "srv") => format!("{} _service._proto.example.com.", p.t("Syntax:")),
            (Self::Srv, "target") => p.t("CNAME or fqdn"),
            (Self::Srv, "class") | (Self::Mx, "pref") => p.t("Ordinal: lower comes first."),
            (Self::Set, "table") => p.t("Defaults to fw4."),
            (Self::Set, "table_family") => format!(
                "{} {} {}",
                p.t("Defaults to IPv4+6."),
                p.t("Can be hinted by adding 4 or 6 to the name."),
                p.t("Adding an IPv6 to an IPv4 set and vice-versa silently fails.")
            ),
            _ => String::new(),
        }
    }
}

const NESTED: &str = "__dnsrecords__";

impl View<'_> {
    pub(super) fn records(&self, out: &mut String, c: &Config, sid: &str) {
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-name="{NESTED}" data-widget="CBI.ContainerValue"><div id="cbi-dhcp-{NESTED}" class="cbi-section"><ul class="cbi-tabmenu" data-book="records-{sid}">"#
        );
        let sections = Record::ALL.into_iter().filter(|&k| k != Record::Set);
        for kind in sections.clone() {
            let (key, title) = kind.tab();
            tab(out, key, &self.page.t(title), true);
        }
        let _ = write!(
            out,
            r#"</ul><div id="cbi-dhcp-{NESTED}" class="cbi-section-node cbi-section-node-tabbed" data-section-id="{NESTED}" data-initialized="true">"#
        );
        for kind in sections {
            let (key, title) = kind.tab();
            container(out, NESTED, key, &self.page.t(title));
            self.grid(out, c, kind);
            out.push_str("</div>");
        }
        out.push_str("</div></div></div>");
    }

    pub(super) fn grid(&self, out: &mut String, c: &Config, kind: Record) {
        let p = self.page;
        let k = kind.kind();
        let field = if kind == Record::Alias {
            "cname"
        } else {
            kind.tab().0
        };
        let inline = if kind.inline() { " data-inline" } else { "" };
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-name="__{field}__" data-widget="CBI.ContainerValue"><div id="cbi-dhcp-{k}" class="cbi-section cbi-tblsection" data-grid="{k}" data-kind="{k}"{inline}><div class="cbi-section-descr">{}</div><table class="table cbi-section-table"><thead class="thead cbi-section-thead"><tr class="tr cbi-section-table-titles anonymous">"#,
            kind.description(p)
        );
        for col in kind.columns() {
            let widget = match (kind, col.name) {
                (Record::Set, "name" | "domain") => "DynamicList",
                (Record::Set, "table_family") => "ListValue",
                (Record::Raw, "hexdata") => "DummyValue",
                _ => "Value",
            };
            let width = if col.name == "hexdata" {
                r#" style="width:50%""#
            } else {
                ""
            };
            let _ = write!(
                out,
                r#"<th class="th cbi-section-table-cell" data-widget="CBI.{widget}" data-sortable-row data-name="{}"{width}><button type="button">{}</button></th>"#,
                col.name,
                p.t(col.title)
            );
        }
        out.push_str(r#"<th class="th cbi-section-table-cell cbi-section-actions"></th></tr>"#);
        if kind == Record::Srv {
            out.push_str(r#"<tr class="tr cbi-section-table-descr anonymous">"#);
            for col in kind.columns() {
                let hint = kind.hint(p, col.name).replace(
                    "_service._proto.example.com.",
                    "<code>_service._proto.example.com.</code>",
                );
                let _ = write!(
                    out,
                    r#"<th class="th cbi-section-table-cell" data-widget="CBI.Value">{hint}</th>"#
                );
            }
            out.push_str(r#"<th class="th cbi-section-table-cell cbi-section-actions"></th></tr>"#);
        }
        out.push_str("</thead><tbody>");
        let mut empty = true;
        for (i, (sid, row)) in c
            .rows
            .iter()
            .filter(|(_, r)| text(r, ".type") == Some(k))
            .enumerate()
        {
            empty = false;
            let style = if kind == Record::Host {
                ""
            } else if i % 2 == 0 {
                " cbi-rowstyle-1"
            } else {
                " cbi-rowstyle-2"
            };
            let _ = write!(
                out,
                r#"<tr id="cbi-dhcp-{sid}" class="tr cbi-section-table-row{style}" data-sid="{sid}" data-section-id="{sid}">"#
            );
            for col in kind.columns() {
                let key = col.name;
                let title = p.t(col.title);
                let widget = if kind.inline() { "Value" } else { "DummyValue" };
                let hint = kind.hint(p, key);
                let _ = write!(
                    out,
                    r#"<td class="td cbi-value-field" data-title="{title}" data-name="{key}" data-widget="CBI.{widget}""#
                );
                if !hint.is_empty() {
                    let _ = write!(out, r#" data-description="{hint}""#);
                }
                let raw = text(row, key).unwrap_or_default();
                if kind.inline() || key == "hexdata" {
                    let _ = write!(
                        out,
                        r#" data-raw="{}""#,
                        escape(text(row, key).unwrap_or("null"))
                    );
                }
                out.push('>');
                if kind.inline() {
                    let id = format!("cbid.dhcp.{sid}.{key}");
                    let required = if col.required { " data-required" } else { "" };
                    let _ = write!(
                        out,
                        r#"<div id="cbi-dhcp-{sid}-{key}" data-field="{id}"{required}>"#
                    );
                    input(out, &id, col.placeholder, raw, self.disabled);
                    out.push_str("</div>");
                } else {
                    let display = match (kind, key) {
                        (Record::Raw, "hexdata") => spaced(raw),
                        (Record::Set, "name" | "domain") => values(row, key).join(" "),
                        _ => raw.to_owned(),
                    };
                    out.push_str(&escape(&display));
                }
                out.push_str("</td>");
            }
            table_actions(p, self.disabled, out, (!kind.inline()).then_some(false));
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
            r#"</tbody></table><div class="cbi-section-create cbi-tblsection-create"><button class="cbi-button cbi-button-add" title="{add}"{}>{add}</button></div></div></div>"#,
            self.disabled
        );
    }
}

fn suggestions(sets: Option<&Json>, hints: &Json, kind: Record) -> Vec<(String, String)> {
    let mut items = Vec::new();
    match kind {
        Record::Host => {
            for (mac, host) in members(hints) {
                let name = text(host, "name").unwrap_or(mac);
                let mut addresses = values(host, "ipaddrs");
                if addresses.is_empty() {
                    addresses = values(host, "ipv4")
                }
                for ip in addresses {
                    items.push((ip.to_owned(), format!("{ip} ({name})")));
                }
            }
        }
        Record::Set => {
            for (_, set) in sets.map(members).unwrap_or_default() {
                if let Some(name) = text(set, "name") {
                    let hint = text(set, "comment")
                        .filter(|s| !s.is_empty())
                        .map_or_else(|| name.to_owned(), |comment| format!("{name} ({comment})"));
                    items.push((name.to_owned(), hint));
                }
            }
        }
        _ => (),
    }
    items.sort_by(|a, b| natural(&a.0, &b.0));
    items.dedup_by(|a, b| a.0 == b.0);
    items
}

impl View<'_> {
    fn menu(&self, out: &mut String, items: &[(String, String)]) {
        let disabled = self.disabled;
        let _ = write!(
            out,
            r#"<div class="cbi-dropdown" optional tabindex="0"{disabled}><ul tabindex="-1"><li placeholder selected display="0">{}</li>"#,
            self.page.t("-- Please choose --")
        );
        for (key, label) in items {
            option(out, key, &escape(label), false);
        }
        custom(out, self.page, false, disabled);
        out.push_str(r#"</ul><span class="more" tabindex="-1">···</span><span class="open" tabindex="-1">▾</span><div><input type="hidden"></div></div>"#);
    }

    fn modal_field(
        &self,
        out: &mut String,
        kind: Record,
        col: &super::fields::Column,
        options: &[(String, String)],
    ) {
        let p = self.page;
        let disabled = self.disabled;
        let key = col.name;
        let required = if col.required { " data-required" } else { "" };
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-name="{key}"{required}><label class="cbi-value-title">{}</label><div class="cbi-value-field">"#,
            p.t(col.title)
        );
        match (kind, key) {
            (Record::Host, "ip") if !options.is_empty() => self.menu(out, options),
            (Record::Set, "name") if !options.is_empty() => {
                let _ = write!(
                    out,
                    r#"<div class="cbi-dynlist"{disabled}><div class="add-item control-group">"#
                );
                self.menu(out, options);
                out.push_str("</div></div>");
            }
            (Record::Set, "name" | "domain") => dynlist(out, key, disabled, None),
            (Record::Set, "table_family") => {
                let _ = write!(out, r#"<div><select class="cbi-input-select"{disabled}>"#);
                for (val, label) in [("inet", "IPv4+6"), ("ip", "IPv4"), ("ip6", "IPv6")] {
                    let _ = write!(out, r#"<option value="{val}">{}</option>"#, p.t(label));
                }
                out.push_str("</select></div>");
            }
            (Record::Raw, "hexdata") => out.push_str("<output></output>"),
            (Record::Raw, "_svc_params") => {
                let _ = write!(
                    out,
                    r#"<div style="width:100%"><textarea class="cbi-input-textarea" style="width:100%" placeholder="{}" rows="4" wrap="off"{disabled}></textarea></div>"#,
                    escape(col.placeholder)
                );
            }
            _ => input(out, key, col.placeholder, "", disabled),
        }
        if kind == Record::Set && matches!(key, "table" | "table_family") {
            let mut hint = kind.hint(p, key);
            if key == "table_family" {
                let warning = p.t("Adding an IPv6 to an IPv4 set and vice-versa silently fails.");
                hint = hint.replace(&format!(" {warning}"), &format!("<br>{warning}"));
            }
            let _ = write!(out, r#"<div class="cbi-value-description">{hint}</div>"#);
        }
        out.push_str("</div></div>");
    }

    pub(super) fn template(
        &self,
        out: &mut String,
        kind: Record,
        sets: Option<&Json>,
        hints: &Json,
    ) {
        let p = self.page;
        let title = if kind == Record::Set {
            "Edit IP set"
        } else {
            "DNS"
        };
        let _ = write!(
            out,
            r#"<template id="{}-edit"><h4>{}</h4><div class="cbi-map"><div class="cbi-section"><div class="cbi-section-node">"#,
            kind.kind(),
            p.t(title)
        );
        let options = suggestions(sets, hints, kind);
        let render = |out: &mut String, key, title, placeholder| {
            self.modal_field(
                out,
                kind,
                &super::fields::Column {
                    name: key,
                    title,
                    placeholder,
                    required: false,
                },
                &options,
            )
        };
        for col in kind.columns() {
            if col.name == "hexdata" {
                render(out, "_hexdata", "Raw Data", "free-form string");
            }
            self.modal_field(out, kind, col, &options);
            if col.name == "hexdata" {
                render(out, "_svc_priority", "Svc Priority", "1");
                render(out, "_svc_target", "Svc Target", "svc.example.com.");
                render(
                    out,
                    "_svc_params",
                    "Svc Parameters",
                    "alpn=h2,h3\nipv4hint=192.0.2.1,192.0.2.2\nipv6hint=2001:db8::1,2001:db8::2\nport=8000",
                );
            }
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
