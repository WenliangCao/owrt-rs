//! The browser selects an existing UCI identity. It never gets to
//! choose the command, section type, package name or target of a rename.
use super::super::{
    patch::{Delta, Target},
    rows::Journal,
};
use super::{Call, Json, Rows, Session, Status, flag, package, string, text};
use sha2::{Digest, Sha256};

pub(super) struct Config {
    pub wifi: Rows,
    pub network: Rows,
    pub firewall: Rows,
}

pub(super) struct Edit<'a> {
    pub wifi: Journal<'a>,
    pub network: Journal<'a>,
    pub firewall: Journal<'a>,
}

impl Edit<'_> {
    pub fn new() -> Self {
        Self {
            wifi: Journal::new("wireless", vec![]),
            network: Journal::new("network", vec![]),
            firewall: Journal::new("firewall", vec![]),
        }
    }
    pub fn stage(self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        let wifi = self.wifi.prepare_writable(bus, s)?;
        let network = self.network.prepare_writable(bus, s)?;
        let firewall = self.firewall.prepare_writable(bus, s)?;
        network.stage(bus, s)?;
        firewall.stage(bus, s)?;
        wifi.stage(bus, s)
    }
}

impl Config {
    pub fn read(bus: &mut impl Call, s: &Session) -> Result<Self, Status> {
        Ok(Self {
            wifi: Rows::new(package(bus, s, "wireless")?)?,
            network: Rows::new(package(bus, s, "network")?)?,
            firewall: Rows::new(package(bus, s, "firewall")?)?,
        })
    }
    pub fn revision(&self) -> String {
        let mut digest = Sha256::new();
        for hash in [
            self.wifi.revision(&["wifi-device", "wifi-iface"]),
            self.network.revision(&["interface", "device"]),
            self.firewall.revision(&["zone", "defaults"]),
        ] {
            digest.update(hash)
        }
        crate::staging::hex(&digest.finalize())
    }

    pub fn interfaces(&self) -> impl Iterator<Item = (&str, &Json)> {
        self.wifi
            .iter()
            .filter(|(_, v)| text(v, ".type") == Some("wifi-iface"))
    }

    pub fn device(&self, id: &str) -> Result<(&str, &Json), Status> {
        let (name, record) = self.wifi.find(id)?;
        if text(record, ".type") != Some("wifi-device") {
            return Err(Status::Bad);
        }
        Ok((name, record))
    }

    pub fn interface(&self, id: &str) -> Result<(&str, &Json), Status> {
        let (name, record) = self.wifi.find(id)?;
        if text(record, ".type") != Some("wifi-iface") {
            return Err(Status::Bad);
        }
        self.device(text(record, "device").ok_or(Status::Bad)?)?;
        Ok((name, record))
    }

    fn free_names(&self, from: usize) -> impl Iterator<Item = String> {
        (from..)
            .map(|i| format!("wifinet{i}"))
            .filter(|id| self.wifi.find(id).is_err())
    }

    pub fn next_name(&self) -> Result<String, Status> {
        self.free_names(self.interfaces().count())
            .next()
            .ok_or(Status::Bad)
    }

    pub fn needs_migration(&self) -> bool {
        self.interfaces().any(|(_, v)| flag(v, ".anonymous"))
    }

    fn renames(&self) -> impl Iterator<Item = (&str, String)> {
        self.interfaces()
            .filter_map(|(id, v)| flag(v, ".anonymous").then_some(id))
            .zip(self.free_names(0))
    }

    pub fn migrate(&self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        for (section, name) in self.renames() {
            s.invoke(
                bus,
                "uci",
                "rename",
                [
                    ("config", string("wireless")),
                    ("section", string(section)),
                    ("name", string(name)),
                ],
            )
            .map_err(Status::Ubus)?;
        }
        Ok(())
    }

    // A freshly added network previews an enabled radio. A toggle there
    // disables that new network, not a previously disabled radio's siblings.
    pub fn switch(
        &self,
        (radio, device): (&str, &Json),
        iface: Option<(&str, &Json)>,
        net: &mut Delta,
        power: &mut Delta,
    ) {
        let off = |v: &Json| text(v, "disabled") == Some("1");
        let enable = iface.is_some_and(|(_, row)| off(row) || off(device));
        net.change(
            "disabled",
            iface.and_then(|(_, v)| v.get("disabled")),
            (!enable).then(|| string("1")),
        );
        let last = !self.interfaces().any(|(other, v)| {
            Some(other) != iface.map(|(id, _)| id) && text(v, "device") == Some(radio) && !off(v)
        });
        if enable || last || iface.is_none() {
            power.change(
                "disabled",
                device.get("disabled"),
                (!enable && last).then(|| string("1")),
            );
        }
    }

    pub fn toggle(&self, id: &str) -> Result<Edit<'_>, Status> {
        let iface = self.interface(id)?;
        let radio = self.device(text(iface.1, "device").ok_or(Status::Bad)?)?;
        let mut edit = Edit::new();
        let mut net = Target::new("wireless", iface.0);
        let mut device = Target::new("wireless", radio.0);
        self.switch(radio, Some(iface), &mut net.delta, &mut device.delta);
        edit.wifi.updates.extend([net, device]);
        Ok(edit)
    }

    pub fn remove(&self, id: &str) -> Result<Edit<'_>, Status> {
        let (id, _) = self.interface(id)?;
        let mut edit = Edit::new();
        edit.wifi.remove.push(id);
        Ok(edit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;

    fn sample(anonymous: bool, mask: u8) -> Config {
        let mut items = Vec::new();
        for (i, (name, kind, device)) in [
            ("radio0", "wifi-device", ""),
            ("ap", "wifi-iface", "radio0"),
            ("sta", "wifi-iface", "radio0"),
            ("radio1", "wifi-device", ""),
            ("wifinet0", "wifi-iface", "radio1"),
            ("wifinet2", "other", ""),
            ("lost", "wifi-iface", "missing"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut fields = vec![
                (".name".into(), string(name)),
                (".type".into(), string(kind)),
                (".index".into(), Json::Int(i as i64)),
                ("device".into(), string(device)),
                (
                    ".anonymous".into(),
                    Json::Bool(anonymous && matches!(i, 1 | 2)),
                ),
            ];
            if mask & (1 << i) != 0 {
                fields.push(("disabled".into(), string("1")))
            }
            items.push((name.to_owned(), Json::Object(fields)));
        }
        let empty = || Rows::new(parse("{}").unwrap()).unwrap();
        Config {
            wifi: Rows::new(Json::Object(items)).unwrap(),
            network: empty(),
            firewall: empty(),
        }
    }
    #[test]
    fn migration_avoids_every_section_kind_and_new_networks_count_all_siblings() {
        let c = sample(true, 0);
        assert!(c.needs_migration());
        assert_eq!(
            c.renames().collect::<Vec<_>>(),
            [
                ("ap", "wifinet1".to_string()),
                ("sta", "wifinet3".to_string())
            ]
        );
        assert_eq!(c.next_name().unwrap(), "wifinet4");
    }
    #[test]
    fn toggle_is_local_to_one_radio_and_observes_all_sibling_bits() {
        for mask in 0..32 {
            let c = sample(false, mask);
            let changes = c.toggle("ap").unwrap().wifi.updates;
            let enabling = mask & 3 != 0;
            assert_eq!(changes.len(), 2);
            for (i, target) in changes.iter().enumerate() {
                let originally_off = mask & (if i == 0 { 2 } else { 1 }) != 0;
                assert_eq!(
                    target.delta.remove.len(),
                    usize::from(enabling && originally_off)
                );
                assert_eq!(
                    target.delta.set.len(),
                    usize::from(!enabling && (i == 0 || mask & 4 != 0))
                );
            }
            let (mut added, mut device) = (Delta::default(), Delta::default());
            c.switch(c.device("radio0").unwrap(), None, &mut added, &mut device);
            assert_eq!(added.set, [("disabled".into(), string("1"))]);
            let last = mask & 6 == 6;
            assert_eq!(device.set.len(), usize::from(last && mask & 1 == 0));
            assert_eq!(device.remove.len(), usize::from(!last && mask & 1 != 0));
            for bad in ["radio0", "wifinet2", "lost", "unknown", ""] {
                assert!(c.toggle(bad).is_err() && c.remove(bad).is_err())
            }
        }
    }
}
