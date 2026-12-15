//! procd subscriptions reflect the configured addresses, including disabled
//! instances. A wildcard bind needs no subscription; one unresolved specific
//! bind switches the whole set to a single catch-all.

use super::words;
use crate::config::load;
use crate::wire::Registration;
use owrt_ubus::msg::MAX_MSGLEN;
use owrt_uci::Section;
use std::collections::{BTreeMap, BTreeSet};
use std::io;

fn address(bind: &str) -> Option<&str> {
    if bind.starts_with("0.0.0.0:") || bind.starts_with("[::]:") {
        return None;
    }
    if let Some(v6) = bind.strip_prefix('[') {
        let (address, _) = v6.split_once("]:")?;
        return (!address.is_empty()).then_some(address);
    }
    let (v4, _) = bind.split_once(':')?;
    (v4.bytes().filter(|&c| c == b'.').count() >= 3).then_some(v4)
}

fn events(addresses: &[&str], network: &[Section]) -> io::Result<Vec<String>> {
    let mut names = BTreeMap::<_, Vec<_>>::new();
    for iface in network.iter().filter(|s| s.ty == "interface") {
        for ip in words(iface, "ipaddr") {
            names.entry(ip).or_default().push(iface.name.as_str());
        }
    }
    if addresses.iter().any(|ip| !names.contains_key(ip)) {
        return Ok(vec!["interface.*.up".into()]);
    }
    // Duplicate addresses and duplicate interface entries multiply.
    // Bound expansion by a lower bound on the *actual message*, not
    // an arbitrary limit on the number of addresses supported.
    let mut room = MAX_MSGLEN;
    let mut events = vec![];
    for ip in addresses {
        for name in &names[ip] {
            let event = format!("interface.{name}.up");
            room = room
                .checked_sub(event.len() + "/etc/init.d/uhttpd".len())
                .ok_or_else(|| io::Error::other("too many uhttpd subscriptions"))?;
            events.push(event);
        }
    }
    Ok(events)
}

pub(super) fn register(reg: &mut Registration, httpd: &[Section]) -> io::Result<()> {
    const SCRIPT: &str = "/etc/init.d/uhttpd";
    reg.reload(&["uhttpd"]);
    reg.raw(
        "acme.renew".into(),
        5000,
        vec![SCRIPT.into(), "reload".into()],
    );
    // Upstream sorts/uniques each section, not the entire package.
    let mut ips = vec![];
    for section in httpd.iter().filter(|s| s.ty == "uhttpd") {
        let unique = words(section, "listen_http")
            .chain(words(section, "listen_https"))
            .filter_map(address)
            .collect::<BTreeSet<_>>();
        ips.extend(unique);
    }
    if !ips.is_empty() {
        for event in events(&ips, &load("network")?)? {
            reg.raw(event, 1000, vec![SCRIPT.into(), "start".into()]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iface(name: &str, addr: &str) -> Section {
        Section {
            name: name.into(),
            ty: "interface".into(),
            anonymous: false,
            options: vec![owrt_uci::Opt {
                name: "ipaddr".into(),
                value: owrt_uci::OptionValue::Str(addr.into()),
            }],
        }
    }

    #[test]
    fn exact_owners_keep_uci_order_but_one_unknown_supersedes_all() -> io::Result<()> {
        let a = "192.0.2.5";
        let b = "192.0.2.6";
        let network = [
            iface("west", a),
            iface("east", a),
            iface("other", "192.0.2.6/24"),
        ];
        assert_eq!(
            events(&[a, a], &network)?,
            [
                "interface.west.up",
                "interface.east.up",
                "interface.west.up",
                "interface.east.up"
            ]
        );
        assert_eq!(events(&[a, b], &network)?, ["interface.*.up"]);
        Ok(())
    }

    #[test]
    fn binds_are_not_routes_or_prefixes() {
        for wildcard in ["80", "0.0.0.0:80", "[::]:443", "localhost:80", "[bad]"] {
            assert_eq!(address(wildcard), None);
        }
        assert_eq!(address("192.0.2.3:80"), Some("192.0.2.3"));
        assert_eq!(address("[2001:db8::f]:443"), Some("2001:db8::f"));
        assert_eq!(
            events(&["192.0.2.3", "2001:db8::f"], &[]).unwrap(),
            ["interface.*.up"]
        );
    }
}
