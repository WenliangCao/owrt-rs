//! Decode static bridge membership before any device is claimed. Keep port order for ubus.
use super::{b_opt, config_integer, l_opt, s_opt, Config, ConfigError, Package, Section};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Vlan {
    pub local: bool,
    pub ports: Vec<Port>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Port {
    pub name: String,
    pub tagged: bool,
    pub primary: bool,
}

fn row(s: &Section, bridge: &str) -> Option<(u16, Vlan)> {
    let vid = config_integer(&s_opt(s, "vlan")?)?;
    if !(1..=4094).contains(&vid) {
        return None;
    }
    let mut ports = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in l_opt(s, "ports") {
        let (name, mode) = raw.split_once(':').unwrap_or((&raw, ""));
        if matches!(name, "" | "." | "..")
            || name == bridge
            || name.len() >= 16
            || name
                .chars()
                .any(|ch| ch == '/' || ch.is_control() || ch.is_whitespace())
            || !matches!(mode, "" | "u" | "u*" | "*" | "t" | "t*")
            || !seen.insert(name.to_owned())
        {
            return None;
        }
        ports.push(Port {
            name: name.to_owned(),
            tagged: mode.starts_with('t'),
            primary: mode.ends_with('*'),
        });
    }
    Some((
        vid as u16,
        Vlan {
            local: b_opt(s, "local").unwrap_or(true),
            ports,
        },
    ))
}

pub(super) fn attach(pkg: &Package, cfg: &mut Config) {
    let mut primary = BTreeSet::new();
    let mut invalid = BTreeSet::new();
    for s in pkg.sections.iter().filter(|s| s.ty == "bridge-vlan") {
        let device = s_opt(s, "device").unwrap_or_default();
        let error = |message: &str| ConfigError {
            section: format!("bridge-vlan '{}'", s.name),
            message: message.to_owned(),
        };
        let Some(bridge) = cfg
            .devices
            .iter_mut()
            .find(|d| d.name == device && d.kind.as_deref() == Some("bridge"))
        else {
            cfg.warnings.push(error("no matching bridge"));
            continue;
        };
        bridge.vlan_filtering.get_or_insert(true);
        if let Some((vid, vlan)) = row(s, &device) {
            if !bridge.vlans.contains_key(&vid)
                && vlan
                    .ports
                    .iter()
                    .filter(|p| p.primary)
                    .all(|p| primary.insert((device.clone(), p.name.clone())))
            {
                for port in &vlan.ports {
                    if !bridge.ports.contains(&port.name) {
                        bridge.ports.push(port.name.clone());
                    }
                }
                bridge.vlans.insert(vid, vlan);
                continue;
            }
        }
        invalid.insert(device);
        cfg.errors
            .push(error("invalid or duplicate VLAN ID, port or PVID"));
    }
    // Reload rejects the whole change. At boot keep unrelated bridges available
    // without ever joining the affected ports together on the default VLAN.
    for bridge in cfg.devices.iter_mut().filter(|d| invalid.contains(&d.name)) {
        bridge.ports.clear();
        bridge.vlans.clear();
        bridge.vlan_filtering = Some(true);
    }
}
