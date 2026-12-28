use super::super::{
    render::{actions, message_set},
    values,
};
use super::{Delivery, Live, Migration, Packages, Page, devices, display, escape, globals, text};
use std::{collections::BTreeMap, fmt::Write as _};

fn disabled(enabled: bool) -> &'static str {
    if enabled { "" } else { " disabled" }
}

pub(super) fn empty(out: &mut String, p: &Page) {
    let _ = write!(
        out,
        r#"<tr class="tr cbi-section-table-row placeholder"><td class="td"><em>{}</em></td></tr>"#,
        p.t("This section contains no values yet")
    );
}

pub(super) fn add(out: &mut String, p: &Page, op: &str, title: &str, can_write: bool) {
    let title = p.t(title);
    let _ = write!(
        out,
        r#"<div class="cbi-section-create cbi-tblsection-create"><button class="cbi-button cbi-button-add" title="{title}" data-action="{op}"{}>{title}</button></div>"#,
        disabled(can_write)
    );
}

pub(super) struct View<'a> {
    pub page: &'a Page<'a>,
    pub live: &'a Live,
    pub cfg: &'a Packages,
    pub can_write: bool,
    pub counts: &'a BTreeMap<String, usize>,
    pub multipath: bool,
}

impl View<'_> {
    fn table(&self, out: &mut String) {
        let p = self.page;
        out.push_str(
            r#"<table class="table cbi-section-table" aria-labelledby="net-interface-title"><tbody class="tbody cbi-section-tbody">"#,
        );
        let networks = self.live.interfaces(&self.cfg.network);
        if networks.is_empty() {
            empty(out, p)
        }
        for net in networks {
            let zone = self
                .cfg
                .firewall
                .iter()
                .find(|(_, z)| {
                    text(z, ".type") == Some("zone") && values(z, "network").contains(&net.name)
                })
                .and_then(|(_, z)| text(z, "name"));
            let count = self.counts.get(net.name).copied().unwrap_or(0);
            let heading = display::heading(p, net.name, zone);
            let (tile, summary) = display::summary(p, self.live, &self.cfg.network, &net, count);
            let id = escape(net.name);
            let pending = if count > 0 { " data-edited" } else { "" };
            let _ = write!(
                out,
                r#"<tr id="cbi-network-{id}" class="tr cbi-section-table-row view-card" data-sid="{id}" data-section-id="{id}"{pending}><td class="td cbi-value-field" data-name="_ifacebox" data-widget="CBI.DummyValue"><div class="ifacebox">{heading}{tile}</div></td><td class="td cbi-value-field" data-name="_ifacestat" data-widget="CBI.DummyValue"><div id="{id}-ifc-description">{summary}</div></td><td class="td cbi-section-table-cell nowrap cbi-section-actions"><div>"#
            );
            for (op, style, title, label, enabled) in [
                (
                    "restart",
                    "cbi-button cbi-button-neutral reconnect",
                    "Reconnect this interface",
                    "Restart",
                    self.can_write && net.state.restart(),
                ),
                (
                    "stop",
                    "cbi-button cbi-button-neutral down",
                    "Shutdown this interface",
                    "Stop",
                    self.can_write && net.state.stop(),
                ),
                (
                    "interface-edit",
                    "btn cbi-button cbi-button-edit",
                    "Edit",
                    "Edit",
                    net.state.editable() && net.proto.is_some(),
                ),
                (
                    "interface-remove",
                    "btn cbi-button cbi-button-remove",
                    "Delete",
                    "Delete",
                    net.state.editable(),
                ),
            ] {
                // GridSection renders the remove affordance for read-only
                // users. Preserve it, but skip the known-denied write.
                let state = if op == "interface-remove" && enabled && !self.can_write {
                    r#" aria-disabled="true""#
                } else {
                    disabled(enabled)
                };
                let _ = write!(
                    out,
                    r#"<button class="{style}" title="{}" data-action="{op}"{state}>{}</button>"#,
                    p.t(title),
                    p.t(label)
                );
            }
            out.push_str("</div></td></tr>");
        }
        out.push_str("</tbody></table>");
        add(
            out,
            p,
            "interface-add",
            "Add new interface...",
            self.can_write,
        );
    }

    fn migration(&self, out: &mut String, kind: Migration) {
        let p = self.page;
        let (title, warning) = match kind {
            Migration::Bridges => (
                "Network bridge configuration migration",
                r#"Upon pressing "Continue", bridges configuration will be updated and the network will be restarted to apply the updated configuration."#,
            ),
            Migration::Names => (
                "Network ifname configuration migration",
                r#"Upon pressing "Continue", ifname options will get renamed and the network will be restarted to apply the updated configuration."#,
            ),
        };
        let _=write!(out,r#"<div hidden data-migration><div class="modal interface-migration" role="dialog" aria-modal="true"><h4>{}</h4><p>{}</p><p>{}</p><div class="right"><button class="btn cbi-button-action important" data-op="migrate"{}>{}</button></div></div></div>"#,
            p.t(title),p.t("The existing network configuration needs to be changed for LuCI to function properly."),p.t(warning),disabled(self.can_write),p.t("Continue"));
    }

    fn opening(p: &Page, token: &str, revision: &str, delivery: Delivery) -> String {
        let mut out = format!(
            r#"<div id="view" data-interfaces data-token="{}" data-before="{}""#,
            escape(token),
            escape(revision)
        );
        // update_form validates the token, copies data-before and moves
        // the children. The editor and its original labels stay mounted.
        if delivery == Delivery::Readback {
            out.push('>');
            return out;
        }
        let messages = message_set(
            p,
            &[
                "Interface is reconnecting...",
                "Interface is starting...",
                "Interface is shutting down...",
                "Disconnect",
                "Cancel",
                "Confirm disconnect",
                r#"You appear to be currently connected to the device via the "%h" interface. Do you really want to shut down the interface?"#,
                "Invalid DHCP lease time format. Use integer values optionally followed by s, m, h, d, or w.",
                "value between %f and %f",
                "valid IPv6 CIDR",
                "hexadecimal key",
                "valid value",
                "valid string",
                "valid IPv4 address",
                "valid IPv6 address",
                "valid IP address",
                "valid IPv4 CIDR",
                "valid device name",
                "valid MAC address",
                "valid IPv6 host id",
                "valid UCI identifier",
                "value smaller or equal to %d",
                "value greater or equal to %d",
                "non-empty value",
                "%d invalid field(s)",
                "Expecting a hexadecimal assignment hint",
                "The interface name is too long",
                "The interface name is already used",
                "The gateway address must not be a local IP address",
            ],
        );
        let _ = write!(out, r#" data-messages="{messages}">"#);
        out
    }

    pub fn render(&self, token: &str, delivery: Delivery) -> String {
        let p = self.page;
        let mut out = Self::opening(p, token, &self.cfg.revision(), delivery);
        if let Some(kind) = Migration::required(&self.cfg.network) {
            self.migration(&mut out, kind);
        } else {
            let tabs = [
                ("interface", "Interfaces"),
                ("device", "Devices"),
                ("globals", "Global network options"),
            ];
            out.push_str(r#"<div id="cbi-network" class="cbi-map"><ul class="cbi-tabmenu">"#);
            for (name, title) in tabs {
                let style = if name == "interface" {
                    "cbi-tab"
                } else {
                    "cbi-tab-disabled"
                };
                let _ = write!(
                    out,
                    r##"<li class="{style}" data-tab="{name}"><a href="#" aria-current="{}">{}</a></li>"##,
                    name == "interface",
                    p.t(title)
                );
            }
            out.push_str(r#"</ul><div class="cbi-map-tabbed" data-initialized="true">"#);
            for (name, title) in tabs {
                let table = if name == "globals" {
                    ""
                } else {
                    " cbi-tblsection"
                };
                let active = if name == "interface" {
                    r#" data-tab-active="true""#
                } else {
                    ""
                };
                let title = p.t(title);
                let _ = write!(
                    out,
                    r#"<div id="cbi-network-{name}" class="cbi-section{table}" data-tab="{name}" data-tab-title="{title}"{active}><h3 id="net-{name}-title">{title}</h3>"#
                );
                match name {
                    "interface" => self.table(&mut out),
                    "device" => devices::table(&mut out, p, self.cfg, self.live, self.can_write),
                    _ => globals::render(
                        &mut out,
                        p,
                        &self.cfg.network,
                        self.multipath,
                        disabled(self.can_write),
                    ),
                }
                out.push_str("</div>");
            }
            out.push_str("</div></div>");
        }
        actions(p, disabled(self.can_write), &mut out);
        out.push_str("</div>");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Theme, i18n::Catalog};

    #[test]
    fn only_editor_activation_pays_for_the_message_table() {
        let page = Page {
            requested_path: super::super::PATH,
            lang: &Catalog::read(String::new()),
            theme: Theme::Auto,
            host: "router",
            recovery: false,
        };
        let initial = View::opening(&page, "left&right", "1<2", Delivery::Document);
        let update = View::opening(&page, "left&right", "1<2", Delivery::Readback);
        assert_eq!(
            update,
            r#"<div id="view" data-interfaces data-token="left&amp;right" data-before="1&lt;2">"#
        );
        let (prefix, messages) = initial.split_once(" data-messages=\"").unwrap();
        assert_eq!(prefix, update.strip_suffix('>').unwrap());
        assert!(messages.ends_with("\">"));
        assert!(messages.contains("Save error") && messages.contains("valid IPv6 CIDR"));
        // Frozen English attribute, including separator and quotes.
        assert_eq!(initial.len() - update.len(), 3130);
    }
}
