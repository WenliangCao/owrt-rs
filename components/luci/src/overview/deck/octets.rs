//! Bytes counted by the switch and MAC hardware. With hardware flow offload
//! most packets never reach the network stack, so the interface statistics
//! which ubus reports miss nearly all traffic of an offloaded connection.
//! The IEEE 802.3 octet counters, read over ethtool netlink, include it.

use owrt_netifd::netlink::{Attrs, NLA_F_NESTED, Netlink, attr, attr_u32, parse_attrs};
use rustix::net::{
    self, AddressFamily, SocketFlags, SocketType,
    sockopt::{self, Timeout},
};
use std::{io, time::Duration};

const LIMIT: Duration = Duration::from_millis(500);
// linux/genetlink.h
const GENL_ID_CTRL: u16 = 0x10;
const CTRL_CMD_GETFAMILY: u8 = 3;
const CTRL_ATTR_FAMILY_ID: u16 = 1;
const CTRL_ATTR_FAMILY_NAME: u16 = 2;
// linux/ethtool_netlink.h
const ETHTOOL_MSG_STATS_GET: u8 = 32;
const ETHTOOL_A_HEADER_DEV_NAME: u16 = 2;
const ETHTOOL_A_BITSET_NOMASK: u16 = 1;
const ETHTOOL_A_BITSET_SIZE: u16 = 2;
const ETHTOOL_A_BITSET_VALUE: u16 = 4;
const ETHTOOL_A_STATS_HEADER: u16 = 2;
const ETHTOOL_A_STATS_GROUPS: u16 = 3;
const ETHTOOL_A_STATS_GRP: u16 = 4;
const ETHTOOL_A_STATS_GRP_ID: u16 = 2;
const ETHTOOL_A_STATS_GRP_STAT: u16 = 4;
const ETHTOOL_STATS_ETH_MAC: u32 = 1;
const TX_BYTES: u16 = 6;
const RX_BYTES: u16 = 12;

fn header(command: u8) -> [u8; 4] {
    [command, 1, 0, 0]
}

fn request(device: &str) -> Attrs {
    let mut out = Attrs::new();
    let nest = out.nest_start(ETHTOOL_A_STATS_HEADER);
    out.str0(ETHTOOL_A_HEADER_DEV_NAME, device);
    out.nest_end(nest);
    let nest = out.nest_start(ETHTOOL_A_STATS_GROUPS);
    out.bytes(ETHTOOL_A_BITSET_NOMASK, &[])
        .u32(ETHTOOL_A_BITSET_SIZE, 4)
        .u32(ETHTOOL_A_BITSET_VALUE, 1 << ETHTOOL_STATS_ETH_MAC);
    out.nest_end(nest);
    out
}

/// Bytes received and sent. The kernel leaves out what a driver cannot count.
fn reply(attrs: &[u8]) -> Option<(i64, i64)> {
    let (mut rx, mut tx) = (None, None);
    for (kind, group) in parse_attrs(attrs) {
        if kind & !NLA_F_NESTED != ETHTOOL_A_STATS_GRP {
            continue;
        }
        let group = parse_attrs(group);
        if attr_u32(&group, ETHTOOL_A_STATS_GRP_ID) != Some(ETHTOOL_STATS_ETH_MAC) {
            continue;
        }
        for (kind, stat) in group {
            if kind & !NLA_F_NESTED != ETHTOOL_A_STATS_GRP_STAT {
                continue;
            }
            for (id, value) in parse_attrs(stat) {
                let value = value
                    .try_into()
                    .ok()
                    .and_then(|v| i64::try_from(u64::from_le_bytes(v)).ok());
                match id {
                    RX_BYTES => rx = value,
                    TX_BYTES => tx = value,
                    _ => {}
                }
            }
        }
    }
    rx.zip(tx)
}

pub(super) struct Counters {
    socket: Netlink,
    family: u16,
}

impl Counters {
    pub(super) fn open() -> io::Result<Self> {
        let fd = net::socket_with(
            AddressFamily::NETLINK,
            SocketType::RAW,
            SocketFlags::CLOEXEC,
            Some(net::netlink::GENERIC),
        )?;
        net::bind(&fd, &net::netlink::SocketAddrNetlink::new(0, 0))?;
        for which in [Timeout::Recv, Timeout::Send] {
            sockopt::set_socket_timeout(&fd, which, Some(LIMIT))?;
        }
        let mut socket = Netlink::from_fd(fd, LIMIT);
        let mut attrs = Attrs::new();
        attrs.str0(CTRL_ATTR_FAMILY_NAME, "ethtool");
        let family = socket
            .dump_one(GENL_ID_CTRL, &header(CTRL_CMD_GETFAMILY), attrs.as_bytes())?
            .and_then(|m| {
                let id = attr(&m.attrs(4), CTRL_ATTR_FAMILY_ID)?.try_into().ok()?;
                Some(u16::from_le_bytes(id))
            })
            .ok_or(io::ErrorKind::NotFound)?;
        Ok(Self { socket, family })
    }

    pub(super) fn read(&mut self, device: &str) -> Option<(i64, i64)> {
        let message = self
            .socket
            .dump_one(
                self.family,
                &header(ETHTOOL_MSG_STATS_GET),
                request(device).as_bytes(),
            )
            .ok()??;
        reply(message.payload.get(4..)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_names_one_device_and_only_the_mac_group() {
        let attrs = request("wan");
        assert_eq!(
            attrs.as_bytes(),
            [
                12, 0, 2, 0x80, 8, 0, 2, 0, b'w', b'a', b'n', 0, // header: device name
                24, 0, 3, 0x80, 4, 0, 1, 0, 8, 0, 2, 0, 4, 0, 0, 0, 8, 0, 4, 0, 2, 0, 0, 0,
            ]
        );
    }

    #[test]
    fn a_reply_counts_only_when_both_directions_are_known() {
        let build = |group: u32, stats: &[(u16, u64)]| {
            let mut out = Attrs::new();
            let nest = out.nest_start(ETHTOOL_A_STATS_GRP);
            out.u32(ETHTOOL_A_STATS_GRP_ID, group);
            for (id, value) in stats {
                let stat = out.nest_start(ETHTOOL_A_STATS_GRP_STAT);
                out.bytes(*id, &value.to_le_bytes());
                out.nest_end(stat);
            }
            out.nest_end(nest);
            out
        };
        let both = [
            (0, 7),
            (TX_BYTES, 41_397_702_531),
            (RX_BYTES, 91_661_897_605),
        ];
        let read = |attrs: Attrs| reply(attrs.as_bytes());
        assert_eq!(
            read(build(ETHTOOL_STATS_ETH_MAC, &both)),
            Some((91_661_897_605, 41_397_702_531))
        );
        assert_eq!(read(build(0, &both)), None);
        assert_eq!(read(build(ETHTOOL_STATS_ETH_MAC, &both[..2])), None);
        assert_eq!(reply(&[9, 0, 4]), None);
    }
}
