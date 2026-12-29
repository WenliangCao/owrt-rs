//! Policy routing. The kernel resolves ties in insertion order and treats
//! omitted selectors on delete as wildcards. Reconcile a changed priority as
//! an ordered group and always include both its priority and owner on delete.
use crate::config::rule::Rule;
use crate::interface::{self, Interface, State};
use crate::netlink::{self, Attrs, Netlink};
use crate::{logging, sys, Netifd};
use std::collections::BTreeMap;
use std::io;
use std::net::IpAddr;

// Linux UAPI linux/fib_rules.h and linux/rtnetlink.h.
const RTM_GETRULE: u16 = 34;
const FRA_DST: u16 = 1;
const FRA_GOTO: u16 = 4;
const FRA_FWMARK: u16 = 10;
const FRA_SUPPRESS_PREFIXLEN: u16 = 14;
const FRA_TABLE: u16 = 15;
const FRA_FWMASK: u16 = 16;
const FRA_OIFNAME: u16 = 17;
const FRA_UID_RANGE: u16 = 20;
const FRA_PROTOCOL: u16 = 21;
const FRA_IP_PROTO: u16 = 22;
const FRA_SPORT_RANGE: u16 = 23;
const FRA_DPORT_RANGE: u16 = 24;
const FR_ACT_GOTO: u8 = 2;
const FR_ACT_NOP: u8 = 3;
const FIB_RULE_INVERT: u32 = 2;
// Local protocol reserved on this image for netifd UCI policy rules. Allows
// recovery after exec without flushing kernel defaults or other providers.
const NETIFD_PROTOCOL: u8 = 201;

type Key = (u8, u32);
#[derive(PartialEq, Eq)]
struct Message {
    header: [u8; 12],
    attrs: Vec<u8>,
}

fn message(rule: &Rule, interfaces: &[Interface]) -> Option<Message> {
    let mut a = Attrs::new();
    for (key, name) in [(sys::FRA_IIFNAME, &rule.input), (FRA_OIFNAME, &rule.output)] {
        if let Some(name) = name {
            let link = interface::find_by_name(interfaces, name)?;
            if link.state != State::Up {
                return None;
            }
            a.str0(key, link.l3_device.as_deref()?);
        }
    }
    for (key, address) in [(sys::FRA_SRC, rule.src), (FRA_DST, rule.dest)] {
        if let Some((ip, _)) = address {
            match ip {
                IpAddr::V4(addr) => a.bytes(key, &addr.octets()),
                IpAddr::V6(addr) => a.bytes(key, &addr.octets()),
            };
        }
    }
    a.u32(sys::FRA_PRIORITY, rule.priority)
        .u8(FRA_PROTOCOL, NETIFD_PROTOCOL);
    if let Some((mark, mask)) = rule.mark {
        a.u32(FRA_FWMARK, mark);
        if let Some(mask) = mask {
            a.u32(FRA_FWMASK, mask);
        }
    }
    let table = rule.lookup.unwrap_or(0);
    if table > u32::from(u8::MAX) {
        a.u32(FRA_TABLE, table);
    }
    if let Some(n) = rule.suppress {
        a.u32(FRA_SUPPRESS_PREFIXLEN, n);
    }
    if let Some((lo, hi)) = rule.uid {
        a.bytes(
            FRA_UID_RANGE,
            &[lo.to_ne_bytes(), hi.to_ne_bytes()].concat(),
        );
    }
    if let Some(id) = rule.goto {
        a.u32(FRA_GOTO, id);
    }
    if let Some(protocol) = rule.protocol {
        a.u8(FRA_IP_PROTO, protocol);
    }
    for (key, ports) in [(FRA_SPORT_RANGE, rule.sport), (FRA_DPORT_RANGE, rule.dport)] {
        if let Some((lo, hi)) = ports {
            a.bytes(key, &[lo.to_ne_bytes(), hi.to_ne_bytes()].concat());
        }
    }
    let action = rule.action.unwrap_or(if rule.goto.is_some() {
        FR_ACT_GOTO
    } else if rule.lookup.is_some() {
        sys::RTN_UNICAST
    } else {
        FR_ACT_NOP
    });
    let header = sys::rtmsg(
        if rule.v6 { sys::AF_INET6 } else { sys::AF_INET },
        rule.dest.map_or(0, |p| p.1),
        rule.src.map_or(0, |p| p.1),
        rule.tos,
        u8::try_from(table).unwrap_or(0),
        0,
        0,
        action,
        if rule.invert { FIB_RULE_INVERT } else { 0 },
    );
    Some(Message {
        header,
        attrs: a.as_bytes().to_vec(),
    })
}

fn remove(nl: &mut Netlink, (family, priority): Key) -> io::Result<()> {
    let mut header = [0; 12];
    header[0] = family;
    let mut attrs = Attrs::new();
    attrs
        .u32(sys::FRA_PRIORITY, priority)
        .u8(FRA_PROTOCOL, NETIFD_PROTOCOL);
    match nl.request(sys::RTM_DELRULE, 0, &header, attrs.as_bytes()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Only acknowledged rules are tracked. A failed operation can be retried
/// by reloading, without duplicating the successful part of a group.
#[derive(Default)]
pub(super) struct Installed {
    initialized: bool,
    groups: BTreeMap<Key, Vec<Message>>,
}

impl Installed {
    fn recover(&mut self, nl: &mut Netlink) -> io::Result<()> {
        for family in [sys::AF_INET, sys::AF_INET6] {
            let mut header = [0; 12];
            header[0] = family;
            for m in nl.dump(RTM_GETRULE, &header)? {
                if m.ty != sys::RTM_NEWRULE || m.payload.first() != Some(&family) {
                    continue;
                }
                let attrs = m.attrs(header.len());
                if netlink::attr_u8(&attrs, FRA_PROTOCOL) == Some(NETIFD_PROTOCOL) {
                    remove(
                        nl,
                        (
                            family,
                            netlink::attr_u32(&attrs, sys::FRA_PRIORITY).unwrap_or(0),
                        ),
                    )?;
                }
            }
        }
        self.initialized = true;
        Ok(())
    }

    fn sync(
        &mut self,
        nl: &mut Netlink,
        rules: &[Rule],
        interfaces: &[Interface],
    ) -> io::Result<()> {
        if !self.initialized {
            self.recover(nl)?;
        }
        let mut desired: BTreeMap<Key, Vec<Message>> = BTreeMap::new();
        for rule in rules {
            if let Some(msg) = message(rule, interfaces) {
                desired
                    .entry((msg.header[0], rule.priority))
                    .or_default()
                    .push(msg);
            }
        }
        for (key, old) in &mut self.groups {
            if desired.get(key) == Some(old) {
                desired.remove(key);
                continue;
            }
            // Delete in insertion order, including duplicates.
            for removed in 0..old.len() {
                if let Err(e) = remove(nl, *key) {
                    old.drain(..removed);
                    return Err(e);
                }
            }
            old.clear();
        }
        self.groups.retain(|_, group| !group.is_empty());
        let mut failure = None;
        for (key, group) in desired {
            for msg in group {
                match nl.request(
                    sys::RTM_NEWRULE,
                    netlink::NLM_F_CREATE,
                    &msg.header,
                    &msg.attrs,
                ) {
                    Ok(()) => self.groups.entry(key).or_default().push(msg),
                    Err(e) => {
                        logging::log!(
                            Warning,
                            "cannot install rule {} in family {}: {e}",
                            key.1,
                            key.0
                        );
                        failure = Some(e);
                        break;
                    }
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }
}

impl Netifd {
    pub(super) fn sync_rules(&mut self) -> Result<(), String> {
        self.policy_rules
            .sync(&mut self.sys.nl, &self.cfg.rules, &self.interfaces)
            .map_err(|e| {
                logging::log!(Warning, "policy routing update failed: {e}");
                format!("policy routing update failed: {e}")
            })
    }
}
