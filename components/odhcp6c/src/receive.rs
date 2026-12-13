//! Validate an entire DHCPv6 envelope and select only the options appropriate
//! to the outstanding exchange. Keep candidate and published state separate.
use crate::config::{Authentication, Dhcp, Exchange, Mode, passthru};
use crate::encode::{Identity, Xid};
use crate::lease::{Association, Bindings, Kind};
use crate::wire::{MAX_STATE, Options, Time, at, ip, portal, u16be, u32be};
use std::net::Ipv6Addr;
use subtle::ConstantTimeEq;

pub(crate) const MAX_REPLY: usize = 1536;

pub(crate) struct Envelope<'a> {
    pub raw: &'a [u8],
    pub server: &'a [u8],
    pub options: Options<'a>,
}
impl<'a> Envelope<'a> {
    pub fn read(
        raw: &'a [u8],
        client: &Identity,
        server: Option<&[u8]>,
        exchange: Option<(Exchange, Xid)>,
    ) -> Option<Self> {
        if !(4..=MAX_REPLY).contains(&raw.len()) {
            return None;
        }
        let kind = raw[0];
        let xid = Xid(at(raw, 1)?);
        match exchange {
            Some((msg, id))
                if xid == id && (kind == 7 || (kind == 2 && msg == Exchange::Solicit)) => {}
            // RFC 9915 §18.2.11: the Reconfigure transaction id is
            // ignored. Client/server, message type and authentication are
            // still mandatory; an active exchange never accepts this case.
            None if kind == 10 && server.is_some() => (),
            _ => return None,
        }
        let options = Options::parse(&raw[4..])?;
        let mut cl = None;
        let mut srv = None;
        let mut auth = false;
        let mut reconf = false;
        for o in options {
            match o.code {
                1 if cl.is_none() => cl = Some(o.data),
                2 if srv.is_none() && (1..=130).contains(&o.data.len()) => srv = Some(o.data),
                11 if !auth => auth = true,
                19 if !reconf && o.data.len() == 1 => reconf = true,
                1 | 2 | 5 | 11 | 19 | 26 | 67 => return None,
                3 | 25 => {
                    if o.data.len() < 12 || matches!(exchange, Some((Exchange::Info, _))) {
                        return None;
                    }
                    Options::parse(&o.data[12..])?;
                }
                _ => (),
            }
        }
        let duid = srv?;
        if cl? != client.duid || server.is_some_and(|s| s != duid) {
            return None;
        }
        Some(Self {
            raw,
            server: duid,
            options,
        })
    }
}

/// Only these authenticated instructions are meaningful in Bound.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Directive {
    Renew,
    Rebind,
    Information,
}
impl Directive {
    pub fn exchange(self) -> Exchange {
        match self {
            Self::Renew => Exchange::Renew,
            Self::Rebind => Exchange::Rebind,
            Self::Information => Exchange::Info,
        }
    }
}

// Scoped to the selected client/server association; deliberately not Debug.
// Reconfigure never has an implicit all-zero key.
#[derive(Default)]
pub(crate) struct Reconfigure {
    key: Option<[u8; 16]>,
    last: Option<u64>,
}
impl Reconfigure {
    pub fn install(&mut self, options: Options<'_>) {
        if let Some(auth) = options.first(11)
            && auth.len() == 28
            && auth[..3] == [3, 1, 0]
            && auth[11] == 1
        {
            let next = at(auth, 12);
            if self.key != next {
                self.key = next;
                self.last = None;
            }
        }
    }
    pub fn accept(
        &mut self,
        msg: &Envelope<'_>,
        config: &Dhcp,
        destination: Ipv6Addr,
    ) -> Option<Directive> {
        if !config.accept_reconfigure || destination.is_multicast() || destination.is_unspecified()
        {
            return None;
        }
        let action = match msg.options.first(19)? {
            [5] => Directive::Renew,
            [6] => Directive::Rebind,
            [11] if msg.options.first(3).is_none() && msg.options.first(25).is_none() => {
                Directive::Information
            }
            _ => return None,
        };
        let auth = msg.options.first(11)?;
        match config.auth {
            Authentication::None => return None,
            Authentication::Token => {
                if auth.len() < 12
                    || auth[..2] != [0, 0]
                    || !bool::from(auth[11..].ct_eq(config.token.as_deref()?.as_bytes()))
                {
                    return None;
                }
            }
            Authentication::ReconfigureKey => {
                if auth.len() != 28 || auth[..3] != [3, 1, 0] || auth[11] != 2 {
                    return None;
                }
                let counter = u64::from_be_bytes(at(auth, 3)?);
                if self.last.is_some_and(|seen| counter <= seen) {
                    return None;
                }
                let offset = auth.as_ptr().addr().checked_sub(msg.raw.as_ptr().addr())? + 12;
                let mut packet = msg.raw.to_vec();
                packet.get_mut(offset..offset + 16)?.fill(0);
                if !bool::from(hmac(&self.key?, &packet).as_slice().ct_eq(&auth[12..])) {
                    return None;
                }
                // Commit replay state only after the entire envelope and MAC.
                self.last = Some(counter);
            }
        }
        Some(action)
    }
}

/// RFC 2104 composition, only for the legacy RKAP algorithm on the wire.
/// The key is fixed at 16 octets; never use a bare digest to check a MAC.
fn hmac(key: &[u8; 16], packet: &[u8]) -> [u8; 16] {
    use owrt_ubus::digest::md5;
    let mut inner = Vec::with_capacity(64 + packet.len());
    inner.resize(64, 0x36);
    let mut outer = [0x5c; 80];
    for (i, &byte) in key.iter().enumerate() {
        inner[i] ^= byte;
        outer[i] ^= byte
    }
    inner.extend_from_slice(packet);
    outer[64..].copy_from_slice(&md5(&inner));
    md5(&outer)
}

#[derive(Default, Clone)]
pub(crate) struct Services {
    pub dns: Vec<u8>,
    pub search: Vec<u8>,
    pub sntp: Vec<u8>,
    pub ntp: Vec<u8>,
    pub ntp_names: Vec<u8>,
    pub sip: Vec<u8>,
    pub sip_domain: Vec<u8>,
    pub aftr: Vec<u8>,
    pub s46: [Vec<u8>; 3],
    pub portal: Option<String>,
    pub passthru: Vec<u8>,
    pub custom: Vec<u8>,
}

fn append(to: &mut Vec<u8>, bytes: &[u8]) {
    if to.len() + bytes.len() <= MAX_STATE {
        to.extend_from_slice(bytes)
    }
}
impl Services {
    pub fn parse(options: Options<'_>) -> Self {
        let mut out = Self::default();
        for o in options {
            let d = o.data;
            match o.code {
                3 | 11 | 12 | 13 | 25 | 32 | 82 | 83 => (),
                23 => {
                    if d.len().is_multiple_of(16) {
                        append(&mut out.dns, d)
                    }
                }
                24 => append(&mut out.search, d),
                31 => {
                    if d.len().is_multiple_of(16) {
                        append(&mut out.sntp, d)
                    }
                }
                56 => {
                    if let Some(inner) = Options::parse(d) {
                        for sub in inner {
                            match sub.code {
                                1 | 2 if sub.data.len() == 16 => append(&mut out.ntp, sub.data),
                                3 => append(&mut out.ntp_names, sub.data),
                                _ => (),
                            }
                        }
                    }
                }
                22 => {
                    if d.len() == 16 {
                        append(&mut out.sip, d)
                    }
                }
                21 => append(&mut out.sip_domain, d),
                64 => {
                    if d.len() > 3 && out.aftr.is_empty() {
                        append(&mut out.aftr, d)
                    }
                }
                94..=96 => {
                    let slot = &mut out.s46[usize::from(o.code - 94)];
                    if (o.code != 94 || slot.is_empty()) && Options::parse(d).is_some() {
                        append(slot, d)
                    }
                }
                103 => {
                    if let Some(uri) = portal(d) {
                        out.portal = Some(uri.into())
                    }
                }
                _ => append(&mut out.custom, o.raw),
            }
            if passthru(o.code) {
                append(&mut out.passthru, o.raw)
            }
        }
        out
    }
}
pub(crate) fn max_rt(options: Options<'_>, code: u16) -> Option<u32> {
    let d = options.first(code)?;
    if d.len() != 4 {
        return None;
    }
    u32be(d, 0).filter(|n| (60..=86400).contains(n))
}
pub(crate) fn unicast(config: &Dhcp, options: Options<'_>) -> Option<Ipv6Addr> {
    if config.ignore_unicast {
        return None;
    }
    let bytes = options.first(12)?;
    if bytes.len() != 16 {
        return None;
    }
    ip(bytes, 0)
        .filter(|addr| !addr.is_multicast() && !addr.is_unspecified() && !addr.is_loopback())
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Status {
    Success,
    Retry,
    Multicast,
    Request,
}
pub(crate) struct Applied {
    pub bindings: Bindings,
    pub status: Status,
    pub updated: usize,
}
impl Applied {
    pub fn read(
        msg: Exchange,
        config: &Dhcp,
        client: &Identity,
        mut bindings: Bindings,
        now: Time,
        options: Options<'_>,
    ) -> Self {
        let mut status = Status::Success;
        let mut updated = 0;
        bindings.expire(now, true);
        for o in options {
            if o.code == 13 {
                match u16be(o.data, 0) {
                    Some(5)
                        if matches!(
                            msg,
                            Exchange::Request
                                | Exchange::Renew
                                | Exchange::Release
                                | Exchange::Decline
                        ) =>
                    {
                        status = Status::Multicast
                    }
                    Some(1) => status = Status::Retry,
                    Some(2 | 6) if msg == Exchange::Request => status = Status::Retry,
                    _ => (),
                }
                continue;
            }
            let kind = match o.code {
                3 if config.na != Mode::None => Kind::Na,
                25 if config.pd != Mode::None => Kind::Pd,
                _ => continue,
            };
            let Some(ia) = Association::parse(kind, o.data) else {
                continue;
            };
            match kind {
                Kind::Na if ia.id != client.iaid => continue,
                Kind::Pd if !config.hints.iter().any(|hint| hint.id == ia.id) => continue,
                _ => (),
            }
            if let Some(error) = ia.error() {
                match error {
                    3 if matches!(msg, Exchange::Renew | Exchange::Rebind) => {
                        status = Status::Request
                    }
                    2 | 6 => (),
                    _ => status = Status::Retry,
                }
                continue;
            }
            let result = bindings.apply(ia, now);
            if result.failed {
                status = Status::Retry
            }
            updated += result.count;
        }
        Self {
            bindings,
            status,
            updated,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{hex, put};
    #[test]
    fn rfc2202_hmac_md5() {
        assert_eq!(
            hex(&hmac(&[0x0b; 16], b"Hi There")),
            "9294727a3638bb1c13f48ef8158bfc9d"
        );
    }
    #[test]
    fn server_bound_replay() {
        let d = Dhcp::default();
        let id = Identity::new("wan", &d, [2; 6], "");
        let mut buf = vec![10, 0, 0, 0];
        put(&mut buf, 1, &id.duid);
        put(&mut buf, 2, &[5; 6]);
        put(&mut buf, 19, &[5]);
        let mut auth = [0; 28];
        auth[..2].copy_from_slice(&[3, 1]);
        auth[11] = 2;
        put(&mut buf, 11, &auth);
        let mac = hmac(&[7; 16], &buf);
        let n = buf.len();
        buf[n - 16..].copy_from_slice(&mac);
        let valid = Envelope::read(&buf, &id, Some(&[5; 6]), None).unwrap();
        let mut state = Reconfigure::default();
        let dst = "2001:db8::1".parse().unwrap();
        assert_eq!(state.accept(&valid, &d, dst), None);
        state.key = Some([7; 16]);
        assert_eq!(state.accept(&valid, &d, "ff02::1".parse().unwrap()), None);
        assert_eq!(state.accept(&valid, &d, dst), Some(Directive::Renew));
        assert_eq!(state.accept(&valid, &d, dst), None);
    }
}
