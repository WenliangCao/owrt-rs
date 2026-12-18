//! A source-specific route lookup, not a textual `ip route` column.
//! Reuse netifd's Linux transport without a daemon dependency.
use owrt_netifd::{
    netlink::{Attrs, Netlink, attr_u32},
    sys::{AF_INET, AF_INET6, RTA_DST, RTA_OIF, RTA_SRC, RTM_GETROUTE, RTM_NEWROUTE, rtmsg},
};
use rustix::net::{
    self, AddressFamily, SocketFlags, SocketType,
    netdevice::index_to_name,
    sockopt::{self, Timeout},
};
use std::{io, net::IpAddr, os::fd::OwnedFd, time::Duration};

pub(super) struct Routes {
    socket: Netlink,
    device: OwnedFd,
}
const LIMIT: Duration = Duration::from_secs(1);

fn request(dst: IpAddr, src: Option<IpAddr>) -> Option<([u8; 12], Attrs)> {
    let mut attrs = Attrs::new();
    let (family, bits) = match dst {
        IpAddr::V4(ip) => {
            attrs.bytes(RTA_DST, &ip.octets());
            (AF_INET, 32)
        }
        IpAddr::V6(ip) => {
            attrs.bytes(RTA_DST, &ip.octets());
            (AF_INET6, 128)
        }
    };
    let prefix = match src {
        None => 0,
        Some(IpAddr::V4(ip)) if family == AF_INET => {
            attrs.bytes(RTA_SRC, &ip.octets());
            bits
        }
        Some(IpAddr::V6(ip)) if family == AF_INET6 => {
            attrs.bytes(RTA_SRC, &ip.octets());
            bits
        }
        _ => return None,
    };
    Some((rtmsg(family, bits, prefix, 0, 0, 0, 0, 0, 0), attrs))
}
impl Routes {
    pub(super) fn open() -> io::Result<Self> {
        // dump_one uses recv on a blocking descriptor. Bound both directions
        // even if the kernel drops the response rather than replying ENOBUFS.
        let device = net::socket_with(
            AddressFamily::NETLINK,
            SocketType::RAW,
            SocketFlags::CLOEXEC,
            None,
        )?;
        net::bind(&device, &net::netlink::SocketAddrNetlink::new(0, 0))?;
        for which in [Timeout::Recv, Timeout::Send] {
            sockopt::set_socket_timeout(&device, which, Some(LIMIT))?;
        }
        let socket = Netlink::from_fd(rustix::io::dup(&device)?, LIMIT);
        Ok(Self { socket, device })
    }

    pub(super) fn device(&mut self, dst: IpAddr, src: Option<IpAddr>) -> Option<String> {
        let (msg, attrs) = request(dst, src)?;
        let reply = self
            .socket
            .dump_one(RTM_GETROUTE, &msg, attrs.as_bytes())
            .ok()??;
        if reply.ty != RTM_NEWROUTE || reply.payload.first() != Some(&msg[0]) {
            return None;
        }
        let index = attr_u32(&reply.attrs(msg.len()), RTA_OIF)?;
        index_to_name(&self.device, index)
            .ok()
            .filter(|name| !name.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_netifd::netlink::{attr, parse_attrs};
    #[test]
    fn source_specific_and_recursive_queries_have_different_keys() {
        for (dst, src, family, width) in [
            ("192.0.2.8", "192.0.2.1", AF_INET, 32),
            ("2001:db8::8", "2001:db8::1", AF_INET6, 128),
        ] {
            let ip = dst.parse().unwrap();
            let (header, attrs) = request(ip, Some(src.parse().unwrap())).unwrap();
            assert_eq!(&header[..3], &[family, width, width]);
            let args = parse_attrs(attrs.as_bytes());
            assert_eq!(attr(&args, RTA_DST).unwrap().last(), Some(&8));
            assert_eq!(attr(&args, RTA_SRC).unwrap().last(), Some(&1));
            let (header, attrs) = request(ip, None).unwrap();
            assert_eq!(&header[..3], &[family, width, 0]);
            assert_eq!(attr(&parse_attrs(attrs.as_bytes()), RTA_SRC), None);
        }
        assert!(request("::1".parse().unwrap(), Some("127.0.0.1".parse().unwrap())).is_none());
    }
}
