//! The radio owns the kernel state; a wifi-iface owns pending UCI
//! changes. Join by section name rather than index or current ifname.
use super::{Call, Json, Rows, Session, flag, text};
use crate::overview::{
    devices::{radio_setting, wifi_ifname},
    fetch, num,
};
use std::{borrow::Cow, cell::OnceCell};

fn value<'a>(v: &'a Json, name: &str) -> Option<&'a str> {
    text(v, name).filter(|s| !s.is_empty())
}

fn child<'a>(v: &'a Json, name: &str) -> &'a Json {
    v.get(name).unwrap_or(&Json::Null)
}

pub(super) struct State {
    radios: Json,
    pub devices: crate::overview::Network,
}

pub(super) struct Radio<'a> {
    pub id: &'a str,
    pub cfg: &'a Json,
    pub live: &'a Json,
    pub nets: Vec<Network<'a>>,
}

pub(super) struct Network<'a> {
    pub id: &'a str,
    pub cfg: &'a Json,
    pub live: &'a Json,
    pub radio: &'a str,
    pub ifname: Cow<'a, str>,
    pub up: bool,
    pub disabled: bool,
    // Filled from the same association snapshot as the station table.
    // This Network only exists for one render or poll.
    pub peer: OnceCell<String>,
    radio_config: &'a Json,
}

impl State {
    pub fn read(bus: &mut impl Call, s: &Session) -> Self {
        let devices = crate::overview::Network::devices_only(bus, s);
        Self::with_devices(bus, s, devices)
    }
    pub fn with_devices(
        bus: &mut impl Call,
        s: &Session,
        devices: crate::overview::Network,
    ) -> Self {
        Self {
            radios: fetch(bus, s, "luci-rpc", "getWirelessDevices"),
            devices,
        }
    }

    pub fn for_editor(bus: &mut impl Call, s: &Session) -> Self {
        let devices = crate::overview::Network::links(bus, s);
        Self::with_devices(bus, s, devices)
    }
    pub fn radios<'a>(&'a self, wifi: &'a Rows) -> Vec<Radio<'a>> {
        let mut radios = Vec::new();
        for (id, cfg) in wifi
            .iter()
            .filter(|(_, v)| text(v, ".type") == Some("wifi-device"))
        {
            let live = child(&self.radios, id);
            let interfaces = live
                .get("interfaces")
                .and_then(Json::as_array)
                .unwrap_or_default();
            let mut nets = Vec::new();
            for (sid, station) in wifi.iter().filter(|(_, v)| {
                text(v, ".type") == Some("wifi-iface") && text(v, "device") == Some(id)
            }) {
                let runtime = interfaces
                    .iter()
                    .find(|v| text(v, "section") == Some(sid))
                    .unwrap_or(&Json::Null);
                let ifname = wifi_ifname(runtime, id, nets.len() + 1);
                let link = self.devices.device(&ifname);
                nets.push(Network {
                    id: sid,
                    cfg: station,
                    live: runtime,
                    radio: id,
                    ifname,
                    up: flag(child(link, "flags"), "up"),
                    peer: OnceCell::new(),
                    disabled: text(cfg, "disabled") == Some("1")
                        || text(station, "disabled") == Some("1"),
                    radio_config: child(live, "config"),
                });
            }
            radios.push(Radio {
                id,
                cfg,
                live,
                nets,
            });
        }
        radios
    }
}

impl Radio<'_> {
    pub fn preview<'b>(&'b self, id: &'b str, cfg: &'b Json) -> Network<'b> {
        Network {
            id,
            cfg,
            live: &Json::Null,
            radio: self.id,
            ifname: format!("{}.network{}", self.id, self.nets.len() + 1).into(),
            up: false,
            peer: OnceCell::new(),
            disabled: false,
            radio_config: child(self.live, "config"),
        }
    }
    pub fn info(&self) -> &Json {
        child(self.live, "iwinfo")
    }
    pub fn up(&self) -> bool {
        flag(self.live, "up")
    }
    pub fn title(&self) -> String {
        let info = self.info();
        let name = if value(info, "type") == Some("wl") {
            "Broadcom"
        } else {
            value(child(info, "hardware"), "name").unwrap_or("Generic")
        };
        let modes = value(info, "hwmodes_text")
            .map(|m| format!("802.11{m}"))
            .unwrap_or_else(|| "unknown".into());
        format!("{name} {modes}")
    }
}

impl Network<'_> {
    pub fn info(&self) -> &Json {
        child(self.live, "iwinfo")
    }
    pub fn setting(&self, key: &str) -> &str {
        radio_setting(self.live, self.cfg, key)
    }
    pub fn mode(&self) -> &str {
        match self.setting("mode") {
            "" => "ap",
            mode => mode,
        }
    }
    pub fn active_mode(&self) -> &str {
        match value(self.info(), "mode").unwrap_or_else(|| self.mode()) {
            "ap" => "Master",
            "sta" => "Client",
            "adhoc" => "Ad-Hoc",
            "mesh" => "Mesh Point",
            "monitor" => "Monitor",
            v => v,
        }
    }
    pub fn display_mode(&self) -> &str {
        match self.active_mode() {
            "Master" => "Access Point",
            "Master(VLAN)" => "Master (VLAN)",
            v => v,
        }
    }
    pub fn ssid(&self) -> Option<&str> {
        let key = if self.mode() == "mesh" {
            "mesh_id"
        } else {
            "ssid"
        };
        value(child(self.live, "config"), key).or_else(|| text(self.cfg, key))
    }
    pub fn active_ssid(&self) -> &str {
        value(self.info(), "ssid").unwrap_or_else(|| self.setting("ssid"))
    }
    pub fn bssid(&self) -> &str {
        // On a managed interface iwinfo.info can return the local MAC.
        // A configured BSSID is a constraint, not evidence of association.
        if self.active_mode() == "Client" {
            return self.peer.get().map_or("", String::as_str);
        }
        value(self.info(), "bssid").unwrap_or_else(|| self.setting("bssid"))
    }
    pub fn channel(&self) -> Option<String> {
        [self.info(), self.radio_config, self.cfg]
            .into_iter()
            .find_map(|src| {
                num(src, "channel")
                    .filter(|n| *n > 0)
                    .map(|n| n.to_string())
                    .or_else(|| value(src, "channel").map(str::to_owned))
            })
    }
    pub fn associated(&self, disabled: bool) -> bool {
        !disabled
            && !matches!(self.bssid(), "" | "00:00:00:00:00:00")
            && self.channel().is_some()
            && self.active_mode() != "Unknown"
    }
    pub fn country(&self) -> &str {
        value(self.info(), "country")
            .or_else(|| value(self.radio_config, "country"))
            .unwrap_or("00")
    }
    pub fn quality(&self) -> i64 {
        match (num(self.info(), "quality"), num(self.info(), "quality_max")) {
            (Some(v), Some(max)) if v > 0 && max > 0 => {
                (100.0 / max as f64 * v as f64).floor() as i64
            }
            _ => 0,
        }
    }
    pub fn ghz(&self) -> Option<String> {
        num(self.info(), "frequency")
            .filter(|n| *n > 0)
            .map(|n| format!("{:.3}", n as f64 / 1000.0))
    }
    pub fn rate(&self) -> Option<String> {
        num(self.info(), "bitrate")
            .filter(|n| *n > 0)
            .map(|n| (n as f64 / 1000.0).to_string())
    }
}

fn names(data: &Json, key: &str) -> String {
    data.get(key).and_then(Json::as_array).map_or_else(
        || "NONE".into(),
        |v| {
            v.iter()
                .filter_map(Json::as_str)
                .map(str::to_uppercase)
                .collect::<Vec<_>>()
                .join(", ")
        },
    )
}

pub(super) fn encryption(info: &Json) -> String {
    let Some(enc @ Json::Object(_)) = info.get("encryption") else {
        return "-".into();
    };
    if !flag(enc, "enabled") {
        return "None".into();
    }
    let ciphers = names(enc, "ciphers");
    if let Some(wep) = enc.get("wep").and_then(Json::as_array) {
        let has = |s: &str| wep.iter().any(|k| k.as_str() == Some(s));
        let kind = match (has("open"), has("shared")) {
            (true, true) => "Open/Shared",
            (true, false) => "Open System",
            (false, true) => "Shared Auth",
            _ => return "WEP".into(),
        };
        return format!("WEP {kind} ({ciphers})");
    }
    if let Some(versions) = enc.get("wpa").and_then(Json::as_array) {
        let versions = versions
            .iter()
            .filter_map(|v| match v {
                Json::Int(1) => Some("WPA".into()),
                Json::Int(n) => Some(format!("WPA{n}")),
                _ => None,
            })
            .collect::<Vec<String>>();
        if !versions.is_empty() {
            let mixed = if versions.len() > 1 { "mixed " } else { "" };
            return format!(
                "{mixed}{} {} ({ciphers})",
                versions.join("/"),
                names(enc, "authentication")
            );
        }
    }
    "Unknown".into()
}
