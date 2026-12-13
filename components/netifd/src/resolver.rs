//! Projection for the DNS consumer. Every refresh re-reads the actual file:
//! an unchanged input lease does not prove a previous publish succeeded.

use crate::interface::{Interface, IpSettings, State};
use std::fmt::Write as _;
use std::io::{self, Read};
use std::net::IpAddr;

pub(super) fn render(interfaces: &[Interface]) -> String {
    let mut ifs: Vec<_> = interfaces
        .iter()
        .filter(|i| {
            i.state == State::Up
                && !(i.config_ip.dns_servers.is_empty()
                    && i.config_ip.dns_search.is_empty()
                    && i.proto_ip.dns_servers.is_empty()
                    && i.proto_ip.dns_search.is_empty())
        })
        .collect();
    ifs.sort_by(|a, b| {
        a.dns_metric
            .cmp(&b.dns_metric)
            .then(a.metric.cmp(&b.metric))
            .then(a.name.cmp(&b.name))
    });
    let mut out = String::new();
    for i in ifs {
        let dev = i
            .l3_device
            .as_deref()
            .or(i.device.as_deref())
            .unwrap_or_default();
        let _ = writeln!(out, "# Interface {}", i.name);
        entries(&mut out, &i.config_ip, dev);
        if !i.proto_ip.no_dns {
            entries(&mut out, &i.proto_ip, dev);
        }
    }
    out
}

fn entries(out: &mut String, ip: &IpSettings, dev: &str) {
    for s in &ip.dns_servers {
        let _ = write!(out, "nameserver {s}");
        if matches!(s, IpAddr::V6(a) if a.is_unicast_link_local()) {
            out.push('%');
            out.push_str(dev);
        }
        out.push('\n');
    }
    for domain in &ip.dns_search {
        out.push_str("search ");
        out.push_str(domain);
        out.push('\n');
    }
}

/// Do not allocate an unbounded second copy of an externally editable file.
/// EOF is part of the comparison. A short read alone is never evidence of EOF.
pub(super) fn identical(mut file: impl Read, mut expected: &[u8]) -> io::Result<bool> {
    let mut buf = [0; 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => return Ok(expected.is_empty()),
            Ok(n) => match expected.strip_prefix(&buf[..n]) {
                Some(rest) => expected = rest,
                None => return Ok(false),
            },
            Err(e) if e.kind() == io::ErrorKind::Interrupted => (),
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metric_order_scope_and_config_before_lease() {
        let mut a = Interface::new("v6");
        a.state = State::Up;
        a.dns_metric = 4;
        a.device = Some("eth0".into());
        a.l3_device = Some("ppp0".into());
        a.config_ip.dns_servers.push("fe80::a".parse().unwrap());
        a.config_ip.dns_search.push("corp.test".into());
        a.proto_ip.dns_servers.push("febf::1".parse().unwrap());
        let mut b = Interface::new("v4");
        b.state = State::Up;
        b.dns_metric = 2;
        b.proto_ip.dns_servers.push("192.0.2.1".parse().unwrap());
        let mut down = b.clone();
        down.state = State::Down;
        assert_eq!(render(&[a.clone(),down,b]),concat!("# Interface v4\nnameserver 192.0.2.1\n",
                "# Interface v6\nnameserver fe80::a%ppp0\nsearch corp.test\nnameserver febf::1%ppp0\n"));
        a.proto_ip.no_dns = true;
        a.l3_device = None;
        assert_eq!(
            render(&[a]),
            "# Interface v6\nnameserver fe80::a%eth0\nsearch corp.test\n"
        );
    }

    #[test]
    fn exact_eof_faults_and_bounded_mismatch() {
        struct Short {
            step: usize,
        }
        impl Read for Short {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.step += 1;
                match self.step {
                    1 => Err(io::ErrorKind::Interrupted.into()),
                    2 | 3 => {
                        buf[0] = b'a';
                        Ok(1)
                    }
                    _ => Err(io::ErrorKind::PermissionDenied.into()),
                }
            }
        }
        assert_eq!(
            identical(Short { step: 0 }, b"aa").unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        for n in [0, 1, 1023, 1024, 1025, 4096] {
            let text = vec![b'a'; n];
            assert!(identical(&text[..], &text).unwrap());
            assert!(!identical(io::repeat(b'a'), &text).unwrap());
            if n > 0 {
                assert!(!identical(&text[1..], &text).unwrap());
            }
        }
        assert!(!identical(&b"abc"[..], b"abd").unwrap());
    }
}
