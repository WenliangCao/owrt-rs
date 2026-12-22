//! Two exact field sets, bound to the UCI revision from inspect. Validate
//! all data and resolve references before preparing any rpcd changes.
use super::super::{
    config::Edit,
    options::{Catalog, Tab},
};
use super::{
    Call, Config, Control, Json, Page, Renderer, Session, State, Status, Subject, object, string,
    text, values,
};
use crate::system::{
    check::wireless::{incompatible, option_problem, protected_default, visible},
    files, members,
    patch::{Delta, Target},
};
use std::collections::BTreeSet;

enum Reference<'a> {
    Network,
    File(&'a str),
}

struct Input<'a> {
    device: &'a Json,
    net: &'a Json,
}

impl<'a> Input<'a> {
    fn read(input: &'a Json) -> Result<Self, Status> {
        let Some([device @ Json::Object(_), net @ Json::Object(_)]) = input.as_array() else {
            return Err(Status::Bad);
        };
        Ok(Self { device, net })
    }
    fn get(&self, key: &str) -> Option<&'a str> {
        text(
            if matches!(key, "band" | "channel" | "rxldpc" | "htmode") {
                self.device
            } else {
                self.net
            },
            key,
        )
    }
    fn check(&self, catalog: &Catalog) -> Result<(), Status> {
        let mode = self.get("mode").ok_or(Status::Bad)?;
        let enc = self.get("encryption").unwrap_or("");
        if incompatible(mode, enc, self.get("ocv").unwrap_or("")).is_some()
            || !catalog.support.allowed(mode, enc)
        {
            return Err(Status::Bad);
        }
        if matches!(
            self.get("auth"),
            Some("PAP" | "CHAP" | "MSCHAP" | "MSCHAPV2")
        ) && self.get("eap_type") != Some("ttls")
        {
            return Err(Status::Bad);
        }
        if !catalog.support.bundle()
            && ["ca_cert_usesystem", "ca_cert2_usesystem"]
                .iter()
                .any(|k| self.get(k) == Some("1"))
        {
            return Err(Status::Bad);
        }
        Ok(())
    }
    fn parse(
        &self,
        tabs: &[Tab],
        device: bool,
        row: &Json,
        delta: &mut Delta,
        mut resolve: impl FnMut(Reference<'_>, &mut Delta) -> Result<(), Status>,
    ) -> Result<(), Status> {
        let form = if device { self.device } else { self.net };
        let mut expected = if device { 4 } else { 0 };
        for f in tabs.iter().flat_map(|t| &t.fields) {
            let key = f.key;
            let active = visible(key, |k| self.get(k));
            if active != form.get(key).is_some() {
                return Err(Status::Bad);
            }
            if key == "encryption" {
                self.security(row, delta)?
            }
            if !active {
                // Synthetic controls have no option of their own. A MAC
                // filter may be temporarily disabled without losing its list.
                if !matches!(
                    key,
                    "maclist" | "_wpa_key" | "_wep_key" | "cipher" | "encryption"
                ) {
                    delta.change(key, row.get(key), None);
                }
                continue;
            }
            expected += 1;
            let raw = text(form, key).unwrap_or("");
            let mut value = f.parse_with(form, option_problem)?;
            match key {
                "network" => {
                    resolve(Reference::Network, delta)?;
                    continue;
                }
                "cipher" | "encryption" | "_wep_key" | "_wpa_key" => continue,
                "mode" => {
                    let wd = raw.strip_suffix("-wds");
                    delta.change("wds", row.get("wds"), wd.map(|_| string("1")));
                    value = Some(string(wd.unwrap_or(raw)));
                }
                // Disabled means absent, not an explicit option with value "0".
                "time_advertisement" if raw == "0" => value = None,
                "ieee80211w" if raw == protected_default(self.get("encryption").unwrap_or("")) => {
                    value = None
                }
                "mesh_fwding" | "ft_psk_generate_local" => value = Some(string(raw)),
                "mesh_rssi_threshold" if raw.is_empty() => return Err(Status::Bad),
                "key1" | "key2" | "key3" | "key4"
                    if matches!(raw.encode_utf16().count(), 5 | 13) =>
                {
                    value = Some(string(format!("s:{raw}")))
                }
                "gcmp256" | "sae_ext_key" => {
                    let default = if self.get("encryption") == Some("sae-compat")
                        && self.get("htmode").is_some_and(|v| v.starts_with("EHT"))
                    {
                        "1"
                    } else {
                        "0"
                    };
                    value = (raw != default).then(|| string(raw));
                }
                _ if matches!(f.kind, Control::File(_))
                    && !raw.is_empty()
                    && text(row, key) != Some(raw) =>
                {
                    resolve(Reference::File(raw), delta)?
                }
                _ => {}
            }
            delta.change(key, row.get(key), value);
        }
        if members(form).len() != expected {
            return Err(Status::Bad);
        }
        Ok(())
    }

    fn security(&self, row: &Json, delta: &mut Delta) -> Result<(), Status> {
        let enc = self.get("encryption");
        let cipher = self.get("cipher").filter(|&v| v != "auto");
        let auth = enc.map(|auth| match cipher {
            Some(cipher) => string(format!("{auth}+{cipher}")),
            None => string(auth),
        });
        delta.change("encryption", row.get("encryption"), auth);
        let key = self
            .get("_wpa_key")
            .or_else(|| self.get("_wep_key"))
            .filter(|k| !k.is_empty());
        // Do not turn an absent secret into a successful PSK profile.
        // Retain a configured passphrase file instead of clearing it.
        if self.get("_wpa_key") == Some("") && text(row, "wpa_psk_file").is_none() {
            return Err(Status::Bad);
        }
        delta.change("key", row.get("key"), key.map(string));
        Ok(())
    }
}

fn bridge(cfg: &Config, iface: &Json) -> bool {
    if text(iface, "type") == Some("bridge") {
        return true;
    }
    let Some(mut name) = text(iface, "device") else {
        return false;
    };
    let mut visited = BTreeSet::new();
    while visited.insert(name) {
        if let Some((_, device)) = cfg
            .network
            .iter()
            .find(|(_, d)| text(d, ".type") == Some("device") && text(d, "name") == Some(name))
        {
            match text(device, "type") {
                Some("bridge") => return true,
                Some("8021q" | "8021ad") => {
                    if let Some(parent) = text(device, "ifname") {
                        name = parent;
                        continue;
                    }
                }
                _ => {}
            }
        }
        let Some((base, vid)) = name.rsplit_once('.') else {
            return false;
        };
        if vid.parse::<u16>().is_err() {
            return false;
        }
        name = base;
    }
    false
}

fn attach<'a>(
    cfg: &'a Config,
    edit: &mut Edit<'a>,
    row: &Json,
    form: &Json,
    delta: &mut Delta,
) -> Result<(), Status> {
    let old = values(row, "network");
    let names = values(form, "network");
    let mut unique = BTreeSet::new();
    if names.iter().any(|&n| n == "loopback" || !unique.insert(n)) {
        return Err(Status::Bad);
    }
    let mut next = old
        .iter()
        .copied()
        .filter(|&v| unique.contains(v))
        .collect::<Vec<_>>();
    for name in names.into_iter().filter(|name| !old.contains(name)) {
        if let Ok((id, current)) = cfg.network.find(name) {
            if text(current, ".type") != Some("interface")
                || !matches!(
                    text(current, "proto"),
                    None | Some("none" | "dhcp" | "dhcpv6" | "static")
                )
            {
                return Err(Status::Bad);
            }
            if !values(current, "device").is_empty() && !bridge(cfg, current) {
                let mut target = Target::new("network", id);
                target
                    .delta
                    .change("type", current.get("type"), Some(string("bridge")));
                edit.network.updates.push(target);
            }
        } else {
            edit.network.named_values(
                &cfg.network,
                "interface",
                name,
                object([("proto", string("none"))]),
            )?;
        }
        next.push(name);
    }
    if next != old {
        let value = if next.is_empty() {
            None
        } else if matches!(row.get("network"), Some(Json::Array(_))) {
            Some(Json::Array(next.into_iter().map(string).collect()))
        } else {
            Some(string(next.join(" ")))
        };
        delta.change("network", row.get("network"), value);
    }
    Ok(())
}

pub(in crate::system::wireless) fn plan<'a>(
    p: &Page,
    bus: &mut impl Call,
    s: &Session,
    cfg: &'a Config,
    id: &str,
    raw: &Json,
    op: &str,
) -> Result<Edit<'a>, Status> {
    let (add, toggle) = match op {
        "edit" => (false, false),
        "add" => (true, false),
        "edit-toggle" => (false, true),
        "add-toggle" => (true, true),
        _ => return Err(Status::Bad),
    };
    let input = Input::read(raw)?;
    let subject = Subject::find(cfg, id, add)?;
    let mut edit = Edit::new();
    let mut device = Target::new("wireless", subject.radio);
    let row = subject.iface.map(|(_, row)| row).unwrap_or(&Json::Null);
    let mut delta = Delta::default();
    // The journal is observable before Apply. A power action touches
    // the interface first; normal Save visits device then interface.
    if toggle {
        cfg.switch(
            (subject.radio, subject.device),
            subject.iface,
            &mut delta,
            &mut device.delta,
        );
    } else if add {
        device
            .delta
            .change("disabled", subject.device.get("disabled"), None);
    }
    subject.open(cfg, &State::read(bus, s), |ctx| {
        let catalog = ctx.load(
            &Renderer {
                page: p,
                disabled: "",
            },
            bus,
            s,
            false,
        )?;
        input.check(&catalog)?;
        catalog
            .spectrum
            .plan(subject.device, input.device, &mut device.delta)?;
        input.parse(
            &catalog.radio,
            true,
            subject.device,
            &mut device.delta,
            |_, _| Err(Status::Bad),
        )?;
        input.parse(
            &catalog.interface,
            false,
            row,
            &mut delta,
            |reference, target| match reference {
                Reference::File(path) => files::select(bus, s, path),
                Reference::Network => attach(cfg, &mut edit, row, input.net, target),
            },
        )
    })?;
    if let Some((name, _)) = subject.iface {
        let mut target = Target::new("wireless", name);
        target.delta = delta;
        edit.wifi.updates.extend(if toggle {
            [target, device]
        } else {
            [device, target]
        });
    } else {
        // Add's draft starts with a device, AP mode, SSID and security
        // choice. Keep those first without staging an incomplete section.
        delta.set.push(("device".into(), string(subject.radio)));
        delta.set.sort_by_key(|(key, _)| match key.as_str() {
            "device" => 0,
            "mode" => 1,
            "ssid" => 2,
            "encryption" => 3,
            _ => 4,
        });
        edit.wifi.named_values(
            &cfg.wifi,
            "wifi-iface",
            &cfg.next_name()?,
            Json::Object(delta.set),
        )?;
        edit.wifi.updates.push(device);
    }
    Ok(edit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    fn json(raw: &str) -> Json {
        parse(raw).unwrap()
    }
    #[test]
    fn disabling_time_advertisement_removes_it_without_creating_a_default() {
        use crate::system::control::field;
        let key = "time_advertisement";
        let tab = Tab {
            name: "roaming",
            title: "Roaming",
            fields: vec![field(
                key,
                key,
                Control::Select(vec![
                    ("0".into(), "Disabled".into()),
                    ("2".into(), "Enabled".into()),
                ]),
            )],
        };
        let absent = json("{}");
        let enabled = object([(key, string("2"))]);
        for (row, raw, set, remove) in [
            (&absent, "0", false, false),
            (&enabled, "0", false, true),
            (&enabled, "2", false, false),
            (&absent, "2", true, false),
            (&absent, "1", false, false),
        ] {
            let body = Json::Array(vec![absent.clone(), object([(key, string(raw))])]);
            let mut delta = Delta::default();
            let result = Input::read(&body).unwrap().parse(
                std::slice::from_ref(&tab),
                false,
                row,
                &mut delta,
                |_, _| Err(Status::Bad),
            );
            assert_eq!(result.is_ok(), raw != "1");
            assert_eq!(
                delta.set,
                if set {
                    vec![(key.into(), string("2"))]
                } else {
                    vec![]
                }
            );
            assert_eq!(
                delta.remove,
                if remove { vec![string(key)] } else { vec![] }
            );
        }
    }
    #[test]
    fn cipher_and_key_are_owned_by_one_setting() {
        let old = json(r#"{"encryption":"psk+aes","key":"old example"}"#);
        for (raw, auth, key) in [
            (
                r#"[{},{"encryption":"sae","cipher":"ccmp","_wpa_key":"new example"}]"#,
                "sae+ccmp",
                true,
            ),
            (r#"[{},{"encryption":"owe"}]"#, "owe", false),
            (
                r#"[{},{"encryption":"psk2","cipher":"auto","ppsk":"1"}]"#,
                "psk2",
                false,
            ),
        ] {
            let body = json(raw);
            let mut delta = Delta::default();
            Input::read(&body)
                .unwrap()
                .security(&old, &mut delta)
                .unwrap();
            assert!(delta.set.contains(&("encryption".into(), string(auth))));
            assert_eq!(delta.remove.contains(&string("key")), !key);
        }
    }
    #[test]
    fn security_changes_precede_management_frame_controls_in_the_journal() {
        use crate::system::control::field;
        let old = json(r#"{"mode":"ap","ssid":"example","encryption":"none"}"#);
        let data = json(
            r#"[{},{"mode":"ap","ssid":"example","encryption":"sae-mixed","_wpa_key":"new example","ieee80211w":"2","ocv":"1"}]"#,
        );
        let tab = Tab {
            name: "encryption",
            title: "Wireless Security",
            fields: [
                "mode",
                "ssid",
                "encryption",
                "_wpa_key",
                "ieee80211w",
                "ocv",
            ]
            .into_iter()
            .map(|key| field(key, key, Control::Text))
            .collect(),
        };
        let mut delta = Delta::default();
        Input::read(&data)
            .unwrap()
            .parse(&[tab], false, &old, &mut delta, |_, _| Err(Status::Bad))
            .unwrap();
        assert_eq!(
            delta
                .set
                .iter()
                .map(|(k, _)| k.as_str())
                .collect::<Vec<_>>(),
            ["encryption", "key", "ieee80211w", "ocv"]
        );
        assert!(delta.remove.is_empty());
    }
    #[test]
    fn never_interpret_part_of_a_malformed_edit_as_a_valid_form() {
        for raw in ["[]", "[{},{} ,{}]", "[[],{}]", "[{},null]", "{}"] {
            assert!(Input::read(&json(raw)).is_err());
        }
    }
}
