//! Submitted device names are never used as ubus object paths. Resolve
//! the current object from netifd and recheck the association on action.
use super::super::values;
use super::{
    Json, Page, Rows, Session, Status, display, escape, flag,
    state::{Network, Radio},
    string, text,
};
use crate::{
    bus::Bus,
    overview::{fetch, num, zone_style},
};
use std::fmt::Write as _;

fn host(hints: &Json, address: &str) -> String {
    let Some(row) = hints.get(address) else {
        return "?".into();
    };
    let first = |key, old| {
        values(row, key)
            .first()
            .copied()
            .or_else(|| values(row, old).first().copied())
    };
    let v4 = first("ipaddrs", "ipv4");
    let v6 = first("ip6addrs", "ipv6");
    if let Some(name) = text(row, "name").filter(|s| !s.is_empty()) {
        let ips = [v4, v6]
            .into_iter()
            .flatten()
            .map(escape)
            .collect::<Vec<_>>();
        if ips.is_empty() {
            return escape(name);
        }
        format!(
            r#"{} <span class="hide-xs">({})</span>"#,
            escape(name),
            ips.join(", ")
        )
    } else {
        escape(v4.or(v6).unwrap_or("?"))
    }
}

fn rate(p: &Page, r: &Json) -> String {
    let val = |k: &str| num(r, k).unwrap_or(0);
    let mut out = format!(
        "{}\u{a0}{}, {}\u{a0}{}",
        val("rate") as f64 / 1000.0,
        p.t("Mbit/s"),
        val("mhz"),
        p.t("MHz")
    );
    let mut add = |label: &str, key: &str, always: bool| {
        if always || val(key) != 0 {
            let _ = write!(out, ", {label}\u{a0}{}", val(key));
        }
    };
    let ht = flag(r, "ht");
    let vht = flag(r, "vht");
    if ht || vht {
        if vht {
            add("VHT-MCS", "mcs", true)
        }
        add("VHT-NSS", "nss", false);
        if ht {
            add("MCS", "mcs", true)
        }
    }
    if (ht || vht) && flag(r, "short_gi") {
        out += ", ";
        out += &p.t("Short GI").replace(' ', "\u{a0}");
    }
    for (mode, prefix, gi, dcm) in [
        ("he", "HE", "he_gi", "he_dcm"),
        ("eht", "EHT", "eht_gi", "eht_dcm"),
    ] {
        if flag(r, mode) {
            for (suffix, key) in [("MCS", "mcs"), ("NSS", "nss"), ("GI", gi), ("DCM", dcm)] {
                if key == "mcs" || val(key) != 0 {
                    let _ = write!(out, ", {prefix}-{suffix}\u{a0}{}", val(key));
                }
            }
        }
    }
    out
}

fn vlan_badge(v: &Json, firewall: &Rows) -> String {
    let Some(cfg) = v.get("config") else {
        return String::new();
    };
    let id = num(cfg, "vid").unwrap_or(0).to_string();
    let mut label = format!("vlan {id}");
    if let Some(name) = text(cfg, "name").filter(|n| !n.is_empty() && *n != id) {
        let _ = write!(label, " ({})", escape(name));
    }
    let zone = values(cfg, "network")
        .first()
        .and_then(|network| {
            firewall
                .iter()
                .filter(|(_, v)| {
                    text(v, ".type") == Some("zone") && values(v, "network").contains(network)
                })
                .filter_map(|(_, v)| text(v, "name"))
                .last()
        })
        .unwrap_or("");
    format!(
        r#"<div class="zonebadge" title="{label}" style="{}">{label}</div>"#,
        zone_style(zone)
    )
}

use super::super::check::wireless::mac as unicast;

pub(super) fn object(net: &Network) -> Option<String> {
    let device = net.ifname.as_ref();
    if !net.up
        || device.is_empty()
        || device.len() > 15
        || !device
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return None;
    }
    Some(format!("hostapd.{device}"))
}

fn supported(bus: &mut Bus, object: &str) -> bool {
    bus.list(Some(object)).is_ok_and(|rows| {
        rows.iter().any(|entry| {
            entry.path == object
                && crate::gateway::signature(&entry.signature)
                    .is_some_and(|v| v.get("del_client").is_some())
        })
    })
}

// A station owns its reply row, not another copy of the entire VLAN
// descriptor. Drop each reply envelope as soon as its rows have moved.
pub(super) fn associated<'a>(
    bus: &mut impl super::Call,
    s: &Session,
    net: &'a Network,
) -> Vec<(Json, Option<&'a Json>)> {
    let mut found = vec![];
    let mut query = |device: &str, vlan: Option<&'a Json>| {
        if let Ok(Json::Object(reply)) =
            s.invoke(bus, "iwinfo", "assoclist", [("device", string(device))])
            && let Some((_, Json::Array(list))) =
                reply.into_iter().find(|(key, _)| key == "results")
        {
            found.extend(
                list.into_iter()
                    .filter(|r| text(r, "mac").is_some_and(unicast))
                    .map(|r| (r, vlan)),
            );
        }
    };
    if let Some(vlans) = net.live.get("vlans").and_then(Json::as_array) {
        for v in vlans {
            if let Some(id) = text(v, "ifname") {
                query(id, Some(v))
            }
        }
    }
    query(&net.ifname, None);
    if net.active_mode() == "Client"
        && let [(row, None)] = found.as_slice()
        && let Some(mac) = text(row, "mac")
    {
        net.peer.get_or_init(|| mac.to_owned());
    }
    found
}

pub(super) fn disconnect(
    bus: &mut Bus,
    s: &Session,
    net: &Network,
    mac: &str,
) -> Result<(), Status> {
    let path = object(net).ok_or(Status::Bad)?;
    if !unicast(mac)
        || !supported(bus, &path)
        || !associated(bus, s, net)
            .iter()
            .any(|(row, _)| text(row, "mac") == Some(mac))
    {
        return Err(Status::Bad);
    }
    s.invoke(
        bus,
        &path,
        "del_client",
        [
            ("addr", string(mac)),
            ("deauth", Json::Bool(true)),
            ("reason", Json::Int(5)),
            ("ban_time", Json::Int(60000)),
        ],
    )
    .map_err(Status::Ubus)?;
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum View<'a> {
    Configure(bool),
    Overview(Option<&'a str>),
}

// Feed badge counts and station rows from the same association snapshot.
// The configuration editor and the status page share host/VLAN/rate
// formatting but deliberately differ in actions, icons and tooltips.
pub(super) struct List<'a> {
    page: &'a Page<'a>,
    firewall: Option<&'a Rows>,
    view: View<'a>,
    headings: [String; 5],
    body: String,
    ordinal: usize,
    actions: bool,
    hints: Option<Json>,
    signals: super::summary::Signals,
}

impl<'a> List<'a> {
    pub fn new(
        p: &'a Page<'a>,
        firewall: Option<&'a Rows>,
        view: View<'a>,
        hints: Option<Json>,
    ) -> Self {
        let mut headings = [
            "Network",
            "MAC address",
            "Host",
            "Signal / Noise",
            "RX Rate / TX Rate",
        ]
        .map(|key| p.t(key));
        if matches!(view, View::Overview(_)) {
            headings[3] = format!("{} / {}", p.t("Signal"), p.t("Noise"));
            headings[4] = format!("{} / {}", p.t("RX Rate"), p.t("TX Rate"));
        }
        Self {
            page: p,
            firewall,
            view,
            headings,
            body: String::new(),
            ordinal: 0,
            actions: false,
            hints,
            signals: Default::default(),
        }
    }
    pub fn add(&mut self, bus: &mut Bus, s: &Session, radio: &Radio, net: &Network) -> usize {
        if !net.up {
            return 0;
        }
        let entries = associated(bus, s, net);
        let count = entries.len();
        if count == 0 {
            return 0;
        }
        if self.hints.is_none() {
            self.hints = Some(fetch(bus, s, "luci-rpc", "getHostHints"));
        }
        let can_disconnect = !matches!(self.view, View::Overview(None))
            && object(net).is_some_and(|o| supported(bus, &o));
        self.append(s, radio, net, entries, can_disconnect);
        count
    }
    fn append(
        &mut self,
        s: &Session,
        radio: &Radio,
        net: &Network,
        entries: Vec<(Json, Option<&Json>)>,
        can_disconnect: bool,
    ) {
        let p = self.page;
        let names = self.hints.as_ref().unwrap_or(&Json::Null);
        if can_disconnect
            && !self.actions
            && matches!(self.view, View::Overview(_))
            && !self.body.is_empty()
        {
            // cbi_update_table takes its width from all stations, not
            // just the first one. Earlier read-only rows need a blank
            // action cell when a later interface supports disconnect.
            self.body = self
                .body
                .replace("</tr>", r#"<td class="td cbi-section-actions">-</td></tr>"#);
        }
        self.actions |= can_disconnect;
        let [network, address, hostname, levels, rate_label] = &self.headings;
        let iface = escape(&net.ifname);
        let mode = p.t(net.display_mode());
        let short = match net.active_ssid() {
            "" => net.bssid(),
            value => value,
        };
        let short = escape(short);
        let band = super::summary::station_band(radio, net);
        for (row, vlan) in entries {
            let mac = text(&row, "mac").unwrap_or_default();
            let rx = num(&row, "signal").unwrap_or(0);
            let noise = num(&row, "noise").unwrap_or(0);
            let quality = ((rx as f64 + 110.) / 70. * 100.).min(100.);
            let tag = vlan
                .zip(self.firewall)
                .map(|(v, f)| vlan_badge(v, f))
                .unwrap_or_default();
            let mut action = "-".to_string();
            let (badge, meter, cell) = match self.view {
                View::Configure(write) => {
                    self.signals.observe(&row, rx, band == Some("5"));
                    if can_disconnect {
                        let disabled = if write { "" } else { " disabled" };
                        action = format!(
                            r#"<button class="cbi-button cbi-button-remove" data-op="disconnect" data-sid="{}" data-address="{mac}"{disabled}>{}</button>"#,
                            escape(net.id),
                            p.t("Disconnect")
                        );
                    }
                    let title = escape(&format!(
                        "{} Wireless Controller ({})",
                        radio.title(),
                        radio.id
                    ));
                    let ssid = escape(net.ssid().unwrap_or(""));
                    let badge = format!(
                        r#"<span class="ifacebadge" data-ifname="{iface}" data-ssid="{ssid}">{tag}<img src="/luci-static/resources/icons/wifi.svg" title="{title}"><span> {mode} "{short}" <small>({iface})</small></span></span>"#
                    );
                    (
                        badge,
                        display::signal(p, quality.floor() as i64, rx, noise, "", false),
                        "",
                    )
                }
                View::Overview(revision) => {
                    if let Some(revision) = revision.filter(|_| can_disconnect) {
                        action = super::overview::station_action(p, s, revision, net, mac);
                    }
                    let title = p.t("Wireless Network");
                    let ssid = escape(net.active_ssid());
                    let badge = format!(
                        r#"<span class="ifacebadge" title="{title}: {mode} &quot;{short}&quot; ({iface})" data-ifname="{iface}" data-ssid="{ssid}">{tag}<img src="/luci-static/resources/icons/wifi.svg" style="width:32px;height:32px"><span> <!---->{mode} "{short}"<small> ({iface})</small></span></span>"#
                    );
                    (
                        badge,
                        super::overview::level(p, quality, rx, noise),
                        if self.actions {
                            " cbi-section-actions"
                        } else {
                            ""
                        },
                    )
                }
            };
            let rates = |key| rate(p, row.get(key).unwrap_or(&Json::Null));
            let flags = match self.view {
                View::Configure(_) => super::summary::station_flags(band, rx),
                View::Overview(_) => String::new(),
            };
            let style = 1 + self.ordinal % 2;
            self.ordinal += 1;
            let _ = write!(
                self.body,
                r#"<tr class="tr cbi-rowstyle-{style}"{flags}><td class="td nowrap" data-title="{network}">{badge}</td><td class="td hide-xs" data-title="{address}">{mac}</td><td class="td" data-title="{hostname}">{}</td><td class="td" data-title="{levels}">{meter}</td><td class="td" data-title="{rate_label}"><span><span>{}</span><br><span>{}</span></span></td>"#,
                host(names, mac),
                rates("rx"),
                rates("tx")
            );
            if self.actions || matches!(self.view, View::Configure(_)) {
                let _ = write!(self.body, r#"<td class="td{cell}">{action}</td>"#);
            }
            self.body += "</tr>";
        }
    }
    pub fn finish(self) -> String {
        let Self {
            body,
            page: p,
            actions,
            headings,
            view,
            ..
        } = self;
        let mut table = String::from(r#"<tr class="tr table-titles">"#);
        let sortable = if body.is_empty() {
            ""
        } else {
            r#" data-sortable-row="true""#
        };
        for (title, class) in headings
            .into_iter()
            .zip([" nowrap", " hide-xs", "", "", ""])
        {
            let _ = write!(table, r#"<th class="th{class}"{sortable}>{title}</th>"#);
        }
        if actions {
            let extra = if matches!(view, View::Configure(_)) {
                sortable
            } else {
                ""
            };
            let _ = write!(table, r#"<th class="th cbi-section-actions"{extra}></th>"#);
        }
        table += "</tr>";
        if body.is_empty() {
            let _ = write!(
                table,
                r#"<tr class="tr placeholder"><td class="td nowrap"><em>{}</em></td></tr>"#,
                p.t("No information available")
            );
        } else {
            table += &body
        }
        table
    }
}
pub(super) fn table(
    p: &Page,
    bus: &mut Bus,
    s: &Session,
    radios: &[Radio],
    firewall: &Rows,
    write: bool,
) -> (String, String) {
    let mut list = List::new(p, Some(firewall), View::Configure(write), None);
    for radio in radios {
        for net in &radio.nets {
            list.add(bus, s, radio, net);
        }
    }
    let summary = list.signals.render(p, radios);
    (list.finish(), summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn managed_interface_reports_its_peer_not_its_own_or_preferred_address() {
        use owrt_ubus::json::parse;
        struct Associations(Json);
        impl super::super::Call for Associations {
            fn call(&mut self, obj: &str, method: &str, _: Json) -> crate::bus::Rpc<Json> {
                if (obj, method) == ("session", "access") {
                    return Ok(crate::bus::object([("access", Json::Bool(true))]));
                }
                assert_eq!((obj, method), ("iwinfo", "assoclist"));
                Ok(self.0.clone())
            }
        }
        let session = Session {
            id: String::new(),
            token: String::new(),
            acl: Json::Null,
        };
        let radio = Radio {
            id: "radio2",
            cfg: &Json::Null,
            live: &Json::Null,
            nets: vec![],
        };
        let cfg = parse(r#"{"mode":"sta","bssid":"02:00:00:00:00:01"}"#).unwrap();
        let live = parse(r#"{"iwinfo":{"mode":"Client","bssid":"02:00:00:00:02:00","channel":6}}"#)
            .unwrap();
        for (rows, expected) in [
            (r#"[]"#, ""),
            (r#"[{"mac":"02:00:00:00:00:00"}]"#, "02:00:00:00:00:00"),
            (
                r#"[{"mac":"02:00:00:00:00:00"},{"mac":"02:00:00:00:03:00"}]"#,
                "",
            ),
        ] {
            let mut net = radio.preview("wifinet2", &cfg);
            net.live = &live;
            let mut bus = Associations(parse(&format!(r#"{{"results":{rows}}}"#)).unwrap());
            associated(&mut bus, &session, &net);
            assert_eq!(net.bssid(), expected);
        }
    }
    #[test]
    fn station_actions_follow_the_whole_table_not_the_first_row() {
        use crate::{config::Theme, i18n::Catalog};
        use owrt_ubus::json::parse;
        let catalog = Catalog::read("en".into());
        let page = Page {
            requested_path: "admin/status/overview",
            lang: &catalog,
            theme: Theme::Auto,
            host: "Atlas",
            recovery: false,
        };
        let session = Session {
            id: String::new(),
            token: "fixture".into(),
            acl: Json::Null,
        };
        let radio = Radio {
            id: "radio0",
            cfg: &Json::Null,
            live: &Json::Null,
            nets: vec![],
        };
        let cfg = parse(r#"{"mode":"ap","ssid":"safe </tr> label","macfilter":"deny"}"#).unwrap();
        let net = radio.preview("test", &cfg);
        let mut configured = List::new(&page, None, View::Configure(false), None);
        let sample =
            parse(r#"{"mac":"02:00:00:00:00:30","signal":-66,"rx":{"rate":866700}}"#).unwrap();
        configured.append(&session, &radio, &net, vec![(sample, None)], false);
        assert!(!configured.signals.render(&page, &[]).contains("866.7"));
        let markup = configured.finish();
        assert!(markup.contains(r#"data-station="unknown weak""#));
        assert!(!markup.contains("data-op=\"disconnect\""));
        for order in [[false, false], [true, false], [false, true], [true, true]] {
            let mut table = List::new(
                &page,
                None,
                View::Overview(order.contains(&true).then_some("version")),
                None,
            );
            for can_drop in order {
                let row = parse(r#"{"mac":"02:00:00:00:00:30","signal":-67,"noise":-99}"#).unwrap();
                table.append(&session, &radio, &net, vec![(row, None)], can_drop);
            }
            let html = table.finish();
            let width = if order.contains(&true) { 6 } else { 5 };
            assert_eq!(html.matches("<th ").count(), width);
            assert_eq!(html.matches("<td ").count(), 2 * width);
            assert_eq!(html.matches("</tr>").count(), 3);
            assert!(!html.contains("data-station="));
            assert_eq!(
                html.matches("data-radio=").count(),
                order.into_iter().filter(|x| *x).count()
            );
        }
    }
    #[test]
    fn literal_individual_addresses_only() {
        for good in ["02:00:00:00:00:09", "a2:01:02:03:04:05"] {
            assert!(unicast(good))
        }
        for bad in [
            "",
            "02::",
            "ff:ff:ff:ff:ff:ff",
            "00:00:00:00:00:00",
            "01:00:00:00:00:09",
            "02:00:00:00:00:0g",
            "中:00:00:00:00:0",
        ] {
            assert!(!unicast(bad))
        }
    }
}
