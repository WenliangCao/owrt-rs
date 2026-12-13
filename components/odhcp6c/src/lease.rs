//! Identity associations (RFC 9915 §§21.4, 21.6, 21.21, 21.22).
//! Keep withdrawn PD entries until the next accepted reply: the netifd
//! callback must see them even though they are not renewable resources.
use super::wire::{Deadline, Iaid, Lifetimes, MAX_STATE, Options, Prefix, Time, ip, u16be, u32be};
use std::net::Ipv6Addr;

const MAX_BINDINGS: usize = MAX_STATE / 60;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Delegation {
    pub network: Prefix,
    pub excluded: Option<Prefix>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Binding<T> {
    pub id: Iaid,
    pub value: T,
    pub lifetime: Lifetimes,
    pub renew: Deadline,
    pub rebind: Deadline,
}
impl<T> Binding<T> {
    fn new(ia: &Association<'_>, value: T, now: Time, preferred: u32, valid: u32) -> Option<Self> {
        let lifetime = Lifetimes::new(now, preferred, valid)?;
        let t1 = if ia.t1 > 0 {
            ia.t1
        } else if preferred == u32::MAX {
            u32::MAX
        } else {
            preferred / 2
        };
        let t2 = if ia.t2 > 0 {
            ia.t2
        } else if preferred == u32::MAX {
            u32::MAX
        } else {
            (u64::from(preferred) * 4 / 5) as u32
        };
        Some(Self {
            id: ia.id,
            value,
            lifetime,
            renew: Deadline::after(now, t1.min(t2)),
            rebind: Deadline::after(now, t2),
        })
    }
}
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Bindings {
    pub addresses: Vec<Binding<Ipv6Addr>>,
    pub delegated: Vec<Binding<Delegation>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Timers {
    pub t1: Deadline,
    pub t2: Deadline,
    pub expire: Deadline,
}

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Na,
    Pd,
}
#[derive(Clone, Copy)]
pub(crate) struct Association<'a> {
    pub kind: Kind,
    pub id: Iaid,
    t1: u32,
    t2: u32,
    options: Options<'a>,
}
impl<'a> Association<'a> {
    pub fn parse(kind: Kind, data: &'a [u8]) -> Option<Self> {
        let (id, t1, t2) = (Iaid(u32be(data, 0)?), u32be(data, 4)?, u32be(data, 8)?);
        if t2 != 0 && t1 > t2 {
            return None;
        }
        Some(Self {
            kind,
            id,
            t1,
            t2,
            options: Options::parse(&data[12..])?,
        })
    }
    pub fn error(self) -> Option<u16> {
        failure(self.options)
    }
}
fn failure(options: Options<'_>) -> Option<u16> {
    options
        .filter(|o| o.code == 13)
        .filter_map(|o| u16be(o.data, 0))
        .find(|n| *n != 0)
}
fn exclusion(prefix: Prefix, data: &[u8]) -> Option<Prefix> {
    // RFC 6603 §4.2 represents the intervening bits MSB first. Work in
    // the whole IPv6 address, including cases straddling a 32-bit word.
    let length = *data.first()?;
    let width = length.checked_sub(prefix.len())?;
    if length > 128 || width == 0 || data.len() != 1 + usize::from(width).div_ceil(8) {
        return None;
    }
    let padding = (8 - width % 8) % 8;
    if *data.last()? & ((1u8 << padding) - 1) != 0 {
        return None;
    }
    let subnet = Prefix::partial(width, &data[1..])?.ip().to_bits();
    Prefix::new(
        Ipv6Addr::from(prefix.ip().to_bits() | (subnet >> prefix.len())),
        length,
    )
}

#[derive(Debug, Default, Eq, PartialEq)]
pub(crate) struct Applied {
    pub count: usize,
    pub failed: bool,
}
fn replace<T>(list: &mut Vec<Binding<T>>, new: Binding<T>, same: impl Fn(&T, &T) -> bool) -> bool {
    if let Some(old) = list
        .iter_mut()
        .find(|old| old.id == new.id && same(&old.value, &new.value))
    {
        *old = new;
    } else if list.len() < MAX_BINDINGS {
        list.push(new);
    } else {
        return false;
    }
    true
}
impl Bindings {
    pub fn apply(&mut self, ia: Association<'_>, now: Time) -> Applied {
        let mut applied = Applied::default();
        for field in ia.options {
            let body = field.data;
            let accepted = match (ia.kind, field.code) {
                (Kind::Na, 5) if body.len() >= 24 => {
                    let Some(nested) = Options::parse(&body[24..]) else {
                        continue;
                    };
                    if failure(nested).is_some() {
                        applied.failed = true;
                        continue;
                    }
                    let (Some(addr), Some(p), Some(v)) =
                        (ip(body, 0), u32be(body, 16), u32be(body, 20))
                    else {
                        continue;
                    };
                    if addr.is_multicast()
                        || addr.is_unspecified()
                        || addr.is_unicast_link_local()
                        || addr.is_loopback()
                    {
                        continue;
                    }
                    let Some(binding) = Binding::new(&ia, addr, now, p, v) else {
                        continue;
                    };
                    replace(&mut self.addresses, binding, PartialEq::eq)
                }
                (Kind::Pd, 26) if body.len() >= 25 => {
                    let Some(nested) = Options::parse(&body[25..]) else {
                        continue;
                    };
                    if failure(nested).is_some() {
                        applied.failed = true;
                        continue;
                    }
                    let (Some(network), Some(p), Some(v)) = (
                        ip(body, 9).and_then(|a| Prefix::new(a, body[8])),
                        u32be(body, 0),
                        u32be(body, 4),
                    ) else {
                        continue;
                    };
                    let excluded = if let Some(option) = nested.first(67) {
                        let Some(value) = exclusion(network, option) else {
                            continue;
                        };
                        Some(value)
                    } else {
                        None
                    };
                    let Some(binding) =
                        Binding::new(&ia, Delegation { network, excluded }, now, p, v)
                    else {
                        continue;
                    };
                    replace(&mut self.delegated, binding, |a, b| a.network == b.network)
                }
                _ => continue,
            };
            applied.count += usize::from(accepted);
        }
        applied
    }
    pub fn count(&self) -> usize {
        self.addresses.len() + self.delegated.len()
    }
    pub fn expire(&mut self, now: Time, consume_withdrawals: bool) {
        self.addresses.retain(|a| a.lifetime.valid.at() > now);
        if consume_withdrawals {
            self.delegated.retain(|p| p.lifetime.valid.at() > now)
        }
    }
    pub fn timers(&self, now: Time) -> Option<Timers> {
        let mut renew = Deadline::NEVER;
        let mut rebind = Deadline::NEVER;
        let mut end = None;
        for (t1, t2, valid) in self
            .addresses
            .iter()
            .map(|b| (b.renew, b.rebind, b.lifetime.valid))
            .chain(
                self.delegated
                    .iter()
                    .map(|b| (b.renew, b.rebind, b.lifetime.valid)),
            )
        {
            if valid.at() <= now {
                continue;
            }
            renew = renew.min(t1.min(valid));
            rebind = rebind.min(t2.min(valid));
            end = Some(end.unwrap_or(valid).max(valid));
        }
        Some(Timers {
            t1: renew,
            t2: rebind,
            expire: end?,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::put;
    #[test]
    fn pd_subnet_id_bits() {
        let base = Prefix::new("2001:db8:3400::".parse().unwrap(), 56).unwrap();
        assert_eq!(
            exclusion(base, &[64, 0xab]).unwrap().to_string(),
            "2001:db8:3400:ab::/64"
        );
        for bits in 1..=72 {
            let mut raw = vec![0xff; 1 + usize::from(bits).div_ceil(8)];
            raw[0] = 56 + bits;
            *raw.last_mut().unwrap() <<= (8 - bits % 8) % 8;
            let subnet = exclusion(base, &raw).unwrap();
            raw.push(0);
            assert!(exclusion(base, &raw).is_none());
            assert_eq!(
                subnet.ip().to_bits().count_ones(),
                base.ip().to_bits().count_ones() + u32::from(bits)
            );
        }
        assert!(exclusion(base, &[56]).is_none());
    }
    #[test]
    fn ia_timers_and_withdrawals() {
        let mut value = Bindings::default();
        for (now, preferred, valid) in [(0, 451u32, 900u32), (100, 0, 0)] {
            let mut ia = vec![0; 12];
            ia[3] = 3;
            let mut body = [preferred.to_be_bytes(), valid.to_be_bytes()].concat();
            body.push(56);
            body.extend_from_slice(&"2001:db8:3400::".parse::<Ipv6Addr>().unwrap().octets());
            put(&mut ia, 26, &body);
            assert_eq!(
                value
                    .apply(Association::parse(Kind::Pd, &ia).unwrap(), Time(now))
                    .count,
                1
            );
            assert_eq!(value.delegated.len(), 1);
            if now == 0 {
                let timers = value.timers(Time(0)).unwrap();
                assert_eq!(
                    (timers.t1.at(), timers.t2.at(), timers.expire.at()),
                    (Time(225000), Time(360000), Time(900000))
                );
            }
        }
        assert!(value.timers(Time(100)).is_none());
        value.expire(Time(100), false);
        assert_eq!(value.count(), 1);
        value.expire(Time(100), true);
        assert_eq!(value.count(), 0);
    }
}
