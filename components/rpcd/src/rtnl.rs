//! Minimal rtnetlink dumps (link, address, neighbour) with the exact message
//! layouts of <linux/rtnetlink.h>, plus a musl-getifaddrs-shaped view built
//! from the link and address dumps (luci-rpc.c consumes getifaddrs()).

use std::io;
pub const AF_INET: u8 = 2;
pub const AF_INET6: u8 = 10;
pub const AF_PACKET: u8 = 17;

const NLMSG_DONE: u16 = 3;
const NLMSG_ERROR: u16 = 2;
const NLM_F_REQUEST: u16 = 1;
const NLM_F_DUMP: u16 = 0x100 | 0x200;
const NLM_F_MULTI: u16 = 2;

pub const RTM_NEWLINK: u16 = 16;
pub const RTM_GETLINK: u16 = 18;
pub const RTM_NEWADDR: u16 = 20;
pub const RTM_GETADDR: u16 = 22;
pub const RTM_NEWNEIGH: u16 = 28;
pub const RTM_GETNEIGH: u16 = 30;

pub const IFLA_ADDRESS: u16 = 1;
pub const IFLA_IFNAME: u16 = 3;
pub const IFLA_MTU: u16 = 4;
pub const IFLA_LINK: u16 = 5;
pub const IFLA_MASTER: u16 = 10;
pub const IFLA_TXQLEN: u16 = 13;
pub const IFLA_OPERSTATE: u16 = 16;
pub const IFLA_LINKINFO: u16 = 18;
pub const IFLA_STATS64: u16 = 23;
pub const IFLA_CARRIER: u16 = 33;
pub const IFLA_CARRIER_CHANGES: u16 = 35;
pub const IFLA_CARRIER_UP_COUNT: u16 = 47;
pub const IFLA_CARRIER_DOWN_COUNT: u16 = 48;
pub const IFLA_INFO_KIND: u16 = 1;
pub const IFLA_INFO_DATA: u16 = 2;
pub const IFLA_BR_STP_STATE: u16 = 5;
pub const IFLA_BR_BRIDGE_ID: u16 = 11;
const NLA_TYPE_MASK: u16 = 0x3fff;
pub const IFA_ADDRESS: u16 = 1;
pub const IFA_LOCAL: u16 = 2;
pub const IFA_LABEL: u16 = 3;
pub const IFA_BROADCAST: u16 = 4;
pub const NDA_DST: u16 = 1;
pub const NDA_LLADDR: u16 = 2;
pub const NUD_NOARP: u16 = 0x40;

pub const IFF_UP: u32 = 0x1;
pub const IFF_BROADCAST: u32 = 0x2;
pub const IFF_LOOPBACK: u32 = 0x8;
pub const IFF_POINTOPOINT: u32 = 0x10;
pub const IFF_NOARP: u32 = 0x80;
pub const IFF_PROMISC: u32 = 0x100;
pub const IFF_MULTICAST: u32 = 0x1000;

/// One netlink message of a dump: type, flags, payload after the 16-byte header.
#[allow(dead_code)]
pub struct Msg {
    pub ty: u16,
    /// nlmsg_flags, kept for completeness of the header decode
    pub flags: u16,
    pub payload: Vec<u8>,
}

/// Zero-allocation rtattr iterator over `data`: yields `(type, value)`.
pub struct AttrIter<'a> {
    data: &'a [u8],
    off: usize,
}

impl<'a> Iterator for AttrIter<'a> {
    type Item = (u16, &'a [u8]);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.off + 4 > self.data.len() {
            return None;
        }
        let len = u16::from_le_bytes([self.data[self.off], self.data[self.off + 1]]) as usize;
        let ty =
            u16::from_le_bytes([self.data[self.off + 2], self.data[self.off + 3]]) & NLA_TYPE_MASK;
        if len < 4 || self.off + len > self.data.len() {
            self.off = self.data.len();
            return None;
        }
        let val = &self.data[self.off + 4..self.off + len];
        self.off += (len + 3) & !3;
        Some((ty, val))
    }
}

#[inline]
pub fn iter_attrs(data: &[u8]) -> AttrIter<'_> {
    AttrIter { data, off: 0 }
}

/// rtattr walk over `data`: (type, value)
#[allow(dead_code)]
pub fn attrs(data: &[u8]) -> Vec<(u16, &[u8])> {
    iter_attrs(data).collect()
}

fn open_netlink() -> io::Result<rustix::fd::OwnedFd> {
    let fd = rustix::net::socket_with(
        rustix::net::AddressFamily::NETLINK,
        rustix::net::SocketType::RAW,
        rustix::net::SocketFlags::CLOEXEC,
        None,
    )?;
    rustix::net::bind(&fd, &rustix::net::netlink::SocketAddrNetlink::new(0, 0))?;
    Ok(fd)
}

fn dump_with(
    fd: &rustix::fd::OwnedFd,
    ty: u16,
    seq: u32,
    hdr: &[u8],
    buf: &mut [u8],
    mut on_msg: impl FnMut(u16, u16, &[u8]),
) -> io::Result<()> {
    let total = (16 + hdr.len() + 3) & !3;
    let mut req = [0u8; 64];
    debug_assert!(total <= req.len());
    req[0..4].copy_from_slice(&(total as u32).to_le_bytes());
    req[4..6].copy_from_slice(&ty.to_le_bytes());
    req[6..8].copy_from_slice(&(NLM_F_REQUEST | NLM_F_DUMP).to_le_bytes());
    req[8..12].copy_from_slice(&seq.to_le_bytes());
    req[16..16 + hdr.len()].copy_from_slice(hdr);
    rustix::net::send(fd, &req[..total], rustix::net::SendFlags::empty())?;
    loop {
        let (_, n) = match rustix::net::recv(fd, &mut *buf, rustix::net::RecvFlags::empty()) {
            Ok(result) => result,
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        };
        let mut off = 0;
        let mut done = false;
        while off + 16 <= n {
            let len = u32::from_le_bytes(buf[off..off + 4].try_into().unwrap()) as usize;
            let mty = u16::from_le_bytes([buf[off + 4], buf[off + 5]]);
            let flags = u16::from_le_bytes([buf[off + 6], buf[off + 7]]);
            if len < 16 || off + len > n {
                done = true;
                break;
            }
            match mty {
                NLMSG_DONE | NLMSG_ERROR => {
                    done = true;
                    break;
                }
                _ => on_msg(mty, flags, &buf[off + 16..off + len]),
            }
            if flags & NLM_F_MULTI == 0 {
                done = true;
            }
            off += (len + 3) & !3;
        }
        if done {
            break;
        }
    }
    Ok(())
}

/// nl_connect(NETLINK_ROUTE) + NLM_F_REQUEST|NLM_F_DUMP of `ty` with the fixed
/// header `hdr` (ifinfomsg/ifaddrmsg/ndmsg, zero-filled by the callers);
/// returns every multipart message until NLMSG_DONE.
#[allow(dead_code)]
pub fn dump(ty: u16, hdr: &[u8]) -> io::Result<Vec<Msg>> {
    let fd = open_netlink()?;
    let mut buf = vec![0u8; 65536];
    let mut out = Vec::new();
    dump_with(&fd, ty, 1, hdr, &mut buf, |mty, flags, payload| {
        out.push(Msg {
            ty: mty,
            flags,
            payload: payload.to_vec(),
        });
    })?;
    Ok(out)
}

/// struct ifaddrs as musl builds it: one AF_PACKET entry per link (from the
/// link dump, in dump order), then one entry per address (address dump order),
/// carrying the link's flags. `dst` is IFA_ADDRESS when IFA_LOCAL was present.
#[derive(Clone, Debug, Default)]
pub struct IfAddr {
    pub name: String,
    pub family: u8,
    pub flags: u32,
    /// AF_PACKET: sll_hatype
    #[allow(dead_code)]
    pub hatype: u16,
    pub ifindex: i32,
    /// AF_PACKET: sll_addr (halen bytes), AF_INET/6: the address bytes
    pub addr: Vec<u8>,
    pub netmask: Option<Vec<u8>>,
    pub broadcast: Option<Vec<u8>>,
    pub dst: Option<Vec<u8>>,
}

fn gen_netmask(family: u8, prefix: u8) -> Vec<u8> {
    let len = if family == AF_INET { 4 } else { 16 };
    let mut m = vec![0u8; len];
    let mut p = (prefix as usize).min(len * 8);
    for b in m.iter_mut() {
        if p >= 8 {
            *b = 0xff;
            p -= 8;
        } else {
            *b = (0xffu16 << (8 - p)) as u8;
            break;
        }
    }
    m
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkKind {
    #[default]
    Unknown,
    Bridge,
    Vlan,
    Veth,
    OtherVirtual,
}

/// Full link attributes harvested directly from RTM_GETLINK so luci-rpc does
/// not have to open dozens of sysfs files per interface.
#[derive(Clone, Debug, Default)]
pub struct LinkInfo {
    pub name: String,
    pub flags: u32,
    pub hatype: u16,
    pub ifindex: i32,
    pub addr: [u8; 6],
    pub has_addr: bool,
    pub mtu: Option<u32>,
    pub txqlen: Option<u32>,
    pub operstate: Option<u8>,
    pub iflink: Option<i32>,
    pub master: Option<i32>,
    pub kind: LinkKind,
    pub bridge_id: Option<[u8; 8]>,
    pub bridge_stp: Option<u32>,
    pub carrier: Option<u8>,
    pub carrier_changes: Option<u32>,
    pub carrier_up_count: Option<u32>,
    pub carrier_down_count: Option<u32>,
    /// `[rx_packets, tx_packets, rx_bytes, tx_bytes, rx_errors, tx_errors,
    /// rx_dropped, tx_dropped, multicast, collisions]` from `rtnl_link_stats64`.
    pub stats64: Option<[u64; 10]>,
}

/// Compact address entry with inline byte storage (no heap Vecs per address).
#[derive(Clone, Debug, Default)]
pub struct NetAddr {
    pub name: String,
    pub family: u8,
    pub flags: u32,
    #[allow(dead_code)]
    pub ifindex: i32,
    pub addr: [u8; 16],
    pub addr_len: u8,
    pub prefix: u8,
    pub broadcast: Option<[u8; 16]>,
    pub dst: Option<[u8; 16]>,
}

/// Single-socket RTM_GETLINK + RTM_GETADDR dump for `getNetworkDevices`.
pub fn get_network_state() -> io::Result<(Vec<LinkInfo>, Vec<NetAddr>)> {
    let fd = open_netlink()?;
    let mut buf = [0u8; 32768];
    let mut links = Vec::with_capacity(16);
    dump_with(&fd, RTM_GETLINK, 1, &[0u8; 16], &mut buf, |mty, _, p| {
        if mty != RTM_NEWLINK || p.len() < 16 {
            return;
        }
        let mut info = LinkInfo {
            hatype: u16::from_le_bytes([p[2], p[3]]),
            ifindex: i32::from_le_bytes(p[4..8].try_into().unwrap()),
            flags: u32::from_le_bytes(p[8..12].try_into().unwrap()),
            ..Default::default()
        };
        for (t, v) in iter_attrs(&p[16..]) {
            match t {
                IFLA_IFNAME => {
                    info.name = String::from_utf8_lossy(v.split(|&b| b == 0).next().unwrap_or(&[]))
                        .into_owned();
                }
                IFLA_ADDRESS => {
                    info.has_addr = true;
                    let n = v.len().min(6);
                    info.addr[..n].copy_from_slice(&v[..n]);
                }
                IFLA_MTU if v.len() >= 4 => {
                    info.mtu = Some(u32::from_ne_bytes(v[..4].try_into().unwrap()));
                }
                IFLA_LINK if v.len() >= 4 => {
                    info.iflink = Some(i32::from_ne_bytes(v[..4].try_into().unwrap()));
                }
                IFLA_MASTER if v.len() >= 4 => {
                    info.master = Some(i32::from_ne_bytes(v[..4].try_into().unwrap()));
                }
                IFLA_TXQLEN if v.len() >= 4 => {
                    info.txqlen = Some(u32::from_ne_bytes(v[..4].try_into().unwrap()));
                }
                IFLA_OPERSTATE if !v.is_empty() => {
                    info.operstate = Some(v[0]);
                }
                IFLA_LINKINFO => {
                    let mut info_data: Option<&[u8]> = None;
                    for (lt, lv) in iter_attrs(v) {
                        match lt {
                            IFLA_INFO_KIND => {
                                let kind = lv.split(|&b| b == 0).next().unwrap_or(&[]);
                                info.kind = match kind {
                                    b"bridge" => LinkKind::Bridge,
                                    b"vlan" => LinkKind::Vlan,
                                    b"veth" => LinkKind::Veth,
                                    _ if !kind.is_empty() => LinkKind::OtherVirtual,
                                    _ => LinkKind::Unknown,
                                };
                            }
                            IFLA_INFO_DATA => {
                                info_data = Some(lv);
                            }
                            _ => {}
                        }
                    }
                    if info.kind == LinkKind::Bridge {
                        if let Some(data) = info_data {
                            for (bt, bv) in iter_attrs(data) {
                                match bt {
                                    IFLA_BR_STP_STATE if bv.len() >= 4 => {
                                        info.bridge_stp =
                                            Some(u32::from_ne_bytes(bv[..4].try_into().unwrap()));
                                    }
                                    IFLA_BR_BRIDGE_ID if bv.len() >= 8 => {
                                        info.bridge_id = Some(bv[..8].try_into().unwrap());
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                IFLA_STATS64 if v.len() >= 80 => {
                    let mut st = [0u64; 10];
                    for (i, slot) in st.iter_mut().enumerate() {
                        *slot = u64::from_ne_bytes(v[i * 8..i * 8 + 8].try_into().unwrap());
                    }
                    info.stats64 = Some(st);
                }
                IFLA_CARRIER if !v.is_empty() => {
                    info.carrier = Some(v[0]);
                }
                IFLA_CARRIER_CHANGES if v.len() >= 4 => {
                    info.carrier_changes = Some(u32::from_ne_bytes(v[..4].try_into().unwrap()));
                }
                IFLA_CARRIER_UP_COUNT if v.len() >= 4 => {
                    info.carrier_up_count = Some(u32::from_ne_bytes(v[..4].try_into().unwrap()));
                }
                IFLA_CARRIER_DOWN_COUNT if v.len() >= 4 => {
                    info.carrier_down_count = Some(u32::from_ne_bytes(v[..4].try_into().unwrap()));
                }
                _ => {}
            }
        }
        links.push(info);
    })?;
    let mut addrs = Vec::with_capacity(links.len() * 2);
    dump_with(&fd, RTM_GETADDR, 2, &[0u8; 8], &mut buf, |mty, _, p| {
        if mty != RTM_NEWADDR || p.len() < 8 {
            return;
        }
        let family = p[0];
        let prefix = p[1];
        let index = u32::from_le_bytes(p[4..8].try_into().unwrap()) as i32;
        let Some(link) = links.iter().find(|l| l.ifindex == index) else {
            return;
        };
        let mut e = NetAddr {
            name: String::new(),
            family,
            flags: link.flags,
            ifindex: index,
            prefix,
            ..Default::default()
        };
        let mut label: Option<&[u8]> = None;
        for (t, v) in iter_attrs(&p[8..]) {
            match t {
                IFA_ADDRESS if v.len() <= 16 => {
                    if e.addr_len != 0 {
                        let mut d = [0u8; 16];
                        d[..v.len()].copy_from_slice(v);
                        e.dst = Some(d);
                    } else {
                        e.addr[..v.len()].copy_from_slice(v);
                        e.addr_len = v.len() as u8;
                    }
                }
                IFA_LOCAL if v.len() <= 16 => {
                    if e.addr_len != 0 {
                        e.dst = Some(e.addr);
                    }
                    e.addr = [0u8; 16];
                    e.addr[..v.len()].copy_from_slice(v);
                    e.addr_len = v.len() as u8;
                }
                IFA_BROADCAST if v.len() <= 16 => {
                    let mut bc = [0u8; 16];
                    bc[..v.len()].copy_from_slice(v);
                    e.broadcast = Some(bc);
                }
                IFA_LABEL => {
                    label = Some(v.split(|&b| b == 0).next().unwrap_or(&[]));
                }
                _ => {}
            }
        }
        if e.addr_len == 0 {
            return;
        }
        e.name = match label {
            Some(l) if l == link.name.as_bytes() => link.name.clone(),
            Some(l) => String::from_utf8_lossy(l).into_owned(),
            None => link.name.clone(),
        };
        addrs.push(e);
    })?;
    Ok((links, addrs))
}

pub fn gen_netmask_buf(family: u8, prefix: u8) -> ([u8; 16], usize) {
    let len = if family == AF_INET { 4 } else { 16 };
    let mut m = [0u8; 16];
    let mut p = (prefix as usize).min(len * 8);
    for b in m[..len].iter_mut() {
        if p >= 8 {
            *b = 0xff;
            p -= 8;
        } else {
            *b = (0xffu16 << (8 - p)) as u8;
            break;
        }
    }
    (m, len)
}

pub fn ntop_buf<'a>(family: u8, b: &[u8], out: &'a mut [u8; 46]) -> &'a str {
    use std::io::Write;
    let mut cur = std::io::Cursor::new(&mut out[..]);
    let ok = match (family, b.len()) {
        (AF_INET, 4) => write!(cur, "{}", std::net::Ipv4Addr::new(b[0], b[1], b[2], b[3])).is_ok(),
        (AF_INET6, 16) => write!(
            cur,
            "{}",
            std::net::Ipv6Addr::from(<[u8; 16]>::try_from(b).unwrap())
        )
        .is_ok(),
        _ => false,
    };
    let len = if ok { cur.position() as usize } else { 0 };
    std::str::from_utf8(&out[..len]).unwrap_or("")
}

pub fn ea2str_buf<'a>(b: &[u8], out: &'a mut [u8; 17]) -> &'a str {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for i in 0..6 {
        let byte = b.get(i).copied().unwrap_or(0);
        let pos = i * 3;
        out[pos] = HEX[(byte >> 4) as usize];
        out[pos + 1] = HEX[(byte & 0x0f) as usize];
        if i < 5 {
            out[pos + 2] = b':';
        }
    }
    std::str::from_utf8(&out[..17]).unwrap_or("")
}

/// getifaddrs()
pub fn getifaddrs() -> io::Result<Vec<IfAddr>> {
    let fd = open_netlink()?;
    let mut buf = [0u8; 32768];
    let mut list: Vec<IfAddr> = Vec::new();
    dump_with(&fd, RTM_GETLINK, 1, &[0u8; 16], &mut buf, |mty, _, p| {
        if mty != RTM_NEWLINK || p.len() < 16 {
            return;
        }
        let ifi_type = u16::from_le_bytes([p[2], p[3]]);
        let index = i32::from_le_bytes(p[4..8].try_into().unwrap());
        let flags = u32::from_le_bytes(p[8..12].try_into().unwrap());
        let mut e = IfAddr {
            family: AF_PACKET,
            flags,
            hatype: ifi_type,
            ifindex: index,
            ..Default::default()
        };
        for (t, v) in iter_attrs(&p[16..]) {
            match t {
                IFLA_IFNAME => {
                    e.name = String::from_utf8_lossy(v.split(|&b| b == 0).next().unwrap_or(&[]))
                        .into_owned()
                }
                IFLA_ADDRESS => e.addr = v.to_vec(),
                _ => {}
            }
        }
        list.push(e);
    })?;
    let nlinks = list.len();
    dump_with(&fd, RTM_GETADDR, 2, &[0u8; 8], &mut buf, |mty, _, p| {
        if mty != RTM_NEWADDR || p.len() < 8 {
            return;
        }
        let family = p[0];
        let prefix = p[1];
        let index = u32::from_le_bytes(p[4..8].try_into().unwrap()) as i32;
        let Some(link) = list[..nlinks].iter().find(|l| l.ifindex == index) else {
            return;
        };
        let mut e = IfAddr {
            name: link.name.clone(),
            family,
            flags: link.flags,
            ifindex: index,
            ..Default::default()
        };
        for (t, v) in iter_attrs(&p[8..]) {
            match t {
                IFA_ADDRESS => {
                    if !e.addr.is_empty() {
                        e.dst = Some(v.to_vec());
                    } else {
                        e.addr = v.to_vec();
                    }
                }
                IFA_LOCAL => {
                    if !e.addr.is_empty() {
                        e.dst = Some(std::mem::take(&mut e.addr));
                    }
                    e.addr = v.to_vec();
                }
                IFA_BROADCAST => e.broadcast = Some(v.to_vec()),
                IFA_LABEL => {
                    e.name = String::from_utf8_lossy(v.split(|&b| b == 0).next().unwrap_or(&[]))
                        .into_owned()
                }
                _ => {}
            }
        }
        if e.addr.is_empty() {
            return;
        }
        e.netmask = Some(gen_netmask(family, prefix));
        list.push(e);
    })?;
    Ok(list)
}

/// inet_ntop for the byte forms used above.
#[cfg(test)]
pub fn ntop(family: u8, b: &[u8]) -> String {
    match (family, b.len()) {
        (AF_INET, 4) => std::net::Ipv4Addr::new(b[0], b[1], b[2], b[3]).to_string(),
        (AF_INET6, 16) => std::net::Ipv6Addr::from(<[u8; 16]>::try_from(b).unwrap()).to_string(),
        _ => String::new(),
    }
}

/// ea2str: "%02X:%02X:..." over the first six bytes (zero-padded when shorter).
pub fn ea2str(b: &[u8]) -> String {
    let mut o = [0u8; 6];
    for (i, v) in b.iter().take(6).enumerate() {
        o[i] = *v;
    }
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        o[0], o[1], o[2], o[3], o[4], o[5]
    )
}

pub struct Neigh {
    pub family: u8,
    pub state: u16,
    pub lladdr: Option<Vec<u8>>,
    pub dst: Option<Vec<u8>>,
}

/// RTM_GETNEIGH dump with a zeroed ndmsg.
pub fn neighbours() -> io::Result<Vec<Neigh>> {
    let fd = open_netlink()?;
    let mut buf = [0u8; 32768];
    let mut out = Vec::new();
    dump_with(&fd, RTM_GETNEIGH, 1, &[0u8; 12], &mut buf, |mty, _, p| {
        if mty != RTM_NEWNEIGH || p.len() < 12 {
            return;
        }
        let mut n = Neigh {
            family: p[0],
            state: u16::from_le_bytes([p[8], p[9]]),
            lladdr: None,
            dst: None,
        };
        for (t, v) in iter_attrs(&p[12..]) {
            match t {
                NDA_LLADDR => n.lladdr = Some(v.to_vec()),
                NDA_DST => n.dst = Some(v.to_vec()),
                _ => {}
            }
        }
        out.push(n);
    })?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn netmask() {
        assert_eq!(ntop(AF_INET, &gen_netmask(AF_INET, 24)), "255.255.255.0");
        assert_eq!(ntop(AF_INET, &gen_netmask(AF_INET, 19)), "255.255.224.0");
        assert_eq!(
            ntop(AF_INET6, &gen_netmask(AF_INET6, 64)),
            "ffff:ffff:ffff:ffff::"
        );
        assert_eq!(ea2str(&[0xde, 0xad, 0xbe, 0xef, 0, 1]), "DE:AD:BE:EF:00:01");
    }
}
