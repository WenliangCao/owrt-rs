use super::super::{
    instances::{View, custom, input, option},
    render::{badge, dynlist_with_hint, grid_actions},
};
use super::{
    Config, Grid, Json,
    fields::{ARCH, Cell, Column},
    help::help,
    members,
    render::Hints,
    string, text, values,
};
use crate::{overview::natural, page::escape};
use std::fmt::Write as _;

pub(super) struct Editor<'a> {
    pub view: &'a View<'a>,
    pub config: &'a Config,
    pub hints: &'a Hints,
}

impl Cell {
    fn widget(self) -> &'static str {
        match self {
            Self::Tokens | Self::Options(_) => "DynamicList",
            Self::Flag => "FlagValue",
            Self::Local => "IPSelect",
            Self::Network => "NetworkSelect",
            Self::Choice | Self::Text(_) => "Value",
        }
    }
}

fn mac(s: &str) -> String {
    s.split(':')
        .map(|p| {
            if p.len() == 1 && p != "*" {
                format!("0{}", p.to_ascii_uppercase())
            } else {
                p.to_ascii_uppercase()
            }
        })
        .collect::<Vec<_>>()
        .join(":")
}

fn multi(row: &Json, key: &str) -> Vec<String> {
    values(row, key)
        .into_iter()
        .map(|s| if key == "mac" { mac(s) } else { s.to_owned() })
        .collect()
}

fn first<'a>(obj: &'a Json, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|k| values(obj, k).first().copied())
}

impl Editor<'_> {
    pub(super) fn projection(&self) -> Json {
        let mut records = Vec::new();
        for grid in [Grid::Host, Grid::Boot] {
            if !self.config.visible(grid) {
                continue;
            }
            for (sid, row) in self.config.sections(grid.kind()) {
                let mut data = Vec::new();
                for c in grid.columns() {
                    let entry = match c.cell {
                        Cell::Tokens | Cell::Options(_) => {
                            Json::Array(multi(row, c.name).into_iter().map(string).collect())
                        }
                        _ => string(text(row, c.name).unwrap_or_default()),
                    };
                    data.push((c.name.to_owned(), entry));
                }
                records.push((sid.to_owned(), Json::Object(data)));
            }
        }
        Json::Object(records)
    }

    fn entries(&self, out: &mut String, key: &str) {
        let p = self.view.page;
        let configured = &self.config;
        let label = |out: &mut String, id: &str, hint: Option<&str>| {
            let name = escape(id);
            if let Some(hint) = hint.filter(|s| !s.is_empty()) {
                option(out, id, &format!("{name} ({})", escape(hint)), false)
            } else {
                option(out, id, &name, false)
            }
        };
        match key {
            "ip" => option(out, "ignore", &p.t("Ignore"), false),
            "mac" => {
                for (mac, info) in members(&self.hints.hosts) {
                    let hint = self
                        .hints
                        .vendor(mac)
                        .or_else(|| text(info, "name"))
                        .or_else(|| first(info, &["ipaddrs", "ipv4"]));
                    label(out, mac, hint)
                }
            }
            "duid" => {
                for (duid, info) in members(&self.hints.duids) {
                    let hint = text(info, "hostname")
                        .or_else(|| text(info, "macaddr"))
                        .or_else(|| first(info, &["ip6addrs"]));
                    label(out, duid, hint.or(Some("?")))
                }
            }
            "leasetime" => {
                for (id, name) in [
                    ("5m", "5m (5 minutes)"),
                    ("3h", "3h (3 hours)"),
                    ("12h", "12h (12 hours - default)"),
                    ("7d", "7d (7 days)"),
                    ("infinite", "infinite (lease does not expire)"),
                ] {
                    option(out, id, &p.t(name), false)
                }
            }
            "instance" => {
                for (id, row) in configured.sections("dnsmasq") {
                    let index = match row.get(".index") {
                        Some(Json::Int(i)) => *i,
                        _ => continue,
                    };
                    let label = if super::super::flag(row, ".anonymous") {
                        format!("dnsmasq[{index}]")
                    } else {
                        escape(id)
                    };
                    let mut caption = format!("{index} ({}: {label}", p.t("Name"));
                    for (key, name) in [("domain", "Domain"), ("local", "Local")] {
                        if let Some(v) = text(row, key).filter(|v| !v.is_empty()) {
                            let _ = write!(caption, ", {}: {}", p.t(name), escape(v));
                        }
                    }
                    caption.push(')');
                    option(out, id, &caption, false)
                }
            }
            "match_tag" => {
                for (id, name) in [
                    ("known", "known"),
                    ("!known", "!known (not known)"),
                    ("known-othernet", "known-othernet (on different subnet)"),
                ] {
                    option(out, id, &p.t(name), false)
                }
            }
            "tag" | "networkid" => {
                for (id, _) in configured.sections("tag") {
                    option(out, id, &escape(id), false);
                    let negative = format!("!{id}");
                    option(out, &negative, &escape(&negative), false)
                }
            }
            "arch" => {
                for (id, name) in ARCH {
                    option(out, id, &p.t(name), false)
                }
            }
            "interface" => {
                let mut list = self
                    .view
                    .networks
                    .bindings()
                    .filter(|(n, _)| *n != "loopback")
                    .collect::<Vec<_>>();
                list.sort_by(|a, b| natural(a.0, b.0));
                for (name, dev) in list {
                    option(
                        out,
                        name,
                        &badge(p, Some(self.view.networks), name, dev),
                        false,
                    )
                }
            }
            "local_addr" => {
                for (ip, device) in self.view.networks.addresses() {
                    let (icon, title) = self.view.networks.links.badge(p, device, true);
                    let label = format!(
                        r#"<div>{} <span class="ifacebadge">{}<img title="{title}" src="/luci-static/resources/icons/{icon}.svg"></span></div>"#,
                        escape(ip),
                        escape(device)
                    );
                    option(out, ip, &label, false)
                }
            }
            _ => (),
        }
    }

    fn menu(&self, out: &mut String, id: &str, col: &Column, raw: &str) {
        let disabled = self.view.disabled;
        let local = col.cell == Cell::Local;
        let attrs = if local {
            " data-bounded data-mandatory"
        } else {
            " optional"
        };
        let raw = if matches!(col.cell, Cell::Local | Cell::Network) {
            let valid = if local {
                self.view
                    .networks
                    .addresses()
                    .iter()
                    .any(|(x, _)| *x == raw)
            } else {
                self.view
                    .networks
                    .bindings()
                    .any(|(x, _)| x != "loopback" && x == raw)
            };
            if valid { raw } else { "" }
        } else {
            raw
        };
        let _ = write!(
            out,
            r#"<div id="{id}" class="cbi-dropdown" tabindex="0" data-choice="{}"{attrs}{disabled}><ul tabindex="-1">"#,
            escape(&string(raw).to_compact())
        );
        if !local {
            let p = self.view.page;
            // NetworkSelect and the explicit "default architecture" entry
            // are actual empty choices, not placeholders.
            if col.cell == Cell::Network {
                let _ = write!(
                    out,
                    r#"<li data-value=""><em>{}</em></li>"#,
                    p.t("unspecified")
                );
            } else if col.name == "arch" {
                out.push_str(r#"<li data-value=""></li>"#)
            } else if col.required || col.cell == Cell::Tokens {
                let _ = write!(
                    out,
                    r#"<li placeholder data-value="" selected display="0">{}</li>"#,
                    p.t("-- Please choose --")
                );
            } else {
                let _ = write!(
                    out,
                    r#"<li placeholder data-value=""><em>{}</em></li>"#,
                    p.t("unspecified")
                );
            }
        }
        self.entries(out, col.name);
        if !local {
            custom(out, self.view.page, false, disabled)
        }
        out.push_str(r#"</ul><span class="more" tabindex="-1">···</span><span class="open" tabindex="-1">▾</span><div><input type="hidden"></div></div>"#);
    }

    fn widget(&self, out: &mut String, id: &str, c: &Column, row: &Json) {
        let raw = text(row, c.name).unwrap_or_default();
        let disabled = self.view.disabled;
        match c.cell {
            Cell::Text(placeholder) => input(out, id, placeholder, raw, disabled),
            Cell::Options(hint) => dynlist_with_hint(out, id, disabled, row.get(c.name), hint),
            Cell::Tokens
                if (c.name == "tag" && self.config.sections("tag").next().is_none())
                    || (c.name == "mac" && members(&self.hints.hosts).is_empty())
                    || (c.name == "duid" && members(&self.hints.duids).is_empty()) =>
            {
                dynlist_with_hint(out, id, disabled, None, "")
            }
            Cell::Tokens => {
                let _ = write!(
                    out,
                    r#"<div id="{id}" class="cbi-dynlist"{disabled}><div class="add-item control-group">"#
                );
                self.menu(out, id, c, "");
                out.push_str("</div></div>")
            }
            Cell::Flag => {
                let checked = if raw == "1" { " checked" } else { "" };
                let _ = write!(
                    out,
                    r#"<div id="{id}" class="cbi-checkbox"><input id="widget.{id}" type="checkbox" value="1"{checked}{disabled}><label for="widget.{id}"></label></div>"#
                );
            }
            Cell::Choice | Cell::Local | Cell::Network => self.menu(out, id, c, raw),
        }
    }

    fn cell(&self, out: &mut String, grid: Grid, col: &Column, sid: &str, row: &Json) {
        let p = self.view.page;
        let key = col.name;
        let title = p.t(col.title);
        let widget = if grid.inline() {
            col.cell.widget()
        } else {
            "DummyValue"
        };
        let _ = write!(
            out,
            r#"<td class="td cbi-value-field" data-title="{title}" data-name="{key}" data-widget="CBI.{widget}">"#
        );
        if grid.inline() {
            let field = format!("cbid.dhcp.{sid}.{key}");
            let required = if col.required { " data-required" } else { "" };
            let _ = write!(
                out,
                r#"<div id="cbi-dhcp-{sid}-{key}" data-field="{field}"{required}>"#
            );
            self.widget(out, &field, col, row);
            out.push_str("</div>");
        } else {
            let raw = text(row, key).unwrap_or_default();
            let value = match col.cell {
                Cell::Tokens | Cell::Options(_) => escape(&multi(row, key).join(" ")),
                Cell::Flag => p.t(if raw == "1" { "Yes" } else { "No" }),
                _ => escape(raw),
            };
            if value.is_empty() {
                let _ = write!(out, "<em>{}</em>", p.t("none"));
            } else {
                out.push_str(&value)
            }
        }
        out.push_str("</td>");
    }

    pub(super) fn grid(&self, out: &mut String, grid: Grid) {
        let p = self.view.page;
        let key = grid.kind();
        let inline = if grid.inline() { " data-inline" } else { "" };
        let header = if grid == Grid::Tag {
            "named"
        } else {
            "anonymous"
        };
        let wrapper = match grid {
            Grid::Host => "static_leases",
            Grid::Boot => "pxe",
            Grid::Boot6 => "pxe6",
            Grid::Relay => "relays",
            Grid::Tag => "tags",
            Grid::Match => "settags",
            Grid::Vendor => "vc",
            Grid::User => "uc",
        };
        let help = help(p, key, "");
        let description = if grid == Grid::Host {
            format!(
                r#"<details class="lease-help"><summary>{}</summary>{help}</details>"#,
                p.label("Static Leases", "静态租约")
            )
        } else {
            help
        };
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-name="__{wrapper}__" data-widget="CBI.ContainerValue"><div id="cbi-dhcp-{key}" class="cbi-section cbi-tblsection" data-grid="{key}" data-kind="{key}"{inline}><div class="cbi-section-descr">{description}</div><table class="table cbi-section-table"><thead class="thead cbi-section-thead"><tr class="tr cbi-section-table-titles {header}">"#
        );
        if grid == Grid::Tag {
            let _ = write!(
                out,
                r#"<th class="th cbi-section-table-cell" data-sortable-row data-name="_name"><button type="button">{}</button></th>"#,
                p.t("Name")
            );
        }
        let columns = grid
            .columns()
            .iter()
            .take(if grid == Grid::Host { 8 } else { usize::MAX });
        let sortable = if grid == Grid::Boot {
            ""
        } else {
            " data-sortable-row"
        };
        for col in columns.clone() {
            let title = p.t(col.title);
            let title = if sortable.is_empty() {
                title
            } else {
                format!(r#"<button type="button">{title}</button>"#)
            };
            let _ = write!(
                out,
                r#"<th class="th cbi-section-table-cell" data-widget="CBI.{}" data-name="{}"{sortable}>{}</th>"#,
                col.cell.widget(),
                col.name,
                title
            );
        }
        out.push_str(r#"<th class="th cbi-section-table-cell cbi-section-actions"></th></tr></thead><tbody>"#);
        let mut empty = true;
        for (i, (sid, row)) in self.config.sections(key).enumerate() {
            empty = false;
            let extra = if !grid.inline() {
                ""
            } else if i % 2 == 0 {
                " cbi-rowstyle-1"
            } else {
                " cbi-rowstyle-2"
            };
            let _ = write!(
                out,
                r#"<tr id="cbi-dhcp-{sid}" class="tr cbi-section-table-row{extra}" data-sid="{sid}" data-section-id="{sid}">"#
            );
            if grid == Grid::Tag {
                let _ = write!(
                    out,
                    r#"<td class="td cbi-value-field cbi-section-table-titles" data-title="{}" data-name="_name" data-raw="{sid}">{sid}</td>"#,
                    p.t("Name")
                );
            }
            for col in columns.clone() {
                self.cell(out, grid, col, sid, row)
            }
            grid_actions(
                p,
                self.view.disabled,
                out,
                (!grid.inline()).then_some(false),
                grid != Grid::Boot,
            )
        }
        if empty {
            let _ = write!(
                out,
                r#"<tr class="tr cbi-section-table-row placeholder"><td class="td"><em>{}</em></td></tr>"#,
                p.t("This section contains no values yet")
            );
        }
        out.push_str(r#"</tbody></table><div class="cbi-section-create cbi-tblsection-create">"#);
        let (add, attrs) = if grid == Grid::Tag {
            let _ = write!(
                out,
                r#"<div><input type="text" class="cbi-section-create-name" data-tag{}></div>"#,
                self.view.disabled
            );
            ("Add tag", " data-new-tag disabled")
        } else {
            ("Add", self.view.disabled)
        };
        let add = p.t(add);
        let _ = write!(
            out,
            r#"<button class="cbi-button cbi-button-add" title="{add}"{attrs}>{add}</button></div></div></div>"#
        );
    }

    pub(super) fn template(&self, out: &mut String, grid: Grid) {
        let p = self.view.page;
        let title = if grid == Grid::Host {
            "Edit static lease"
        } else {
            "Edit PXE/TFTP/BOOTP Host"
        };
        let _ = write!(
            out,
            r#"<template id="{}-edit"><h4>{}</h4><div class="cbi-map"><div class="cbi-section"><div class="cbi-section-node">"#,
            grid.kind(),
            p.t(title)
        );
        for col in grid.columns() {
            let key = col.name;
            let _ = write!(
                out,
                r#"<div class="cbi-value" data-name="{key}" data-widget="CBI.{}"><label class="cbi-value-title">{}</label><div class="cbi-value-field">"#,
                col.cell.widget(),
                p.t(col.title)
            );
            self.widget(out, key, col, &Json::Null);
            let note = help(p, grid.kind(), key);
            if !note.is_empty() {
                let _ = write!(out, r#"<div class="cbi-value-description">{note}</div>"#);
            }
            out.push_str("</div></div>");
        }
        let _ = write!(
            out,
            r#"</div></div></div><div class="button-row"><button class="btn cbi-button">{}</button> <button class="btn cbi-button cbi-button-positive important"{}>{}</button></div></template>"#,
            p.t("Dismiss"),
            self.view.disabled,
            p.t("Save")
        );
    }
}
