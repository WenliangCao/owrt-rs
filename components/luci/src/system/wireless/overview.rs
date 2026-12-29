//! On the status page, radio control rights belong to the wireless
//! status ACL, not to the index's separate reservation privilege.
use super::super::{patch::Target, rows::Journal, values};
use super::{
    Bus, Json, Outcome, Page, Request, Rows, Session, State, Status, display, escape, flag, input,
    package,
    state::{Network, Radio, encryption},
    stations, string, text,
};
use crate::overview::{fetch, num};
use std::fmt::Write as _;

const INDEX: &str = "luci-mod-status-index-wifi";
const DEVICE_ROWS: &[&str] = &["wifi-device", "wifi-iface"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PushButton {
    Start,
    Cancel,
}

impl PushButton {
    fn enabled(features: &Json, net: &Network) -> bool {
        features.get("hostapd").is_some_and(|h| flag(h, "wps"))
            && text(net.cfg, "wps_pushbutton") == Some("1")
    }
    fn action(name: &str) -> Self {
        if name == "Active" {
            Self::Cancel
        } else {
            Self::Start
        }
    }
    fn method(self) -> &'static str {
        match self {
            Self::Start => "wps_start",
            Self::Cancel => "wps_cancel",
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Start => "Start WPS",
            Self::Cancel => "Stop WPS",
        }
    }
}

fn push_status(bus: &mut Bus, s: &Session, path: &str) -> Result<String, Status> {
    let response = s
        .invoke(bus, path, "wps_status", [])
        .map_err(Status::Ubus)?;
    let label = text(&response, "pbc_status").ok_or(Status::Unavailable)?;
    if !matches!(
        label,
        "Disabled" | "Active" | "Timed-out" | "Overlap" | "Unknown"
    ) {
        return Err(Status::Unavailable);
    }
    Ok(label.into())
}

fn list_action(cfg: &Json, addr: &str) -> Option<&'static str> {
    if !super::super::check::wireless::mac(addr) {
        return None;
    }
    if values(cfg, "maclist")
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(addr))
    {
        return None;
    }
    match text(cfg, "macfilter")? {
        "allow" => Some("Add to Whitelist"),
        "deny" => Some("Add to Blacklist"),
        _ => None,
    }
}

fn add_to_list<'a>(row: &Json, id: &'a str, addr: &str) -> Result<Journal<'a>, Status> {
    list_action(row, addr).ok_or(Status::Bad)?;
    let mut list: Vec<_> = values(row, "maclist").into_iter().map(string).collect();
    list.push(string(addr));
    let mut target = Target::new("wireless", id);
    target
        .delta
        .change("maclist", row.get("maclist"), Some(Json::Array(list)));
    let mut journal = Journal::new("wireless", vec![]);
    journal.updates.push(target);
    Ok(journal)
}

// req.action() has already checked the token and exact field count. The
// supplied identity is a section key, never the name of a bus object.
pub(crate) fn act(bus: &mut Bus, s: &Session, req: &Request) -> Result<Outcome, Status> {
    if !s.has(bus, "access-group", INDEX, "write") {
        return Err(Status::Forbidden);
    }
    let action = input(req, "radio")?;
    let Some([Json::Str(expected), Json::Str(sid), args @ ..]) = action.as_array() else {
        return Err(Status::Bad);
    };
    let _edit = crate::cgi::edit_lock()?;
    let wifi = Rows::new(package(bus, s, "wireless")?)?;
    if wifi.revision(DEVICE_ROWS) != *expected {
        return Err(Status::Bad);
    }
    let state = State::read(bus, s);
    let radios = state.radios(&wifi);
    let net = radios
        .iter()
        .flat_map(|r| &r.nets)
        .find(|n| n.id == sid)
        .ok_or(Status::Bad)?;
    match args {
        [Json::Str(method)] if matches!(method.as_str(), "wps_start" | "wps_cancel") => {
            let path = stations::object(net).ok_or(Status::Bad)?;
            let features = fetch(bus, s, "luci", "getFeatures");
            if !PushButton::enabled(&features, net) {
                return Err(Status::Bad);
            }
            let current = push_status(bus, s, &path)?;
            let next = PushButton::action(&current);
            if next.method() != method {
                return Err(Status::Bad);
            }
            s.invoke(bus, &path, next.method(), [])
                .map_err(Status::Ubus)?;
            Ok(Outcome::Link)
        }
        [Json::Str(method), Json::Str(mac)] if method == "disconnect" || method == "addlist" => {
            if !s.has(bus, "access-group", INDEX, "read") {
                return Err(Status::Forbidden);
            }
            let plan = if method == "addlist" {
                Some(add_to_list(net.cfg, net.id, mac)?.prepare_writable(bus, s)?)
            } else {
                None
            };
            // A list update requires eligibility and write permission
            // before disconnect. Only disconnect a current association.
            stations::disconnect(bus, s, net, mac)?;
            if let Some(change) = plan {
                change.stage(bus, s)?;
                Ok(Outcome::Journal)
            } else {
                Ok(Outcome::Link)
            }
        }
        _ => Err(Status::Bad),
    }
}

use crate::overview::item;

fn claim(revision: &str, net: &Network, method: &str, mac: Option<&str>) -> String {
    let mut body = vec![string(revision), string(net.id), string(method)];
    if let Some(addr) = mac {
        body.push(string(addr));
    }
    escape(&Json::Array(body).to_compact())
}

pub(super) fn level(p: &Page, quality: f64, signal: i64, noise: i64) -> String {
    let unit = p.t("dBm");
    let title = format!("{}: {signal} {unit}", p.t("Signal"));
    let (title, level) = if noise != 0 {
        (
            format!(
                "{title} / {}: {noise} {unit} / {} {}",
                p.t("Noise"),
                p.t("SNR"),
                signal.saturating_sub(noise)
            ),
            format!("{signal}/{noise}"),
        )
    } else {
        (title, signal.to_string())
    };
    let icon = display::signal_icon(if quality != 0. && quality < 1. {
        1
    } else {
        quality.floor() as i64
    });
    format!(
        r#"<span class="ifacebadge" title="{title}" data-signal="{signal}" data-noise="{noise}"><img src="/luci-static/resources/icons/signal-{icon}.svg"><span> <!---->{level}&nbsp;{unit}</span></span>"#
    )
}

pub(super) fn station_action(
    p: &Page,
    s: &Session,
    revision: &str,
    net: &Network,
    mac: &str,
) -> String {
    use super::super::render::{dropdown_end, item};
    let remove = p.t("Disconnect");
    let first = claim(revision, net, "disconnect", Some(mac));
    let token = escape(&s.token);
    if let Some(label) = list_action(net.cfg, mac) {
        let also = claim(revision, net, "addlist", Some(mac));
        let mut out = format!(
            r#"<div class="cbi-dropdown btn cbi-button cbi-button-remove" tabindex="0" data-token="{token}" data-radio="{first}" data-addlist="{also}"><ul tabindex="-1">"#
        );
        item(&mut out, "disconnect", "disconnect", &remove);
        item(&mut out, "addlist", "disconnect", &p.t(label));
        dropdown_end(&mut out, "disconnect");
        out
    } else {
        format!(
            r#"<button class="cbi-button cbi-button-remove" data-token="{token}" data-radio="{first}">{remove}</button>"#
        )
    }
}

// For an inactive wifi-iface, LuCI has no joined device object;
// a pending channel on the parent is not an observed channel.
fn channel(net: &Network) -> Option<String> {
    if matches!(net.live, Json::Null) {
        return text(net.cfg, "channel")
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
    }
    net.channel()
}

fn describe(p: &Page, out: &mut String, radio: &Radio) {
    let title = radio.title();
    let title = title.strip_prefix("Generic ").unwrap_or(&title);
    let active = if radio.up() { "active" } else { "" };
    let _ = write!(
        out,
        r#"<div class="ifacebox"><div class="ifacebox-head center {active}"><strong>{}</strong></div><div class="ifacebox-body left"><span>"#,
        escape(radio.id)
    );
    let mut line = |key: &str, value: String| {
        item(out, &p.t(key), &value);
        if key != "TX Power" {
            *out += "<br>";
        }
    };
    line("Type", escape(title));
    if let Some(rate) = radio
        .nets
        .iter()
        .find_map(|net| num(net.info(), "bitrate").filter(|r| *r > 0))
    {
        line("Bitrate", format!("{} {}", rate / 1000, p.t("Mbit/s")));
    }
    if let Some(channel) = radio.nets.iter().find_map(channel) {
        let freq = radio
            .nets
            .iter()
            .find_map(Network::ghz)
            .unwrap_or_else(|| "0.000".into());
        let number = channel.parse::<u32>().unwrap_or(0);
        line("Channel", format!("{number} ({freq} {})", p.t("GHz")));
    }
    if let Some(first) = radio.nets.first() {
        line(
            "Country Code",
            escape(if matches!(first.live, Json::Null) {
                "00"
            } else {
                first.country()
            }),
        );
        // getNoise defaults to zero, TXPower may instead be absent.
        if let Some(noise) = num(first.info(), "noise").filter(|v| *v != 0) {
            line("Noise", format!("{noise}.00 {}", p.t("dBm")));
        }
        if let Some(power) = radio
            .nets
            .iter()
            .find_map(|net| num(net.info(), "txpower"))
            .filter(|v| *v != 0)
        {
            line("TX Power", format!("{power}.00 {}", p.t("dBm")));
        }
    }
    *out += "</span><div>";
}

struct StatusView<'a> {
    page: &'a Page<'a>,
    session: &'a Session,
    revision: Option<&'a str>,
    features: &'a Json,
}
impl StatusView<'_> {
    fn badge(&self, out: &mut String, bus: &mut Bus, net: &Network, count: usize) {
        let p = self.page;
        let quality = net.quality();
        let icon = display::signal_icon(if net.disabled { -1 } else { quality });
        let signal =
            num(net.info(), "signal").map_or_else(|| "—".into(), |dbm| format!("{dbm} dBm"));
        let _ = write!(
            out,
            r#"<span class="ifacebadge"><img src="/luci-static/resources/icons/signal-{icon}.svg" title="{}: {signal} / {}: {quality}%"><span>"#,
            p.t("Signal"),
            p.t("Quality")
        );
        let mut add = |title: &str, value: &str| {
            item(out, &p.t(title), &escape(value));
            *out += "<br>";
        };
        let ssid = net.active_ssid();
        add("SSID", if ssid.is_empty() { "?" } else { ssid });
        add("Mode", net.active_mode());
        // The index uses configured BSSID for this check; the editor
        // instead requires a populated live BSSID and a known mode.
        if !net.disabled && net.setting("bssid") != "00:00:00:00:00:00" && channel(net).is_some() {
            let bssid = net.bssid();
            add("BSSID", if bssid.is_empty() { "-" } else { bssid });
            add("Encryption", &encryption(net.info()));
            add(
                "Associations",
                &if count == 0 {
                    "-".into()
                } else {
                    count.to_string()
                },
            );
        } else {
            let note = if net.disabled {
                "Wireless is disabled"
            } else {
                "Wireless is not associated"
            };
            let _ = write!(
                out,
                r#"<span class="nowrap"><em>{}</em></span><br>"#,
                p.t(note)
            );
        }
        if PushButton::enabled(self.features, net) {
            let current =
                stations::object(net).and_then(|path| push_status(bus, self.session, &path).ok());
            if let Some(label) = &current {
                item(out, &p.t("WPS status"), &p.t(label));
                *out += "<br>";
            }
            let next = PushButton::action(current.as_deref().unwrap_or(""));
            let style = match next {
                PushButton::Start => "apply",
                PushButton::Cancel => "remove",
            };
            let attrs = if let (Some(revision), Some(_)) = (self.revision, current) {
                format!(
                    r#" data-radio="{}" data-token="{}""#,
                    claim(revision, net, next.method(), None),
                    escape(&self.session.token)
                )
            } else {
                " disabled".into()
            };
            let _ = write!(
                out,
                r#"<span class="nowrap"><button class="cbi-button cbi-button-{style}"{attrs}>{}</button></span>"#,
                p.t(next.title())
            );
        }
        *out += "</span></span>";
    }
}

pub(crate) fn render(
    p: &Page,
    bus: &mut Bus,
    s: &Session,
    features: &Json,
    devices: crate::overview::Network,
    hints: Option<Json>,
) -> Option<String> {
    let wifi = Rows::new(package(bus, s, "wireless").ok()?).ok()?;
    if !wifi
        .iter()
        .any(|(_, r)| text(r, ".type") == Some("wifi-device"))
    {
        return None;
    }
    let state = State::with_devices(bus, s, devices);
    let radios = state.radios(&wifi);
    let read = s.has(bus, "access-group", INDEX, "read");
    let revision = s
        .has(bus, "access-group", INDEX, "write")
        .then(|| wifi.revision(DEVICE_ROWS));
    let fw = if read
        && radios
            .iter()
            .flat_map(|r| &r.nets)
            .any(|net| net.live.get("vlans").is_some())
    {
        package(bus, s, "firewall")
            .ok()
            .and_then(|v| Rows::new(v).ok())
    } else {
        None
    };
    let view = StatusView {
        page: p,
        session: s,
        revision: revision.as_deref(),
        features,
    };
    let mut list = read.then(|| {
        stations::List::new(
            p,
            fw.as_ref(),
            stations::View::Overview(view.revision),
            hints,
        )
    });
    let mut out = String::from(r#"<div class="network-status-table">"#);
    for radio in &radios {
        describe(p, &mut out, radio);
        for net in &radio.nets {
            let count = list.as_mut().map_or(0, |l| l.add(bus, s, radio, net));
            view.badge(&mut out, bus, net, count);
        }
        out += "</div></div></div>";
    }
    out += "</div>";
    if let Some(list) = list {
        let _ = write!(
            out,
            r#"<h3>{}</h3><table class="table assoclist" id="wifi_assoclist_table">{}</table>"#,
            p.t("Associated Stations"),
            list.finish()
        );
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    #[test]
    fn list_deduplicates_folded_addresses_and_preserves_order() {
        let row = parse(r#"{"macfilter":"allow","maclist":["02:AB:00:00:00:01"]}"#).unwrap();
        assert_eq!(list_action(&row, "02:ab:00:00:00:01"), None);
        assert_eq!(list_action(&row, "ff:ff:ff:ff:ff:ff"), None);
        assert_eq!(
            list_action(&row, "02:ab:00:00:00:02"),
            Some("Add to Whitelist")
        );
        let plan = add_to_list(&row, "one", "02:ab:00:00:00:02").unwrap();
        assert_eq!(
            plan.updates[0].delta.set[0].1,
            parse(r#"["02:AB:00:00:00:01","02:ab:00:00:00:02"]"#).unwrap()
        );
        assert_eq!(list_action(&Json::Null, "02:ab:00:00:00:02"), None);
    }
    #[test]
    fn offline_network_does_not_inherit_a_live_channel_or_country() {
        use crate::{config::Theme, i18n::Catalog};
        let catalog = Catalog::read("en".into());
        let page = Page {
            requested_path: "admin/status/overview",
            lang: &catalog,
            theme: Theme::Auto,
            host: "Atlas",
            recovery: false,
        };
        let radio_data = parse(r#"{"config":{"channel":"1","country":"DE"}}"#).unwrap();
        let base = Radio {
            id: "radio0",
            cfg: &Json::Null,
            live: &radio_data,
            nets: vec![],
        };
        let pending = base.preview("test", &Json::Null);
        assert_eq!(pending.channel().as_deref(), Some("1"));
        assert_eq!(pending.country(), "DE");
        assert!(channel(&pending).is_none());
        let mut html = String::new();
        let display = Radio {
            id: "radio0",
            cfg: &Json::Null,
            live: &radio_data,
            nets: vec![pending],
        };
        describe(&page, &mut html, &display);
        assert!(html.contains("Country Code"));
        assert!(html.contains("00"));
        assert!(!html.contains("DE"));
        assert!(!html.contains("Channel"));
        let cfg = parse(r#"{"channel":"11"}"#).unwrap();
        assert_eq!(channel(&base.preview("other", &cfg)).as_deref(), Some("11"));
    }
    #[test]
    fn push_is_a_direction_not_a_toggle() {
        assert_eq!(PushButton::action("Active").method(), "wps_cancel");
        for name in ["Disabled", "Overlap", "Timed-out", "Unknown"] {
            assert_eq!(PushButton::action(name).method(), "wps_start");
        }
    }
}
