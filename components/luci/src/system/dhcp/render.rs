use super::super::{
    instances::{View, add_instance, container, tab},
    render::{message_set, ordered_actions},
};
use super::{
    Config, Context, Grid, Json, Page, enabled,
    fields::{DNSMASQ, ODHCPD},
    help::help,
    members, string,
    tables::Editor,
    text, values,
};
use crate::page::escape;
use std::fmt::Write as _;
use std::net::Ipv4Addr;

const MESSAGES: &[&str] = &[
    "%d invalid field(s)",
    "valid UCI identifier",
    "This section already exists",
    "Name already exists.",
    "Choose a unique name.",
    "non-empty value",
    "Invalid input value",
    "valid IPv4 address",
    "valid IP address",
    "value between 0 and 65535",
    "hexadecimal encoded value",
    "maximum one \"%\"",
    "DUID with an even number (20 to 260) of hexadecimal characters",
    "IAID of 1 to 8 hexadecimal characters",
    "Expecting a valid MAC address, optionally including wildcards",
    "; invalid MAC: ",
    "Reserved tag",
    "The IP address is outside of any DHCP pool address range",
    "One of hostname or MAC address must be specified!",
    "The MAC address %h is already used by another static lease in the same DHCP pool",
    "The IP address %h is already used by another static lease",
    "Both \"Relay from\" and \"Relay to address\" must be specified.",
    "Expected port number.",
    "Address families of \"Relay from\" and \"Relay to address\" must match.",
    "There are no active leases",
    "unlimited",
    "expired",
    "Unknown",
    "Remaining time",
    "Lease time",
];

pub(super) struct Hints {
    pub hosts: Json,
    pub duids: Json,
    pub vendors: Json,
    pub features: Json,
}

impl Hints {
    pub(super) fn vendor(&self, mac: &str) -> Option<&str> {
        text(self.vendors.get(&mac.to_ascii_lowercase())?, "vendor").filter(|v| !v.is_empty())
    }

    // Only send the display hints needed to combine subsequent lease polls.
    // DHCPv4 never substitutes an alias for an absent client hostname.
    fn names(&self) -> Json {
        let mut names = Vec::new();
        for (mac, row) in members(&self.hosts) {
            let name = text(row, "name").unwrap_or_default();
            let ip = ["ipaddrs", "ipv4", "ip6addrs", "ipv6"]
                .into_iter()
                .find_map(|k| values(row, k).first().copied())
                .unwrap_or_default();
            names.push((
                mac.to_owned(),
                Json::Array(vec![
                    string(name),
                    string(ip),
                    string(self.vendor(mac).unwrap_or_default()),
                ]),
            ));
        }
        Json::Object(names)
    }
}

// This interval describes the configured allocation range, not the entire
// subnet used to validate a reservation. Never infer a missing live prefix.
fn interval(row: &Json, address: (&str, u8)) -> Option<(Ipv4Addr, Ipv4Addr)> {
    let (ip, bits) = address;
    let bits = match text(row, "netmask").filter(|s| !s.is_empty()) {
        Some(mask) => super::super::check::interfaces::prefix(mask)?,
        None => bits,
    };
    if !(1..=32).contains(&bits) {
        return None;
    }
    let mask = u32::MAX << (32 - bits);
    let base = ip.parse::<Ipv4Addr>().ok()?.to_bits() & mask;
    let start = text(row, "start")?;
    let first = match start.parse::<Ipv4Addr>() {
        Ok(v) => v.to_bits(),
        Err(_) => base.checked_add(start.parse::<u32>().ok()?)?,
    };
    let count = text(row, "limit")?.parse::<u32>().ok()?;
    let last = first.checked_add(count.checked_sub(1)?)?;
    (first & mask == base && last & mask == base).then_some((first.into(), last.into()))
}

fn ledger(out: &mut String, view: &View, cfg: &Config) {
    let p = view.page;
    let title = p.label("DHCP ledger", "DHCP 台账");
    let filter = p.label("Address type", "地址类别");
    let _ = write!(
        out,
        r#"<section id="lease-ledger" aria-labelledby="ledger-title"><header><h3 id="ledger-title">{title}</h3><select aria-label="{filter}">"#
    );
    for (value, en, zh) in [
        ("", "All types", "全部类别"),
        ("static", "Reserved", "静态保留"),
        ("dynamic", "Dynamic lease", "动态租约"),
        ("conflict", "Conflict", "冲突"),
    ] {
        let _ = write!(
            out,
            r#"<option value="{value}">{}</option>"#,
            p.label(en, zh)
        );
    }
    out.push_str("</select></header>");
    for (_, row) in cfg.sections("dhcp") {
        if text(row, "ignore") == Some("1") || text(row, "dhcpv4") == Some("disabled") {
            continue;
        }
        let Some(name) = text(row, "interface").filter(|s| !s.is_empty()) else {
            continue;
        };
        let range = view
            .networks
            .links
            .first_ipv4(name)
            .and_then(|ip| interval(row, ip))
            .map_or_else(|| p.t("Unknown"), |(a, b)| format!("{a} – {b}"));
        let lease = text(row, "leasetime")
            .filter(|s| !s.is_empty())
            .map_or_else(|| p.t("Unknown"), escape);
        let _ = write!(
            out,
            r#"<p class="lease-pool">{} {} {range} / {} {lease}</p>"#,
            escape(&name.to_ascii_uppercase()),
            p.label("pool", "地址池"),
            p.label("lease", "租期")
        );
    }
    let _ = write!(
        out,
        r#"<p data-collecting role="status">{}</p><p data-unavailable role="status" hidden>{}</p><div id="ledger-entries"></div><p data-empty hidden>{}</p><button type="button" aria-expanded="false" aria-controls="ledger-entries" hidden><span>{} <b></b></span><span>{}</span></button></section>"#,
        p.t("Collecting data..."),
        p.label(
            "IPv4 leases unavailable. Showing reservations only.",
            "无法获取 IPv4 租约，仅显示静态保留。"
        ),
        p.label("No matching addresses", "无匹配地址"),
        p.label("All", "全部"),
        p.label("Show less", "收起")
    );
}

fn status(out: &mut String, page: &Page, hints: &Hints, v6: bool) {
    let (suffix, family, title) = if v6 {
        ("6", "dhcpv6", "Active DHCPv6 Leases")
    } else {
        ("", "dhcpv4", "Active DHCPv4 Leases")
    };
    let iface = hints
        .features
        .get("odhcpd")
        .is_some_and(|s| enabled(s, family));
    let mut columns = Vec::new();
    if iface {
        columns.push("Interface")
    }
    columns.push("Hostname");
    if v6 {
        columns.push("IPv6 addresses")
    } else {
        columns.extend(["IPv4 address", "MAC address"])
    }
    columns.extend(["DUID", "IAID", "Remaining time"]);
    let _ = write!(
        out,
        r#"<div class="cbi-value" data-name="__status{suffix}__"><h4>{}</h4><table id="lease{suffix}_status_table" class="table" data-leases="{family}" data-interface="{iface}"><tr class="tr table-titles">"#,
        page.t(title)
    );
    for title in columns {
        let _ = write!(
            out,
            r#"<th class="th" data-sortable-row="true"><button type="button">{}</button></th>"#,
            page.t(title)
        );
    }
    let _ = write!(
        out,
        r#"</tr><tr class="tr placeholder"><td class="td"><em>{}</em></td></tr></table></div>"#,
        page.t("Collecting data...")
    );
}

const TAGS: [(&str, &str, Grid); 4] = [
    ("matchtags", "Match Tags", Grid::Tag),
    ("settags", "Set Tags", Grid::Match),
    ("vc", "VC", Grid::Vendor),
    ("uc", "UC", Grid::User),
];

impl Editor<'_> {
    fn tags(&self, out: &mut String, sid: &str) {
        let p = self.view.page;
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-name="__tagsparent__" data-widget="CBI.ContainerValue"><div class="cbi-section" id="cbi-dhcp-__tagsparent__"><ul class="cbi-tabmenu" data-book="tags-{sid}">"#
        );
        for (key, label, _) in TAGS {
            tab(out, key, &p.t(label), true)
        }
        out.push_str(r#"</ul><div class="cbi-section-node cbi-section-node-tabbed" data-initialized="true">"#);
        for (key, label, kind) in TAGS {
            container(out, "__tagsparent__", key, &p.t(label));
            self.grid(out, kind);
            out.push_str("</div>");
        }
        out.push_str("</div></div></div>");
    }

    fn servers(&self, out: &mut String, kind: &'static str) {
        let r = self.view;
        let p = r.page;
        let dns = kind == "dnsmasq";
        let tabs = if dns { DNSMASQ } else { ODHCPD };
        let label = |key: &str| p.t(key).replace("&amp;amp;", "&amp;");
        let multiple = dns && self.config.sections(kind).count() > 1;
        for (idx, (sid, row)) in self.config.sections(kind).enumerate() {
            if multiple {
                r.instance(out, sid, row, idx)
            }
            let _ = write!(out, r#"<ul class="cbi-tabmenu" data-book="{sid}">"#);
            for t in tabs {
                tab(out, t.name, &label(t.title), true)
            }
            let _ = write!(
                out,
                r#"</ul><div id="cbi-dhcp-{sid}" class="cbi-section-node cbi-section-node-tabbed" data-section-id="{sid}" data-instance="{sid}" data-kind="{kind}" data-initialized="true">"#
            );
            for t in tabs {
                container(out, sid, t.name, &label(t.title));
                if !dns && t.name == "general" {
                    let _ = write!(
                        out,
                        r#"<div class="cbi-tab-descr">{}</div>"#,
                        help(p, "odhcpd:general", "")
                    );
                }
                for f in t.fields {
                    let mut title = p.t(f.title);
                    if f.name == "readethers" {
                        title = title.replace("%s", "<code>/etc/ethers</code>")
                    }
                    if f.name == "maindhcp" && self.config.no_odhcpd_v4 {
                        let mut field_view = View { ..*r };
                        if !self.config.can_set_main_dhcp(row) {
                            field_view.disabled = " disabled";
                        }
                        let hint = p.label(
                            "This build of odhcpd cannot serve DHCPv4. Keep this option off to use dnsmasq.",
                            "当前 odhcpd 不支持 DHCPv4。请关闭此选项以使用 dnsmasq。",
                        );
                        field_view.field(out, sid, row, f, title, hint.into());
                    } else {
                        r.field(out, sid, row, f, title, help(p, kind, f.name));
                    }
                }
                match t.name {
                    "relay" => self.grid(out, Grid::Relay),
                    "tagsparent" => self.tags(out, sid),
                    "pxe_tftp" => self.grid(out, Grid::Boot),
                    "pxe6" => self.grid(out, Grid::Boot6),
                    _ => (),
                }
                out.push_str("</div>");
            }
            out.push_str("</div>");
        }
        if dns {
            add_instance(out, p, r.disabled)
        } else if self.config.sections(kind).next().is_none() {
            let _ = write!(
                out,
                "<em>{}</em>",
                p.t("This section contains no values yet")
            );
        }
    }
}

pub(super) fn view(
    view: &View,
    config: &Config,
    ctx: &Context,
    hints: &Hints,
    token: &str,
) -> String {
    let r = Editor {
        view,
        config,
        hints,
    };
    let p = view.page;
    let pools = Json::Array(
        ctx.pools
            .iter()
            .map(|(ip, bits)| Json::Array(vec![string(ip), Json::Int((*bits).into())]))
            .collect(),
    );
    let names = Json::Array(ctx.names.iter().map(string).collect());
    let mut out = format!(
        r#"<div id="view" data-dhcp data-token="{}" data-before="{}" data-values="{}" data-messages="{}" data-pools="{}" data-names="{}" data-hints="{}"><div id="cbi-dhcp" class="cbi-map"><h2 name="content">{}</h2><ul class="cbi-tabmenu" data-book="dhcp">"#,
        escape(token),
        config.revision(),
        escape(&r.projection().to_compact()),
        message_set(p, MESSAGES),
        escape(&pools.to_compact()),
        escape(&names.to_compact()),
        escape(&hints.names().to_compact()),
        p.t("DHCP")
    );
    let sections = [
        ("__leases__", "Leases", true),
        ("dnsmasq", "dnsmasq", config.dnsmasq),
        ("odhcpd", "odhcpd", config.odhcpd),
    ];
    for (key, title, visible) in sections {
        if visible {
            tab(&mut out, key, &p.t(title), true)
        }
    }
    out.push_str(r#"</ul><div class="cbi-map-tabbed">"#);
    for (key, title, visible) in sections {
        if !visible {
            continue;
        }
        let _ = write!(
            out,
            r#"<div id="cbi-dhcp-{key}" class="cbi-section" data-tab="{key}" data-tab-title="{}" data-tab-active="false">"#,
            p.t(title)
        );
        if key == "__leases__" {
            out.push_str(r#"<div class="cbi-section-node" data-section-id="__leases__">"#);
            ledger(&mut out, view, config);
            r.grid(&mut out, Grid::Host);
            status(&mut out, p, hints, false);
            if config.odhcpd
                || hints
                    .features
                    .get("dnsmasq")
                    .is_some_and(|s| enabled(s, "dhcpv6"))
            {
                status(&mut out, p, hints, true)
            }
            out.push_str("</div>");
        } else {
            r.servers(&mut out, key)
        }
        out.push_str("</div>");
    }
    out.push_str("</div></div>");
    ordered_actions(p, view.disabled, &mut out);
    r.template(&mut out, Grid::Host);
    if config.visible(Grid::Boot) {
        r.template(&mut out, Grid::Boot)
    }
    out.push_str("</div>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;

    #[test]
    fn allocation_range_stays_in_the_reported_subnet() {
        let row = parse(r#"{"start":"100","limit":"150"}"#).unwrap();
        let (start, end) = interval(&row, ("192.0.2.10", 24)).unwrap();
        assert_eq!(
            (start.octets(), end.octets()),
            ([192, 0, 2, 100], [192, 0, 2, 249])
        );
        for bits in [0, 25, 32, 33] {
            assert!(interval(&row, ("192.0.2.10", bits)).is_none());
        }
        let row =
            parse(r#"{"start":"192.0.2.97","limit":"2","netmask":"255.255.255.224"}"#).unwrap();
        assert!(interval(&row, ("192.0.2.10", 24)).is_none());
        assert_eq!(
            interval(&row, ("192.0.2.123", 24)).unwrap().1.octets(),
            [192, 0, 2, 98]
        );
        for raw in [
            r#"{"start":"2","limit":"0"}"#,
            r#"{"start":"4294967295","limit":"2"}"#,
            r#"{"start":"10"}"#,
        ] {
            assert!(interval(&parse(raw).unwrap(), ("203.0.113.1", 24)).is_none());
        }
    }
}
