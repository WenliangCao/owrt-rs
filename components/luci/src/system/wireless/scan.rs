//! Scans are previews, not authority to choose a command or UCI target.
//! Only a small, checked station profile can round-trip from a scan row.
use super::super::{
    check::wireless::{join_problem, mac, ssid},
    control::{Control, Renderer, field},
    interfaces::zone,
    patch::Target,
    values,
};
use super::{
    Call, Config, Json, Page, Response, Session, Status, config::Edit, display, escape, flag,
    object, state, string, text,
};
use crate::overview::{Network, fetch, num};
use std::fmt::Write as _;

pub(super) fn template(p: &Page, out: &mut String) {
    let _ = write!(
        out,
        r#"<template id="wireless-scan"><div role="dialog" aria-modal="true" class="modal wireless-scan" style="max-width:90%;max-height:none"><h4>{}</h4><table class="table" data-empty="{}"><tbody><tr class="tr table-titles">"#,
        p.t("Join Network: Wireless Scan"),
        escape(p.lang.context("No data", "empty table placeholder"))
    );
    for (class, title) in [
        ("col-2 middle center", "Signal"),
        ("col-4 middle left", "SSID"),
        ("col-2 middle center hide-xs", "Channel"),
        ("col-2 middle left hide-xs", "Mode"),
        ("col-3 middle left hide-xs", "BSSID"),
        ("col-3 middle left", "Encryption"),
        ("cbi-section-actions right", " "),
    ] {
        let _ = write!(out, r#"<th class="th {class}">{}</th>"#, p.t(title));
    }
    let _ = write!(
        out,
        r#"</tr><tr class="tr placeholder"><td class="td col-2 middle center"><em class="spinning">{}</em></td></tr></tbody></table><div class="right"><button class="btn" data-state="stop" data-op="pause" style="display:none">{}</button> <button class="btn" data-op="dismiss">{}</button></div></div></template>"#,
        p.t("Starting wireless scan..."),
        p.t("Stop refresh"),
        p.t("Dismiss")
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Security {
    Open,
    Psk,
    Psk2,
    Sae,
    Owe,
    Wep,
    Unsupported,
}
impl Security {
    fn detect(raw: &Json) -> Self {
        let Some(enc) = raw.get("encryption") else {
            return Self::Unsupported;
        };
        if matches!(enc.get("enabled"), Some(Json::Bool(false) | Json::Int(0))) {
            return Self::Open;
        }
        if !flag(enc, "enabled") {
            return Self::Unsupported;
        }
        let auth = values(enc, "authentication");
        if let Some(versions) = enc.get("wpa").and_then(Json::as_array) {
            if auth.contains(&"sae") {
                return Self::Sae;
            }
            if auth.contains(&"owe") {
                return Self::Owe;
            }
            if auth.contains(&"psk") {
                for v in versions.iter().rev() {
                    match v {
                        Json::Int(2) => return Self::Psk2,
                        Json::Int(1) => return Self::Psk,
                        _ => {}
                    }
                }
            }
        }
        if enc.get("wep").and_then(Json::as_array).is_some() {
            Self::Wep
        } else {
            Self::Unsupported
        }
    }

    fn value(self) -> &'static str {
        match self {
            Self::Open => "none",
            Self::Psk => "psk",
            Self::Psk2 => "psk2",
            Self::Sae => "sae",
            Self::Owe => "owe",
            Self::Wep => "wep-open",
            Self::Unsupported => "unsupported",
        }
    }

    fn key(self) -> Option<&'static str> {
        match self {
            Self::Wep => Some("wep"),
            Self::Psk | Self::Psk2 | Self::Sae => Some("wpa"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Width {
    Ht(i64),
    Vht(i64),
    Unspecified,
}
impl Width {
    fn advertised(raw: &Json) -> Self {
        if let Some(w) = raw
            .get("vht_operation")
            .and_then(|v| num(v, "channel_width"))
            && matches!(w, 20 | 40 | 80 | 160)
        {
            return Self::Vht(w);
        }
        if let Some(Json::Object(_)) = raw.get("ht_operation") {
            return Self::Ht(
                if raw
                    .get("ht_operation")
                    .and_then(|v| text(v, "secondary_channel_offset"))
                    == Some("no secondary")
                {
                    20
                } else {
                    40
                },
            );
        }
        Self::Unspecified
    }
    fn select(self, supported: &[&str]) -> Option<String> {
        match self {
            Self::Vht(mut w) if supported.contains(&"VHT20") => {
                while w >= 20 {
                    let value = format!("VHT{w}");
                    if supported.contains(&value.as_str()) {
                        return Some(value);
                    }
                    w /= 2;
                }
                None
            }
            Self::Ht(w) if supported.contains(&"HT20") => Some(
                if w == 40 && supported.contains(&"HT40") {
                    "HT40"
                } else {
                    "HT20"
                }
                .to_string(),
            ),
            _ => None,
        }
    }
}
struct Candidate<'a> {
    title: Option<&'a str>,
    bssid: &'a str,
    channel: i64,
    adhoc: bool,
    security: Security,
    width: Width,
}

impl<'a> Candidate<'a> {
    fn parse(value: &'a Json) -> Result<Self, Status> {
        let bssid = text(value, "bssid").filter(|s| mac(s)).ok_or(Status::Bad)?;
        let title = match value.get("ssid") {
            None | Some(Json::Null) => None,
            Some(Json::Str(v)) if v.is_empty() => None,
            Some(Json::Str(v)) if ssid(v) => Some(v.as_str()),
            _ => return Err(Status::Bad),
        };
        let channel = num(value, "channel")
            .filter(|n| (1..=233).contains(n))
            .ok_or(Status::Bad)?;
        let security = Security::detect(value);
        Ok(Self {
            title,
            bssid,
            channel,
            adhoc: text(value, "mode") == Some("Ad-Hoc"),
            security,
            width: Width::advertised(value),
        })
    }

    fn supported(value: &'a Json) -> Result<Self, Status> {
        let candidate = Self::parse(value)?;
        if candidate.security == Security::Unsupported {
            return Err(Status::Bad);
        }
        Ok(candidate)
    }
}

fn row(p: &Page, raw: &Json) -> Option<Json> {
    let bss = Candidate::parse(raw).ok()?;
    let quality = num(raw, "quality").unwrap_or(0);
    let max = num(raw, "quality_max").unwrap_or(0);
    let q = if quality > 0 && max > 0 {
        (100.0 / max as f64 * quality as f64).floor() as i64
    } else {
        0
    };
    let signal = display::signal(
        p,
        q,
        num(raw, "signal").unwrap_or(0),
        num(raw, "noise").unwrap_or(0),
        "",
        false,
    );
    let name = bss
        .title
        .map_or_else(|| format!("<em>{}</em>", p.t("hidden")), escape);
    let mode = escape(text(raw, "mode").unwrap_or_default());
    let channel = bss.channel.to_string();
    let enc = escape(&state::encryption(raw));
    let mut html = String::new();
    for (class, title, content) in [
        ("col-2 middle center", "Signal", signal.as_str()),
        ("col-4 middle left", "SSID", &name),
        ("col-2 middle center hide-xs", "Channel", &channel),
        ("col-2 middle left hide-xs", "Mode", &mode),
        ("col-3 middle left hide-xs", "BSSID", bss.bssid),
        ("col-3 middle left", "Encryption", &enc),
    ] {
        let _ = write!(
            html,
            r#"<td class="td {class}" data-title="{}"><span>{content}</span></td>"#,
            p.t(title)
        );
    }
    // An unrecognized encrypted AP must not be joined as an open one.
    let disabled = if bss.security == Security::Unsupported {
        " disabled"
    } else {
        ""
    };
    let _ = write!(
        html,
        r#"<td class="td cbi-section-actions right"><div class="right"><button class="cbi-button cbi-button-action important" data-op="join"{disabled}>{}</button></div></td>"#,
        p.t("Join Network")
    );
    let data = [
        "ssid",
        "bssid",
        "mode",
        "channel",
        "encryption",
        "ht_operation",
        "vht_operation",
    ]
    .into_iter()
    .filter_map(|k| raw.get(k).map(|v| (k.to_owned(), v.clone())))
    .collect();
    Some(object([
        ("quality", Json::Int(quality)),
        ("html", string(html)),
        ("bss", Json::Object(data)),
    ]))
}

pub(super) fn results(
    p: &Page,
    bus: &mut impl Call,
    s: &Session,
    radio: &str,
) -> Result<Response, Status> {
    let reply = s.invoke(bus, "iwinfo", "scan", [("device", string(radio))]);
    let entries = reply
        .as_ref()
        .ok()
        .and_then(|v| v.get("results"))
        .and_then(Json::as_array)
        .unwrap_or_default();
    let rows = entries
        .iter()
        .take(1024)
        .filter_map(|v| row(p, v))
        .collect();
    Ok(Response::json(Json::Array(rows).to_bytes()))
}

fn occupied(cfg: &Config, name: &str) -> bool {
    let Ok((_, row)) = cfg.network.find(name) else {
        return false;
    };
    text(row, ".type") != Some("interface")
        || !matches!(
            text(row, "proto"),
            None | Some("none" | "dhcp" | "dhcpv6" | "static")
        )
        || !values(row, "device").is_empty()
        || cfg
            .interfaces()
            .any(|(_, v)| values(v, "network").contains(&name))
}

pub(super) fn dialog(
    p: &Page,
    bus: &mut impl Call,
    s: &Session,
    cfg: &Config,
    id: &str,
    raw: &Json,
) -> Result<String, Status> {
    let (radio, _) = cfg.device(id)?;
    let bss = Candidate::supported(raw)?;
    let r = Renderer {
        page: p,
        disabled: "",
    };
    let used = cfg
        .network
        .iter()
        .filter_map(|(name, _)| occupied(cfg, name).then_some(name))
        .collect::<Vec<_>>()
        .join(" ");
    let mut next = "wwan".to_string();
    for index in 2.. {
        if !occupied(cfg, &next) {
            break;
        }
        next = format!("wwan{index}");
    }
    let title = p
        .t("Joining Network: %q")
        .replace("%q", &format!("\"{}\"", escape(bss.title.unwrap_or(""))));
    let mut out = format!(
        r#"<div role="dialog" aria-modal="true" class="modal cbi-modal wireless-join" style="max-width:90%;max-height:none" data-radio="{}" data-used="{}" data-pass="{}" data-next="{}"><h4>{title}</h4><div id="cbi-wireless" class="cbi-map"><div class="cbi-section"><div id="cbi-wireless-_new_" class="cbi-section-node" data-section-id="_new_">"#,
        escape(radio),
        escape(&used),
        bss.security.key().unwrap_or(""),
        cfg.next_name()?
    );
    let mut add = |f| r.render_option(&mut out, "wireless", "_new_", &Json::Null, &f);
    if bss.title.is_none() {
        add(field("ssid", "Network SSID", Control::Text).help(r.tr(
            "The correct SSID must be manually specified when joining a hidden wireless network",
        )));
    }
    add(
        field("replace", "Replace wireless configuration", Control::Flag)
            .help(r.tr("Check this option to delete the existing networks from this radio.")),
    );
    add(field("name","Name of the new network",Control::Text).default(&next).help(format!("{}<br>{}",r.tr("Name for OpenWrt network configuration. (No relation to wireless network name/SSID)"),r.tr("The allowed characters are: <code>A-Z</code>, <code>a-z</code>, <code>0-9</code> and <code>_</code>"))));
    if let Some(key) = bss.security.key() {
        let label = if key == "wep" {
            "WEP passphrase"
        } else {
            "WPA passphrase"
        };
        add(field("password", label, Control::Password)
            .help(r.tr("Specify the secret encryption key here.")));
    }
    if bss.title.is_some() {
        add(field("bssid","Lock to BSSID",Control::Flag).help(r.tr("Instead of joining any network with a matching SSID, only connect to the BSSID <code>%h</code>.").replace("%h",bss.bssid)));
    }
    add(zone::choice(&r, &Network::links(bus, s), &cfg.firewall, "zone", None).default("wan"));
    let _ = write!(
        out,
        r#"</div></div></div><div class="right"><button class="btn" data-op="dismiss">{}</button> <button class="cbi-button cbi-button-positive important" data-op="submit">{}</button></div></div>"#,
        p.t("Cancel"),
        p.t("Submit")
    );
    Ok(out)
}

struct Join<'a> {
    name: &'a str,
    zone: &'a str,
    ssid: &'a str,
    password: Option<&'a str>,
    replace: bool,
    lock: bool,
}

impl<'a> Join<'a> {
    fn parse(bss: &Candidate<'a>, data: &'a Json) -> Result<Self, Status> {
        let Some(
            [
                Json::Str(name),
                Json::Str(zone),
                Json::Str(typed),
                Json::Str(password),
                Json::Bool(replace),
                Json::Bool(lock),
            ],
        ) = data.as_array()
        else {
            return Err(Status::Bad);
        };
        if join_problem("name", name).is_some() || join_problem("zone", zone).is_some() {
            return Err(Status::Bad);
        }
        let ssid = match bss.title {
            Some(t) if typed.is_empty() => t,
            None if !*lock && ssid(typed) => typed,
            _ => return Err(Status::Bad),
        };
        let password = match bss.security.key() {
            Some(key) if join_problem(key, password).is_none() => Some(password.as_str()),
            None if password.is_empty() => None,
            _ => return Err(Status::Bad),
        };
        Ok(Self {
            name,
            zone,
            ssid,
            password,
            replace: *replace,
            lock: *lock || bss.title.is_none(),
        })
    }

    fn station(&self, device: &str, bss: &Candidate) -> Json {
        let mut fields = vec![
            ("device".into(), string(device)),
            (
                "mode".into(),
                string(if bss.adhoc { "adhoc" } else { "sta" }),
            ),
            ("network".into(), string(self.name)),
        ];
        if bss.title.is_some() {
            fields.push(("ssid".into(), string(self.ssid)))
        }
        if self.lock {
            fields.push(("bssid".into(), string(bss.bssid)))
        }
        if bss.title.is_none() {
            fields.push(("ssid".into(), string(self.ssid)))
        }
        fields.push(("encryption".into(), string(bss.security.value())));
        if let Some(passphrase) = self.password {
            if bss.security == Security::Wep {
                fields.push(("key".into(), string("1")));
                fields.push(("key1".into(), string(passphrase)));
            } else {
                fields.push(("key".into(), string(passphrase)))
            }
        }
        Json::Object(fields)
    }
}

fn prepare<'a>(
    cfg: &'a Config,
    id: &str,
    bss: &Candidate,
    join: &Join,
    supported: &[&str],
) -> Result<Edit<'a>, Status> {
    let (device, row) = cfg.device(id)?;
    if occupied(cfg, join.name) {
        return Err(Status::Bad);
    }
    let mut edit = Edit::new();
    let disabled = text(row, "disabled") == Some("1");
    for (name, iface) in cfg
        .interfaces()
        .filter(|(_, v)| text(v, "device") == Some(device))
    {
        if join.replace {
            edit.wifi.remove.push(name);
        } else if disabled {
            let mut t = Target::new("wireless", name);
            t.delta
                .change("disabled", iface.get("disabled"), Some(string("1")));
            edit.wifi.updates.push(t);
        }
    }
    let mut target = Target::new("wireless", device);
    if disabled {
        target.delta.change("disabled", row.get("disabled"), None)
    }
    target.delta.change(
        "htmode",
        row.get("htmode"),
        bss.width.select(supported).map(string),
    );
    target.delta.change(
        "channel",
        row.get("channel"),
        Some(string(bss.channel.to_string())),
    );
    edit.wifi.updates.push(target);
    edit.wifi.named_values(
        &cfg.wifi,
        "wifi-iface",
        &cfg.next_name()?,
        join.station(device, bss),
    )?;
    if let Ok((name, current)) = cfg.network.find(join.name) {
        let mut iface = Target::new("network", name);
        iface
            .delta
            .change("proto", current.get("proto"), Some(string("dhcp")));
        edit.network.updates.push(iface);
    } else {
        edit.network.named_values(
            &cfg.network,
            "interface",
            join.name,
            object([("proto", string("dhcp"))]),
        )?;
    }
    zone::assign(&cfg.firewall, &mut edit.firewall, join.name, join.zone)?;
    Ok(edit)
}

pub(super) fn plan<'a>(
    bus: &mut impl Call,
    s: &Session,
    cfg: &'a Config,
    id: &str,
    raw: &Json,
    data: &Json,
) -> Result<Edit<'a>, Status> {
    let bss = Candidate::supported(raw)?;
    let join = Join::parse(&bss, data)?;
    let devices = fetch(bus, s, "luci-rpc", "getWirelessDevices");
    let modes = devices
        .get(id)
        .and_then(|r| r.get("iwinfo"))
        .map(|v| values(v, "htmodes"))
        .unwrap_or_default();
    prepare(cfg, id, &bss, &join, &modes)
}

#[cfg(test)]
mod tests {
    use super::super::Rows;
    use super::*;
    use owrt_ubus::json::parse;

    fn json(s: &str) -> Json {
        parse(s).unwrap()
    }
    fn example() -> Config {
        Config{
            wifi:Rows::new(json(r#"{
                "radio0":{".name":"radio0",".type":"wifi-device",".index":0,"disabled":"1"},
                "old":{".name":"old",".type":"wifi-iface",".index":1,"device":"radio0","network":"lab"},
                "other":{".name":"other",".type":"wifi-iface",".index":2,"device":"radio1"}
            }"#)).unwrap(),
            network:Rows::new(json(r#"{
                "lab":{".name":"lab",".type":"interface",".index":0,"proto":"none"},
                "guest":{".name":"guest",".type":"interface",".index":1,"proto":"static","device":"eth1"},
                "empty":{".name":"empty",".type":"interface",".index":2,"proto":"none"},
                "globals":{".name":"globals",".type":"globals",".index":3}
            }"#)).unwrap(),
            firewall:Rows::new(json(r#"{
                "test":{".name":"test",".type":"zone",".index":0,"name":"lab","network":["lab","empty"]}
            }"#)).unwrap(),
        }
    }
    #[test]
    fn hidden_station_binds_only_its_own_radio_and_zone() {
        let cfg = example();
        let scan = json(
            r#"{"channel":36,"bssid":"02:00:00:00:00:45","encryption":{"enabled":false},"vht_operation":{"channel_width":160}}"#,
        );
        let bss = Candidate::supported(&scan).unwrap();
        for replace in [false, true] {
            for name in ["wwan", "empty", "lab", "guest", "globals"] {
                let input = json(&format!(r#"["{name}","wan","hidden","",{replace},false]"#));
                let j = Join::parse(&bss, &input).unwrap();
                let result = prepare(&cfg, "radio0", &bss, &j, &["VHT20", "VHT80"]);
                if !matches!(name, "wwan" | "empty") {
                    assert!(result.is_err());
                    continue;
                }
                let edit = result.unwrap();
                assert_eq!(edit.wifi.remove, if replace { vec!["old"] } else { vec![] });
                assert_eq!(edit.wifi.updates.len(), if replace { 1 } else { 2 });
                assert_eq!(
                    edit.wifi.updates.last().unwrap().delta.set[0].1,
                    string("VHT80")
                );
                let profile = &edit.wifi.add[0].values;
                assert_eq!(text(profile, "bssid"), Some("02:00:00:00:00:45"));
                assert_eq!(text(profile, "ssid"), Some("hidden"));
                assert!(profile.get("key").is_none());
                assert_eq!(edit.firewall.updates.len(), usize::from(name == "empty"));
                assert_eq!(edit.network.add.len(), usize::from(name == "wwan"));
                assert_eq!(edit.firewall.add.len(), 1);
            }
        }
    }
    #[test]
    fn authentication_never_silently_downgrades_an_encrypted_network() {
        for (raw, expected) in [
            (
                r#"{"enabled":true,"wpa":[1,2],"authentication":["psk"]}"#,
                Security::Psk2,
            ),
            (
                r#"{"enabled":true,"wpa":[2,3],"authentication":["psk","sae"]}"#,
                Security::Sae,
            ),
            (
                r#"{"enabled":true,"wpa":[3],"authentication":["owe"]}"#,
                Security::Owe,
            ),
            (
                r#"{"enabled":true,"wpa":[2],"authentication":["eap"]}"#,
                Security::Unsupported,
            ),
            (r#"{"enabled":true}"#, Security::Unsupported),
            (r#"{}"#, Security::Unsupported),
            (r#"{"enabled":false}"#, Security::Open),
        ] {
            let value = json(&format!(
                r#"{{"ssid":"AP","channel":1,"bssid":"02:00:00:00:00:01","encryption":{raw}}}"#
            ));
            assert_eq!(Security::detect(&value), expected);
            let result = Candidate::supported(&value);
            if expected == Security::Unsupported {
                assert!(result.is_err());
                continue;
            }
            let bss = result.unwrap();
            for (pass, valid) in [
                ("", bss.security.key().is_none()),
                ("too", false),
                ("synthetic", bss.security.key().is_some()),
            ] {
                let input = json(&format!(r#"["wwan","wan","","{pass}",false,true]"#));
                assert_eq!(Join::parse(&bss, &input).is_ok(), valid);
            }
        }
    }
}
