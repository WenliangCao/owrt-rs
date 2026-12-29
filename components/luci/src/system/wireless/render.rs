use super::super::render::{message_set, save_actions};
use super::{Config, Page, display, escape, state::Radio};
use std::{collections::BTreeMap, fmt::Write as _};

fn disabled(enabled: bool) -> &'static str {
    if enabled { "" } else { " disabled" }
}

enum Kind {
    Radio,
    Interface { off: bool, count: usize },
}
struct Row<'a> {
    id: &'a str,
    kind: Kind,
    cells: (String, String),
}
impl Row<'_> {
    fn append(self, p: &Page, out: &mut String, write: bool) {
        let id = escape(self.id);
        let (badge, body) = self.cells;
        let pending = if matches!(self.kind, Kind::Interface { count: 1.., .. }) {
            " data-edited"
        } else {
            ""
        };
        let _ = write!(
            out,
            r#"<tr id="cbi-wireless-{id}" class="tr cbi-section-table-row" data-sid="{id}" data-section-id="{id}"{pending}><td class="td cbi-value-field" data-name="_badge" data-widget="CBI.DummyValue"><div class="center">{badge}</div></td><td class="td cbi-value-field" data-name="_stat" data-widget="CBI.DummyValue">{body}</td><td class="td middle cbi-section-actions"><div>"#
        );
        let buttons = match self.kind {
            Kind::Radio => [
                ("restart", "neutral", "Restart radio interface", "Restart"),
                ("scan", "action important", "Find and join network", "Scan"),
                ("add", "add", "Provide new network", "Add"),
            ],
            Kind::Interface { off, .. } => [
                (
                    "toggle",
                    "neutral enable-disable",
                    if off {
                        "Enable this network"
                    } else {
                        "Disable this network"
                    },
                    if off { "Enable" } else { "Disable" },
                ),
                ("edit", "action important", "Edit this network", "Edit"),
                ("remove", "negative remove", "Delete this network", "Remove"),
            ],
        };
        for (op, style, title, label) in buttons {
            let _ = write!(
                out,
                r#"<button class="cbi-button cbi-button-{style}" title="{}" data-op="{op}"{}>{}</button>"#,
                p.t(title),
                disabled(write || op == "edit"),
                p.t(label)
            );
        }
        out.push_str("</div></td></tr>");
    }
}

fn migration(p: &Page, out: &mut String, write: bool) {
    let note=p.t(r#"Upon pressing "Continue", anonymous "wifi-iface" sections will be assigned with a name in the form <em>wifinet#</em> and the network will be restarted to apply the updated configuration."#)
        .replace("&lt;em&gt;","<em>").replace("&lt;/em&gt;","</em>");
    let _ = write!(
        out,
        r#"<div hidden><div class="modal wireless-migration" role="dialog" aria-modal="true"><h4>{}</h4><p>{}</p><p>{note}</p><div class="right"><button class="btn cbi-button-action important" data-op="migrate"{}>{}</button></div></div></div>"#,
        p.t("Wireless configuration migration"),
        p.t(
            "The existing wireless configuration needs to be changed for LuCI to function properly."
        ),
        disabled(write),
        p.t("Continue")
    );
}

pub(super) struct View<'a> {
    pub page: &'a Page<'a>,
    pub cfg: &'a Config,
    pub token: &'a str,
    pub write: bool,
    pub counts: &'a BTreeMap<String, usize>,
}

impl View<'_> {
    pub fn render(&self, radios: &[Radio], stations: &str, summary: &str) -> String {
        let p = self.page;
        let labels: &[&str] = &[
            "Device is restarting…",
            "Stop refresh",
            "Start refresh",
            "The network name is already used",
            "valid UCI identifier",
            "valid MAC address",
            "valid hexadecimal WPA key",
            "key between 8 and 63 characters",
            "valid hexadecimal WEP key",
            "key with either 5 or 13 characters",
            "non-empty value",
            "%d invalid field(s)",
            "valid string",
            "Use ISO/IEC 3166 alpha2 country codes.",
            "valid integer",
            "positive integer",
            "valid interface name",
            "valid port number",
            "valid hexadecimal value",
            "Workaround mode can only be used when acting as an access point.",
            "Unsupported encryption",
            "This authentication type is not applicable to the selected EAP method.",
            "This option cannot be used because the ca-bundle package is not installed.",
        ];
        let messages = message_set(p, &[labels, super::super::files::LABELS].concat());
        let mut out = format!(
            r#"<div id="view" data-wireless data-token="{}" data-before="{}" data-messages="{messages}">"#,
            escape(self.token),
            self.cfg.revision()
        );
        if self.cfg.needs_migration() {
            migration(p, &mut out, self.write);
        } else {
            let _ = write!(
                out,
                r#"<div id="radio-metrics" class="view-card">{summary}</div><div id="cbi-wireless" class="cbi-map"><div id="cbi-wireless-wifi-device" class="cbi-section cbi-tblsection"><h3>{}</h3><table class="table cbi-section-table"><tbody class="tbody cbi-section-tbody">"#,
                p.t("Wireless Overview")
            );
            if radios.is_empty() {
                let _ = write!(
                    out,
                    r#"<tr class="tr placeholder"><td class="td">{}</td></tr>"#,
                    p.t("No information available")
                );
            }
            for r in radios {
                Row {
                    id: r.id,
                    kind: Kind::Radio,
                    cells: display::radio(p, r),
                }
                .append(p, &mut out, self.write);
                for net in &r.nets {
                    let count = self.counts.get(net.id).copied().unwrap_or_default();
                    Row {
                        id: net.id,
                        kind: Kind::Interface {
                            off: net.disabled,
                            count,
                        },
                        cells: display::network(p, net, count),
                    }
                    .append(p, &mut out, self.write);
                }
            }
            let _ = write!(
                out,
                r#"</tbody></table></div></div><div class="cbi-section view-card"><h3>{}</h3><div id="station-filters" role="group" aria-label="{}" hidden>"#,
                p.t("Associated Stations"),
                p.label("Filter associated stations", "无线终端频段筛选")
            );
            for (key, title) in [
                ("all", p.label("All", "全部")),
                ("5", "5 GHz"),
                ("2.4", "2.4 GHz"),
                ("6", "6 GHz"),
                ("weak", p.label("Weak signal", "弱信号")),
            ] {
                let _ = write!(
                    out,
                    r#"<button type="button" data-station-filter="{key}" aria-pressed="{}" aria-controls="wifi_assoclist_table">{title} <span></span></button>"#,
                    key == "all"
                );
            }
            let _ = write!(
                out,
                r#"</div><table class="table assoclist" id="wifi_assoclist_table">{stations}</table><p id="station-empty" class="empty-state" role="status" hidden>{}</p></div>"#,
                p.label("No matching stations", "没有符合条件的终端")
            );
            super::scan::template(p, &mut out);
        }
        save_actions(p, disabled(self.write), &mut out);
        out += "</div></div>";
        out
    }
}
