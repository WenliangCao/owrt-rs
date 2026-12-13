//! A reusable transmit buffer, filled in wire order without staging copies.
use super::config::{Dhcp, Exchange, Mode, requested};
use super::lease::{Binding, Bindings, Delegation};
use super::wire::{Iaid, MAX_STATE, Prefix, Time, pack_name, put};

pub(crate) struct Identity {
    pub duid: Vec<u8>,
    pub iaid: Iaid,
    fqdn: Vec<u8>,
}
impl Identity {
    pub fn new(device: &str, dhcp: &Dhcp, mac: [u8; 6], hostname: &str) -> Self {
        let hash = owrt_ubus::digest::md5(device.as_bytes());
        let iaid = Iaid(u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]]));
        let duid = dhcp
            .client_id
            .clone()
            .unwrap_or_else(|| [&[0, 3, 0, 1][..], &mac].concat());
        let mut fqdn = Vec::new();
        if let Some(encoded) = pack_name(hostname) {
            fqdn.push(0);
            fqdn.extend_from_slice(&encoded);
        }
        Self { duid, iaid, fqdn }
    }
}
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct Xid(pub [u8; 3]);

fn option(buf: &mut Vec<u8>, code: u16, write: impl FnOnce(&mut Vec<u8>)) {
    buf.extend_from_slice(&code.to_be_bytes());
    let pos = buf.len();
    buf.extend_from_slice(&[0; 2]);
    write(buf);
    let len = u16::try_from(buf.len() - pos - 2).expect("bounded DHCPv6 state fits TLV");
    buf[pos..pos + 2].copy_from_slice(&len.to_be_bytes());
}
fn ia_header(buf: &mut Vec<u8>, id: Iaid) {
    buf.extend_from_slice(&id.0.to_be_bytes());
    buf.extend_from_slice(&[0; 8]);
}
fn times<T>(buf: &mut Vec<u8>, lease: &Binding<T>, request: bool, now: Time) {
    if request {
        buf.extend_from_slice(&lease.lifetime.preferred.remaining(now).to_be_bytes());
        buf.extend_from_slice(&lease.lifetime.valid.remaining(now).to_be_bytes());
    } else {
        buf.extend_from_slice(&[0; 8])
    }
}
fn prefix(buf: &mut Vec<u8>, net: Prefix) {
    buf.push(net.len());
    buf.extend_from_slice(&net.ip().octets());
}
fn delegation(buf: &mut Vec<u8>, lease: &Binding<Delegation>, request: bool, now: Time) {
    option(buf, 26, |buf| {
        times(buf, lease, request, now);
        let net = lease.value.network;
        prefix(buf, net);
        if let Some(excluded) = lease.value.excluded {
            option(buf, 67, |buf| {
                buf.push(excluded.len());
                let n = usize::from(excluded.len() - net.len()).div_ceil(8);
                let subnet = (excluded.ip().to_bits() << net.len()).to_be_bytes();
                buf.extend_from_slice(&subnet[..n]);
            })
        }
    })
}

pub(crate) struct Outbound<'a> {
    pub msg: Exchange,
    pub xid: Xid,
    pub start: Time,
    pub client: &'a Identity,
    pub server: Option<&'a [u8]>,
    pub config: &'a Dhcp,
    pub bindings: &'a Bindings,
}
impl Outbound<'_> {
    pub fn encode(&self, now: Time, buf: &mut Vec<u8>) {
        let msg = self.msg;
        let d = self.config;
        let request = msg == Exchange::Request;
        let solicit = msg == Exchange::Solicit;
        buf.clear();
        buf.push(msg.number());
        buf.extend_from_slice(&self.xid.0);
        let elapsed = u16::try_from(now.since(self.start) / 10).unwrap_or(u16::MAX);
        put(buf, 8, &elapsed.to_be_bytes());
        option(buf, 6, |buf| {
            let standard = &[21u16, 22, 23, 24, 31, 56, 67, 103];
            let mut count = d.requested.len();
            for &code in &d.requested {
                if requested(code, msg) {
                    buf.extend_from_slice(&code.to_be_bytes())
                }
            }
            if !d.strict_oro && count + standard.len() <= MAX_STATE / 2 {
                for &code in standard {
                    if requested(code, msg) {
                        buf.extend_from_slice(&code.to_be_bytes())
                    }
                }
                count += standard.len();
            }
            if count + 3 <= MAX_STATE / 2 {
                for code in [83u16, 82, 32] {
                    if requested(code, msg) {
                        buf.extend_from_slice(&code.to_be_bytes())
                    }
                }
            }
        });
        put(buf, 1, &self.client.duid);
        if let Some(id) = self.server
            && !matches!(msg, Exchange::Solicit | Exchange::Rebind)
        {
            put(buf, 2, id)
        }
        buf.extend_from_slice(&d.sent);
        if (solicit || request) && d.accept_reconfigure {
            put(buf, 20, &[])
        }
        if d.fqdn
            && !self.client.fqdn.is_empty()
            && matches!(
                msg,
                Exchange::Solicit | Exchange::Request | Exchange::Renew | Exchange::Rebind
            )
        {
            put(buf, 39, &self.client.fqdn);
        }
        if msg == Exchange::Info {
            return;
        }
        if d.na != Mode::None
            && (solicit || request && d.strict_7550 || !self.bindings.addresses.is_empty())
        {
            option(buf, 3, |buf| {
                ia_header(buf, self.client.iaid);
                for binding in &self.bindings.addresses {
                    option(buf, 5, |buf| {
                        buf.extend_from_slice(&binding.value.octets());
                        times(buf, binding, request, now);
                    })
                }
            });
        }
        if d.pd == Mode::None {
            return;
        }
        if solicit || (request && self.bindings.delegated.is_empty()) {
            for hint in &d.hints {
                option(buf, 25, |buf| {
                    ia_header(buf, hint.id);
                    if hint.network.len() > 0 {
                        option(buf, 26, |buf| {
                            buf.extend_from_slice(&[0; 8]);
                            prefix(buf, hint.network)
                        })
                    }
                });
            }
        } else {
            // The input is capped at 17 records. Stable IAID order is ABI;
            // allocating a hash table to group these would not buy anything.
            let leases = &self.bindings.delegated;
            for (i, binding) in leases.iter().enumerate() {
                if leases[..i].iter().any(|b| b.id == binding.id) {
                    continue;
                }
                option(buf, 25, |buf| {
                    ia_header(buf, binding.id);
                    for b in leases[i..].iter().filter(|b| b.id == binding.id) {
                        delegation(buf, b, request, now)
                    }
                })
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Options;
    #[test]
    fn packet_order_and_oro() {
        let d = Dhcp::default();
        let client = Identity::new("eth0", &d, [0, 1, 2, 3, 4, 5], "router");
        assert_eq!(client.duid, [0, 3, 0, 1, 0, 1, 2, 3, 4, 5]);
        let mut bytes = Vec::new();
        for (msg, expected, oro) in [
            (
                Exchange::Solicit,
                vec![8, 6, 1, 20, 39, 3],
                vec![21, 22, 23, 24, 31, 56, 67, 103, 82],
            ),
            (
                Exchange::Request,
                vec![8, 6, 1, 2, 20, 39],
                vec![21, 22, 23, 24, 31, 56, 67, 103],
            ),
            // The supplied server turns this into a response to
            // Reconfigure (§18.2.6); ordinary stateless Info has no server.
            (
                Exchange::Info,
                vec![8, 6, 1, 2],
                vec![21, 22, 23, 24, 31, 56, 103, 83, 32],
            ),
        ] {
            Outbound {
                msg,
                xid: Xid([1, 2, 3]),
                start: Time(1),
                client: &client,
                server: Some(&[1, 2]),
                config: &d,
                bindings: &Bindings::default(),
            }
            .encode(Time(1_000_000), &mut bytes);
            let opts = Options::parse(&bytes[4..]).unwrap();
            assert_eq!(opts.first(8).unwrap(), [255, 255]);
            assert_eq!(opts.map(|o| o.code).collect::<Vec<_>>(), expected);
            assert_eq!(
                opts.first(6)
                    .unwrap()
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|w| w[1])
                    .collect::<Vec<_>>(),
                oro
            );
        }
    }
}
