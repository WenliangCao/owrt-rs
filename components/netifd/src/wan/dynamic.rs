//! Dynamic protocol requests. Validate configuration before any link change,
//! but consult installed handlers and the effective zone *after* link-up.

use super::{name_token, put_string, Effects, Env};
use owrt_ubus::BlobBuf;
use std::net::{Ipv4Addr, Ipv6Addr};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Plugin {
    Map,
    Nat46,
    Dslite,
    Clat,
}

impl Plugin {
    pub(super) fn path(self) -> &'static str {
        match self {
            Self::Map => "/lib/netifd/proto/map.sh",
            Self::Nat46 => "/proc/net/nat46/control",
            Self::Dslite => "/lib/netifd/proto/dslite.sh",
            Self::Clat => "/lib/netifd/proto/464xlat.sh",
        }
    }
}

struct Target<'a> {
    name: Option<&'a str>,
    zone: &'a str,
    delegate: Option<bool>,
}

impl<'a> Target<'a> {
    fn parse(name: &'a str, zone: &'a str, delegate: &str) -> Option<Self> {
        let name = match name {
            "" | "1" => None,
            n if name_token(n) => Some(n),
            _ => return None,
        };
        let delegate = match delegate {
            "" => None,
            "1" => Some(true),
            "0" => Some(false),
            _ => return None,
        };
        Some(Self {
            name,
            zone,
            delegate,
        })
    }

    fn emit_delegate(&self, b: &mut BlobBuf) {
        if let Some(value) = self.delegate {
            b.msg_bool("delegate", value);
        }
    }
}

enum Rule<'a> {
    Encapsulate(&'a str),
    Translate(&'a str),
    Lightweight { rule: &'a str, addresses: String },
}

enum Kind<'a> {
    SixRd {
        peer: &'a str,
        v4bits: u8,
        prefix: &'a str,
        bits: u8,
        mtu: &'a str,
    },
    Map {
        rule: Rule<'a>,
        prefixes: String,
        encap: &'a str,
    },
    Dslite {
        peer: &'a str,
        mtu: &'a str,
        encap: &'a str,
    },
    Clat {
        addresses: String,
    },
}

pub(super) struct Tunnel<'a> {
    interface: &'a str,
    inherited: &'a str,
    target: Target<'a>,
    kind: Kind<'a>,
}

impl<'a> Tunnel<'a> {
    pub(super) fn six_rd(interface: &'a str, env: &'a Env) -> Option<Self> {
        let mut parts = env.get("ip6rd").split(' ');
        let v4bits = parts.next()?.parse::<u8>().ok()?;
        let bits = parts.next()?.parse::<u8>().ok()?;
        let prefix = parts.next()?;
        let peer = parts.next()?;
        if v4bits > 32 || bits > 128 {
            return None;
        }
        prefix.parse::<Ipv6Addr>().ok()?;
        peer.parse::<Ipv4Addr>().ok()?;
        Some(Self {
            interface,
            inherited: env.get("ZONE"),
            target: Target::parse(
                env.get("IFACE6RD"),
                env.get("ZONE6RD"),
                env.get("IFACE6RD_DELEGATE"),
            )?,
            kind: Kind::SixRd {
                peer,
                v4bits,
                prefix,
                bits,
                mtu: env.get("MTU6RD"),
            },
        })
    }

    pub(super) fn message(self, io: &mut impl Effects) -> BlobBuf {
        let mut b = BlobBuf::with_capacity(384);
        let suffix = if matches!(self.kind, Kind::SixRd { .. }) {
            "6"
        } else {
            "4"
        };
        if let Some(name) = self.target.name {
            b.msg_string("name", name);
        } else {
            b.msg_string("name", &format!("{}_{suffix}", self.interface));
        }
        b.msg_string("ifname", &format!("@{}", self.interface));
        let discovered;
        let zone = if !self.target.zone.is_empty() {
            self.target.zone
        } else if !self.inherited.is_empty() {
            self.inherited
        } else {
            discovered = io.zone(self.interface);
            &discovered
        };
        match self.kind {
            Kind::SixRd {
                peer,
                v4bits,
                prefix,
                bits,
                mtu,
            } => {
                b.msg_string("proto", "6rd")
                    .msg_string("peeraddr", peer)
                    .msg_u32("ip4prefixlen", v4bits.into())
                    .msg_string("ip6prefix", prefix)
                    .msg_u32("ip6prefixlen", bits.into())
                    .msg_string("tunlink", self.interface);
                self.target.emit_delegate(&mut b);
                put_string(&mut b, "zone", zone);
                put_string(&mut b, "mtu", mtu);
            }
            Kind::Map {
                rule,
                prefixes,
                encap,
            } => {
                let (kind, rule, addresses) = match rule {
                    Rule::Encapsulate(text) => ("map-e", text, None),
                    Rule::Translate(text) => ("map-t", text, None),
                    Rule::Lightweight { rule, addresses } => ("lw4o6", rule, Some(addresses)),
                };
                b.msg_string("proto", "map")
                    .msg_string("type", kind)
                    .msg_string("_prefsig", &prefixes);
                if let Some(sig) = addresses {
                    b.msg_string("_addrsig", &sig);
                }
                b.msg_string("rule", rule)
                    .msg_string("tunlink", self.interface);
                put_string(&mut b, "zone", zone);
                put_string(&mut b, "encaplimit", encap);
                self.target.emit_delegate(&mut b);
            }
            Kind::Dslite { peer, mtu, encap } => {
                b.msg_string("proto", "dslite")
                    .msg_string("peeraddr", peer)
                    .msg_string("tunlink", self.interface);
                put_string(&mut b, "zone", zone);
                put_string(&mut b, "mtu", mtu);
                put_string(&mut b, "encaplimit", encap);
                self.target.emit_delegate(&mut b);
            }
            Kind::Clat { addresses } => {
                b.msg_string("proto", "464xlat")
                    .msg_string("tunlink", self.interface)
                    .msg_string("_addrsig", &addresses);
                put_string(&mut b, "zone", zone);
                self.target.emit_delegate(&mut b);
            }
        }
        b
    }
}

struct Mapping<'a> {
    target: Target<'a>,
    encapsulation: &'a str,
    translation: &'a str,
    lightweight: &'a str,
    limit: &'a str,
}

impl<'a> Mapping<'a> {
    fn choose(
        self,
        io: &mut impl Effects,
        delegated: &[&str],
        addresses: &[&str],
    ) -> Option<(Target<'a>, Kind<'a>)> {
        if !io.available(Plugin::Map) {
            return None;
        }
        let rule = if !self.encapsulation.is_empty() {
            Rule::Encapsulate(self.encapsulation)
        } else if !self.translation.is_empty() && io.available(Plugin::Nat46) {
            Rule::Translate(self.translation)
        } else if !self.lightweight.is_empty() {
            Rule::Lightweight {
                rule: self.lightweight,
                addresses: signature(addresses),
            }
        } else {
            return None;
        };
        Some((
            self.target,
            Kind::Map {
                rule,
                prefixes: signature(delegated),
                encap: self.limit,
            },
        ))
    }
}

struct Aftr<'a> {
    target: Target<'a>,
    peer: &'a str,
    mtu: &'a str,
    limit: &'a str,
}

pub(super) struct Candidates<'a> {
    interface: &'a str,
    inherited: &'a str,
    // MAP is rare. Box only an actual offer, not every activation.
    map: Option<Box<Mapping<'a>>>,
    dslite: Option<Aftr<'a>>,
    clat: Option<Target<'a>>,
    sources: Vec<&'a str>,
    pd_count: usize,
}

// A leading blank (not just one between elements) is part of the signature.
fn signature(sources: &[&str]) -> String {
    let mut sig = String::with_capacity(sources.iter().map(|s| s.len() + 1).sum());
    for source in sources {
        sig.push(' ');
        sig.push_str(source);
    }
    sig
}

impl<'a> Candidates<'a> {
    pub(super) fn parse(
        env: &'a Env,
        interface: &'a str,
        sources: Vec<&'a str>,
        pd_count: usize,
    ) -> Option<Self> {
        let map = if env.get("IFACE_MAP") == "0"
            || ["MAPE", "MAPT", "LW4O6"]
                .into_iter()
                .all(|k| env.get(k).is_empty())
        {
            None
        } else {
            Some(Box::new(Mapping {
                target: Target::parse(
                    env.get("IFACE_MAP"),
                    env.get("ZONE_MAP"),
                    env.get("IFACE_MAP_DELEGATE"),
                )?,
                encapsulation: env.get("MAPE"),
                translation: env.get("MAPT"),
                lightweight: env.get("LW4O6"),
                limit: env.get("ENCAPLIMIT_MAP"),
            }))
        };
        let dslite = if env.get("AFTR").is_empty() || env.get("IFACE_DSLITE") == "0" {
            None
        } else {
            Some(Aftr {
                target: Target::parse(
                    env.get("IFACE_DSLITE"),
                    env.get("ZONE_DSLITE"),
                    env.get("IFACE_DSLITE_DELEGATE"),
                )?,
                peer: env.get("AFTR"),
                mtu: env.get("MTU_DSLITE"),
                limit: env.get("ENCAPLIMIT_DSLITE"),
            })
        };
        let clat = if env.get("IFACE_464XLAT") == "0" {
            None
        } else {
            Some(Target::parse(
                env.get("IFACE_464XLAT"),
                env.get("ZONE_464XLAT"),
                env.get("IFACE_464XLAT_DELEGATE"),
            )?)
        };
        Some(Self {
            interface,
            inherited: env.get("ZONE"),
            sources,
            pd_count,
            map,
            dslite,
            clat,
        })
    }

    pub(super) fn select(self, io: &mut impl Effects) -> Option<Tunnel<'a>> {
        let (delegated, addresses) = self.sources.split_at(self.pd_count);
        let (target, kind) =
            if let Some(choice) = self.map.and_then(|m| m.choose(io, delegated, addresses)) {
                choice
            } else if let Some(aftr) = self.dslite.filter(|_| io.available(Plugin::Dslite)) {
                (
                    aftr.target,
                    Kind::Dslite {
                        peer: aftr.peer,
                        mtu: aftr.mtu,
                        encap: aftr.limit,
                    },
                )
            } else {
                let target = self.clat.filter(|_| io.available(Plugin::Clat))?;
                (
                    target,
                    Kind::Clat {
                        addresses: signature(addresses),
                    },
                )
            };
        Some(Tunnel {
            interface: self.interface,
            inherited: self.inherited,
            target,
            kind,
        })
    }
}
