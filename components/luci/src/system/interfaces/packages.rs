//! The interface owns references in several UCI packages, not the referenced
//! devices. Validate and authorize the entire edit before staging any part.
use super::super::{
    package,
    patch::Target,
    rows::{Journal, Rows},
    text, values,
};
use crate::{
    bus::{Call, string},
    cgi::Status,
    session::Session,
};
use owrt_ubus::{json::Json, status};
use sha2::{Digest, Sha256};

pub(super) struct Packages {
    pub network: Rows,
    pub dhcp: Rows,
    pub firewall: Rows,
    pub wireless: Rows,
    pub luci: Rows,
}

fn optional(bus: &mut impl Call, s: &Session, name: &str) -> Result<Rows, Status> {
    match package(bus, s, name) {
        Err(Status::Ubus(status::NOT_FOUND)) => Rows::new(Json::Object(Vec::new())),
        other => Rows::new(other?),
    }
}

impl Packages {
    pub(super) fn read(bus: &mut impl Call, s: &Session) -> Result<Self, Status> {
        Ok(Self {
            network: Rows::new(package(bus, s, "network")?)?,
            dhcp: optional(bus, s, "dhcp")?,
            firewall: optional(bus, s, "firewall")?,
            wireless: optional(bus, s, "wireless")?,
            luci: Rows::new(package(bus, s, "luci")?)?,
        })
    }

    pub(super) fn revision(&self) -> String {
        let mut digest = Sha256::new();
        for hash in [
            self.network.revision(&[
                "interface",
                "device",
                "bridge-vlan",
                "globals",
                "alias",
                "route",
                "route6",
                "rule",
                "rule6",
                "dsl",
                "atm-bridge",
            ]),
            self.dhcp.revision(&["dhcp", "host", "odhcpd"]),
            self.firewall.revision(&["zone", "defaults"]),
            self.wireless.revision(&["wifi-iface"]),
            self.luci.revision(&["ifstate"]),
        ] {
            digest.update(hash)
        }
        crate::staging::hex(&digest.finalize())
    }

    pub(super) fn interface<'a>(&'a self, name: &str) -> Result<(&'a str, &'a Json), Status> {
        let (id, row) = self.network.find(name)?;
        if id == "loopback" || text(row, ".type") != Some("interface") {
            return Err(Status::Bad);
        }
        Ok((id, row))
    }

    pub(super) fn remove(&self, name: &str) -> Result<Edit<'_>, Status> {
        let (name, _) = self.interface(name)?;
        let mut edit = Edit::new();
        edit.network.remove.push(name);
        for (id, row) in self.network.iter() {
            let remove = match text(row, ".type") {
                Some("alias" | "route" | "route6") => text(row, "interface") == Some(name),
                Some("rule" | "rule6") => {
                    text(row, "in") == Some(name) || text(row, "out") == Some(name)
                }
                _ => false,
            };
            if remove {
                edit.network.remove.push(id);
            }
        }
        for (rows, kind, journal) in [
            (&self.dhcp, "dhcp", &mut edit.dhcp),
            (&self.luci, "ifstate", &mut edit.luci),
        ] {
            for (id, row) in rows.iter() {
                if text(row, ".type") == Some(kind) && text(row, "interface") == Some(name) {
                    journal.remove.push(id);
                }
            }
        }
        for (rows, config, kind, journal) in [
            (&self.firewall, "firewall", "zone", &mut edit.firewall),
            (&self.wireless, "wireless", "wifi-iface", &mut edit.wireless),
        ] {
            for (id, row) in rows.iter().filter(|(_, r)| text(r, ".type") == Some(kind)) {
                let mut members = values(row, "network");
                if !members.contains(&name) {
                    continue;
                }
                members.retain(|n| *n != name);
                let value = if members.is_empty() {
                    None
                } else if kind == "zone" {
                    Some(Json::Array(members.into_iter().map(string).collect()))
                } else {
                    Some(string(members.join(" ")))
                };
                let mut target = Target::new(config, id);
                target.delta.change("network", row.get("network"), value);
                journal.updates.push(target);
            }
        }
        Ok(edit)
    }
}

pub(super) struct Edit<'a> {
    pub network: Journal<'a>,
    pub dhcp: Journal<'a>,
    pub firewall: Journal<'a>,
    wireless: Journal<'a>,
    luci: Journal<'a>,
}

impl Edit<'_> {
    pub(super) fn new() -> Self {
        let empty = |name| Journal::new(name, Vec::new());
        Self {
            network: empty("network"),
            dhcp: empty("dhcp"),
            firewall: empty("firewall"),
            wireless: empty("wireless"),
            luci: empty("luci"),
        }
    }
    pub(super) fn stage(self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        let mut ready = Vec::new();
        for journal in [
            self.network,
            self.dhcp,
            self.firewall,
            self.wireless,
            self.luci,
        ] {
            ready.push(journal.prepare_writable(bus, s)?);
        }
        for journal in ready {
            journal.stage(bus, s)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::{Rpc, object};
    fn rows(text: &str) -> Rows {
        Rows::new(owrt_ubus::json::parse(text).unwrap()).unwrap()
    }
    fn sample() -> Packages {
        Packages {
            network: rows(
                r#"{
              "loopback":{".index":0,".name":"loopback",".type":"interface"},
              "lan":{".index":1,".name":"lan",".type":"interface","device":"br-lan"},
              "keep":{".index":2,".name":"keep",".type":"route","interface":"other"},
              "old":{".index":3,".name":"old",".type":"route6","interface":"lan"},
              "source":{".index":4,".name":"source",".type":"rule6","in":"lan"},
              "dest":{".index":5,".name":"dest",".type":"rule","out":"lan"},
              "alias":{".index":6,".name":"alias",".type":"alias","interface":"lan"},
              "dev":{".index":7,".name":"dev",".type":"device","name":"br-lan"}
            }"#,
            ),
            dhcp: rows(
                r#"{"server":{".index":0,".name":"server",".type":"dhcp","interface":"lan"}}"#,
            ),
            firewall: rows(
                r#"{
               "first":{".index":0,".name":"first",".type":"zone","network":"lan"},
               "second":{".index":1,".name":"second",".type":"zone","network":["lan2","lan","a","lan"]},
               "other":{".index":2,".name":"other",".type":"zone","network":"lan3"}
            }"#,
            ),
            wireless: rows(
                r#"{"w":{".index":0,".name":"w",".type":"wifi-iface","network":["lan2","lan","lan3"]}}"#,
            ),
            luci: rows(
                r#"{"state":{".index":0,".name":"state",".type":"ifstate","interface":"lan"}}"#,
            ),
        }
    }
    #[test]
    fn removal_is_by_role_not_substring_and_keeps_each_representation() {
        let cfg = sample();
        for id in ["loopback", "dev", "old", "notpresent"] {
            assert!(cfg.remove(id).is_err());
        }
        let plan = cfg.remove("lan").unwrap();
        assert_eq!(
            plan.network.remove,
            ["lan", "old", "source", "dest", "alias"]
        );
        assert_eq!(plan.dhcp.remove, ["server"]);
        assert_eq!(plan.luci.remove, ["state"]);
        assert_eq!(plan.firewall.updates.len(), 2);
        assert_eq!(plan.firewall.updates[0].delta.remove, [string("network")]);
        assert_eq!(
            plan.firewall.updates[1].delta.set[0].1,
            Json::Array(vec![string("lan2"), string("a")])
        );
        assert_eq!(plan.wireless.updates[0].delta.set[0].1, string("lan2 lan3"));
    }
    struct Restrict(&'static str);
    impl Call for Restrict {
        fn call(&mut self, obj: &str, method: &str, args: Json) -> Rpc<Json> {
            assert_eq!(
                (obj, method),
                ("session", "access"),
                "no writes before last grant"
            );
            let allowed =
                text(&args, "object") != Some(self.0) && text(&args, "function") != Some(self.0);
            Ok(object([("access", Json::Bool(allowed))]))
        }
    }
    #[test]
    fn late_package_or_method_denial_precedes_the_first_mutation() {
        let cfg = sample();
        let s = Session {
            id: "test".into(),
            token: "unused".into(),
            acl: Json::Null,
        };
        for denied in [
            "luci", "dhcp", "firewall", "wireless", "network", "delete", "set",
        ] {
            assert!(matches!(
                cfg.remove("lan").unwrap().stage(&mut Restrict(denied), &s),
                Err(Status::Forbidden)
            ));
        }
    }
}
