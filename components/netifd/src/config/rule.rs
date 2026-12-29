//! Parse a complete policy selector or omit the entire rule. Dropping one
//! malformed field could accidentally match unrelated traffic.
use super::{b_opt, config_integer, parse_v4, parse_v6, s_opt, Section};
use crate::rt::{resolve_rt_table, resolve_rt_type};
use std::net::IpAddr;

/// The interface fields hold logical names until the matching L3 links are up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub v6: bool,
    pub priority: u32,
    pub input: Option<String>,
    pub output: Option<String>,
    pub invert: bool,
    pub src: Option<(IpAddr, u8)>,
    pub dest: Option<(IpAddr, u8)>,
    pub tos: u8,
    pub mark: Option<(u32, Option<u32>)>,
    pub lookup: Option<u32>,
    pub action: Option<u8>,
    pub goto: Option<u32>,
    pub suppress: Option<u32>,
    pub uid: Option<(u32, u32)>,
    pub protocol: Option<u8>,
    pub sport: Option<(u16, u16)>,
    pub dport: Option<(u16, u16)>,
}

impl Rule {
    pub fn depends_on(&self, name: &str) -> bool {
        self.input.as_deref() == Some(name) || self.output.as_deref() == Some(name)
    }
}

fn range<T: std::str::FromStr + Ord>(s: &str) -> Option<(T, T)> {
    let (lo, hi) = s.split_once('-').unwrap_or((s, s));
    let lo = lo.parse().ok()?;
    let hi = hi.parse().ok()?;
    (lo <= hi).then_some((lo, hi))
}

fn number(s: &str) -> Option<u32> {
    if s.is_empty() {
        return None;
    }
    config_integer(s)?.try_into().ok()
}

fn mark(s: &str) -> Option<(u32, Option<u32>)> {
    Some(match s.split_once('/') {
        Some((value, mask)) => (number(value)?, Some(number(mask)?)),
        None => (number(s)?, None),
    })
}

fn ip_protocol(name: &str) -> Option<u8> {
    if let Some(id) = number(name) {
        // In fib_rules zero would turn an explicit selector into a wildcard.
        return u8::try_from(id).ok().filter(|v| *v != 0);
    }
    let protocols = std::fs::read_to_string("/etc/protocols").ok()?;
    protocols.lines().find_map(|line| {
        let mut fields = line.split('#').next()?.split_ascii_whitespace();
        let proto = fields.next()?;
        let id = fields.next()?.parse::<u8>().ok()?;
        (id != 0 && (name == proto || fields.any(|alias| alias == name))).then_some(id)
    })
}

fn field<T>(
    s: &Section,
    key: &'static str,
    parse: impl FnOnce(&str) -> Option<T>,
) -> Result<Option<T>, &'static str> {
    s_opt(s, key).map(|v| parse(&v).ok_or(key)).transpose()
}

pub(super) fn parse(s: &Section, v6: bool, order: u32) -> Result<Rule, &'static str> {
    let prefix = |v: &str| {
        if v6 {
            parse_v6(v).map(|(ip, n)| (ip.into(), n))
        } else {
            parse_v4(v, None).map(|(ip, n)| (ip.into(), n))
        }
    };
    let priority = field(s, "priority", number)?.unwrap_or(order);
    let action = field(s, "action", |v| {
        let code = resolve_rt_type(v).or_else(|| number(v))?;
        u8::try_from(code).ok().filter(|&action| action != 0)
    })?;
    let goto = field(s, "goto", number)?;
    if goto.is_some_and(|id| id <= priority || action.is_some()) {
        return Err("goto");
    }
    Ok(Rule {
        v6,
        priority,
        action,
        goto,
        input: s_opt(s, "in"),
        output: s_opt(s, "out"),
        invert: b_opt(s, "invert") == Some(true),
        src: field(s, "src", prefix)?,
        dest: field(s, "dest", prefix)?,
        tos: field(s, "tos", |v| u8::try_from(number(v)?).ok())?.unwrap_or(0),
        mark: field(s, "mark", mark)?,
        lookup: field(s, "lookup", resolve_rt_table)?,
        suppress: field(s, "suppress_prefixlength", |v| {
            number(v).filter(|&n| n <= if v6 { 128 } else { 32 })
        })?,
        uid: field(s, "uidrange", range)?,
        protocol: field(s, "ipproto", ip_protocol)?,
        sport: field(s, "sport", range)?,
        dport: field(s, "dport", range)?,
    })
}
