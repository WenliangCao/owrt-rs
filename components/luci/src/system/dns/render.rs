//! The tab structure and controls come from the installed theme. Values
//! stay outside trusted markup, including the previews of binary records.
use super::super::{
    instances::{View, add_instance, container, tab},
    render::{message_set, ordered_actions},
};
use super::{
    Bindings, Config, Json, Page, Record, TABS,
    help::{copy, help},
    records,
};
use crate::page::escape;
use std::fmt::Write as _;

const MESSAGES: &[&str] = &[
    "valid IP address",
    "valid IPv4 address",
    "valid IPv6 address",
    "value between 0 and 10000",
    "value between 0 and 65535",
    "non-empty value",
    "valid UCI identifier",
    "This section already exists",
    "Invalid input value",
];

pub(super) fn view(
    p: &Page,
    c: &Config,
    token: &str,
    write: bool,
    networks: &Bindings,
    sets: Option<&Json>,
    hints: &Json,
) -> String {
    let disabled = if write { "" } else { " disabled" };
    let r = View {
        page: p,
        disabled,
        networks,
    };
    let mut out = format!(
        r#"<div id="view" data-dns data-token="{}" data-before="{}" data-values="{}" data-messages="{}"><div id="cbi-dhcp" class="cbi-map"><h2 name="content">{}</h2><div id="cbi-dhcp-dnsmasq" class="cbi-section">"#,
        escape(token),
        c.revision(),
        escape(&records::projection(c).to_compact()),
        message_set(p, MESSAGES),
        p.t("DNS")
    );
    let multiple = c.instances().count() > 1;
    let label = |title| p.t(title).replace("&amp;amp;", "&amp;");
    for (i, (sid, row)) in c.instances().enumerate() {
        if multiple {
            r.instance(&mut out, sid, row, i)
        }
        let _ = write!(out, r#"<ul class="cbi-tabmenu" data-book="{sid}">"#);
        for t in TABS {
            tab(
                &mut out,
                t.name,
                &label(t.title),
                t.name != "dnssecopt" || c.dnssec,
            )
        }
        let _ = write!(
            out,
            r#"</ul><div id="cbi-dhcp-{sid}" class="cbi-section-node cbi-section-node-tabbed" data-section-id="{sid}" data-instance="{sid}" data-kind="dnsmasq" data-initialized="true">"#
        );
        for t in TABS {
            container(&mut out, sid, t.name, &label(t.title));
            match t.name {
                "dnsrecords" => r.records(&mut out, c, sid),
                "ipsets" => {
                    if c.no_sets {
                        let _ = write!(out, r#"<p role="status" class="alert-message warning">{}</p>"#,
                            p.label(
                                "This build of dnsmasq cannot populate IP sets. Saved mappings require ipset or nftset support.",
                                "当前 dnsmasq 不支持 ipset 或 nftset。可以保存映射，但解析结果不会写入 IP 集。",
                            ));
                    }
                    r.grid(&mut out, c, Record::Set);
                }
                "dnssecopt" if !c.dnssec => (),
                _ => {
                    for f in t.fields {
                        r.field(&mut out, sid, row, f, copy(p, f.title), help(p, f.name))
                    }
                }
            }
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }
    add_instance(&mut out, p, disabled);
    out.push_str("</div></div>");
    ordered_actions(p, disabled, &mut out);
    for kind in [Record::Host, Record::Raw, Record::Set] {
        r.template(&mut out, kind, sets, hints)
    }
    out.push_str("</div>");
    out
}
