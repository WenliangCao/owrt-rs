//! Static bridge VLANs. Reconcile only UCI-owned VIDs and the kernel's
//! initial VID 1. A port that is absent will be handled on link arrival.
use crate::config::vlan::Vlan;
use crate::netlink::{self, Attrs, Netlink};
use crate::sys::{ifinfomsg, RTM_DELLINK, RTM_GETLINK, RTM_NEWLINK, RTM_SETLINK};
use std::collections::BTreeMap;
use std::io;

// Linux UAPI if_link.h, if_bridge.h and rtnetlink.h.
const AF_BRIDGE: u8 = 7;
const IFLA_AF_SPEC: u16 = 26;
const IFLA_EXT_MASK: u16 = 29;
const RTEXT_FILTER_BRVLAN: u32 = 2;
const IFLA_BRIDGE_FLAGS: u16 = 0;
const BRIDGE_FLAGS_SELF: u16 = 2;
const IFLA_BRIDGE_VLAN_INFO: u16 = 2;
const PVID: u16 = 2;
const UNTAGGED: u16 = 4;

type Rows = BTreeMap<u16, Vlan>;
type Membership = BTreeMap<u16, u16>;

fn desired(rows: &Rows, port: Option<&str>) -> Membership {
    if rows.is_empty() {
        return BTreeMap::from([(1, PVID | UNTAGGED)]);
    }
    let mut entries = Membership::new();
    let mut primary = None;
    for (&vid, row) in rows {
        let Some(name) = port else {
            if row.local {
                entries.insert(vid, 0);
            }
            continue;
        };
        if let Some(member) = row.ports.iter().find(|p| p.name == name) {
            entries.insert(vid, if member.tagged { 0 } else { UNTAGGED });
            if member.primary || (!member.tagged && primary.is_none()) {
                primary = Some(vid);
            }
        }
    }
    if let Some(entry) = primary.and_then(|id| entries.get_mut(&id)) {
        *entry |= PVID;
    }
    entries
}

fn write(
    nl: &mut Netlink,
    index: u32,
    local: bool,
    vid: u16,
    flags: Option<u16>,
) -> io::Result<()> {
    let mut attrs = Attrs::new();
    let start = attrs.nest_start(IFLA_AF_SPEC);
    if local {
        attrs.u16(IFLA_BRIDGE_FLAGS, BRIDGE_FLAGS_SELF);
    }
    // struct bridge_vlan_info contains two native u16 values, flags then VID.
    let [a, b] = flags.unwrap_or_default().to_le_bytes();
    let [c, d] = vid.to_le_bytes();
    attrs.bytes(IFLA_BRIDGE_VLAN_INFO, &[a, b, c, d]);
    attrs.nest_end(start);
    let header = ifinfomsg(AF_BRIDGE, index as i32, 0, 0);
    nl.request(
        if flags.is_some() {
            RTM_SETLINK
        } else {
            RTM_DELLINK
        },
        0,
        &header,
        attrs.as_bytes(),
    )
}

struct Snapshot(BTreeMap<u32, Membership>);

impl Snapshot {
    fn read(nl: &mut Netlink) -> io::Result<Self> {
        let mut attrs = Attrs::new();
        attrs.u32(IFLA_EXT_MASK, RTEXT_FILTER_BRVLAN);
        let header = ifinfomsg(AF_BRIDGE, 0, 0, 0);
        let mut links = BTreeMap::new();
        for msg in nl.dump_with(RTM_GETLINK, &header, attrs.as_bytes())? {
            if msg.ty != RTM_NEWLINK || msg.payload.len() < 16 {
                continue;
            }
            let index = u32::from_le_bytes([
                msg.payload[4],
                msg.payload[5],
                msg.payload[6],
                msg.payload[7],
            ]);
            let mut entries = Membership::new();
            for (attr, data) in msg.attrs(16) {
                if attr & !netlink::NLA_F_NESTED != IFLA_AF_SPEC {
                    continue;
                }
                for (ty, value) in netlink::parse_attrs(data) {
                    if ty == IFLA_BRIDGE_VLAN_INFO {
                        let &[a, b, c, d] = value else {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "malformed bridge VLAN",
                            ));
                        };
                        entries.insert(
                            u16::from_le_bytes([c, d]),
                            u16::from_le_bytes([a, b]) & (PVID | UNTAGGED),
                        );
                    }
                }
            }
            links.insert(index, entries);
        }
        Ok(Self(links))
    }

    fn reconcile(
        &self,
        nl: &mut Netlink,
        index: u32,
        port: Option<&str>,
        old: &Rows,
        new: &Rows,
    ) -> io::Result<()> {
        let current = self
            .0
            .get(&index)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "missing bridge member"))?;
        let target = desired(new, port);
        let previous = desired(old, port);
        for &id in current.keys() {
            if (id == 1 || previous.contains_key(&id)) && !target.contains_key(&id) {
                write(nl, index, port.is_none(), id, None)?;
            }
        }
        for (&id, &flags) in &target {
            if current.get(&id) != Some(&flags) {
                write(nl, index, port.is_none(), id, Some(flags))?;
            }
        }
        Ok(())
    }
}

/// The kernel drops memberships when a device disappears. Reapply them even
/// when the new device carries the name of a previously attached member.
pub(super) fn attach(nl: &mut Netlink, index: u32, port: &str, rows: &Rows) -> io::Result<()> {
    Snapshot::read(nl)?.reconcile(nl, index, Some(port), &Rows::new(), rows)
}

pub(super) fn apply(
    sys: &mut crate::sys::System,
    bridge: &crate::config::DeviceConfig,
    index: u32,
    members: &[String],
    old: &Rows,
) -> io::Result<()> {
    let actual = Snapshot::read(&mut sys.nl)?;
    actual.reconcile(&mut sys.nl, index, None, old, &bridge.vlans)?;
    for port in members {
        let id = sys.if_index(port)?;
        if id != 0
            && crate::kernel_bridge_of(std::path::Path::new("/sys/class/net"), port).as_deref()
                == Some(&bridge.name)
        {
            actual.reconcile(&mut sys.nl, id, Some(port), old, &bridge.vlans)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::vlan::Port;

    #[test]
    fn bridge_self_and_port_pvid_are_distinct() {
        let row = |local, tagged, primary| Vlan {
            local,
            ports: vec![Port {
                name: "p".into(),
                tagged,
                primary,
            }],
        };
        let mut rows = Rows::from([(76, row(true, false, false)), (79, row(false, true, true))]);
        assert_eq!(desired(&rows, None), Membership::from([(76, 0)]));
        assert_eq!(
            desired(&rows, Some("p")),
            Membership::from([(76, UNTAGGED), (79, PVID)])
        );
        assert!(desired(&rows, Some("other")).is_empty());
        rows.remove(&79);
        assert_eq!(
            desired(&rows, Some("p")),
            Membership::from([(76, PVID | UNTAGGED)])
        );
        rows.clear();
        assert_eq!(
            desired(&rows, None),
            Membership::from([(1, PVID | UNTAGGED)])
        );
    }
}
