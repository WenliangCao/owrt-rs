//! LuCI offers the union of configured and live interfaces, including
//! pending network edits. Only retain names from UCI, not interface
//! configuration or credentials. Device badges belong to the live snapshot.
use super::{members, text};
use crate::{
    bus::{Call, string},
    overview::Network,
    session::Session,
};
use owrt_ubus::json::Json;
use std::collections::BTreeSet;

pub(super) struct Bindings {
    pub links: Network,
    inactive: Vec<String>,
}

impl Bindings {
    pub fn read(bus: &mut impl Call, s: &Session) -> Self {
        let links = Network::links(bus, s);
        let configured = s
            .invoke(
                bus,
                "uci",
                "get",
                [("config", string("network")), ("type", string("interface"))],
            )
            .ok();
        let inactive = configured
            .as_ref()
            .and_then(|c| c.get("values"))
            .map(|rows| missing(rows, links.bindings().map(|(name, _)| name)))
            .unwrap_or_default();
        Self { links, inactive }
    }
    pub fn bindings(&self) -> impl Iterator<Item = (&str, &str)> {
        self.links
            .bindings()
            .chain(self.inactive.iter().map(|name| (name.as_str(), "")))
    }
}

fn missing<'a>(config: &Json, live: impl Iterator<Item = &'a str>) -> Vec<String> {
    let active: BTreeSet<_> = live.collect();
    members(config)
        .iter()
        .filter(|(id, row)| {
            !id.is_empty()
                && id != "loopback"
                && text(row, ".type") == Some("interface")
                && !active.contains(id.as_str())
        })
        .map(|(id, _)| id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_pending_interface_names_supplement_active_links() {
        let config=owrt_ubus::json::parse(r#"{"lan":{".type":"interface"},"guest":{".type":"interface","other":"private"},"loopback":{".type":"interface"},"option":{".type":"device"}}"#).unwrap();
        assert_eq!(missing(&config, ["lan", "dynamic"].into_iter()), ["guest"]);
    }
}
