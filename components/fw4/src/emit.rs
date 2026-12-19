//! Output formatting helpers used by the templates (quote, cidr, set, ...).

use crate::ip::{self, Mask};
use crate::parse::Fw4;
use crate::state::*;
use crate::val::Num;
use std::borrow::Cow;
use std::fmt::Write as _;

fn is_plain_token(s: &str) -> bool {
    // /^([0-9A-Fa-f:.\/-]+)( \. [0-9A-Fa-f:.\/-]+)*$/
    s.split(" . ").all(|t| {
        !t.is_empty()
            && t.bytes()
                .all(|b| b.is_ascii_hexdigit() || matches!(b, b':' | b'.' | b'/' | b'-'))
    })
}

pub fn write_quoted(out: &mut String, s: &str, force: bool) {
    if force || !is_plain_token(s) {
        out.push('"');
        if !s.as_bytes().contains(&b'"') {
            out.push_str(s);
        } else {
            for ch in s.chars() {
                out.push(if ch == '"' { '\'' } else { ch });
            }
        }
        out.push('"');
    } else {
        out.push_str(s);
    }
}

pub fn write_quoted_prefix(out: &mut String, prefix: &str, suffix: &str) {
    out.push('"');
    for part in [prefix, suffix] {
        if !part.as_bytes().contains(&b'"') {
            out.push_str(part);
        } else {
            for ch in part.chars() {
                out.push(if ch == '"' { '\'' } else { ch });
            }
        }
    }
    out.push('"');
}

pub fn quote(s: &str, force: bool) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    write_quoted(&mut out, s, force);
    out
}

fn opt_str<T: ToString>(v: Option<T>) -> String {
    v.map(|x| x.to_string()).unwrap_or_else(|| "null".into())
}

pub fn cidr(a: &Addr) -> String {
    if a.range {
        return format!("{}-{}", a.addr, opt_str(a.addr2.as_ref()));
    }
    if (a.family == 4 && a.bits == Some(32)) || (a.family == 6 && a.bits == Some(128)) {
        return a.addr.clone();
    }
    // ucode `a.bits >= 0` is true for null
    let bits = a.bits.unwrap_or(0);
    if a.bits.is_none() || bits >= 0 {
        return format!(
            "{}/{}",
            opt_str(ip::apply_mask(&a.addr, Mask::Bits(bits))),
            opt_str(a.bits)
        );
    }
    format!("{}/{}", a.addr, opt_str(a.mask.as_ref()))
}

pub fn host(a: &Addr, v6brackets: bool) -> String {
    if a.range {
        return format!("{}-{}", a.addr, opt_str(a.addr2.as_ref()));
    }
    let masked = opt_str(ip::apply_mask(&a.addr, Mask::Bits(a.bits.unwrap_or(0))));
    if a.family == 6 && v6brackets {
        format!("[{masked}]")
    } else {
        masked
    }
}

pub fn port(p: &Port) -> String {
    if p.min == p.max {
        p.min.to_string()
    } else {
        format!("{}-{}", p.min, p.max)
    }
}

pub fn write_set(out: &mut String, v: &[String], force: bool) {
    // Fast path for the dominant 0- and 1-element sets (zero allocations).
    match v {
        [] => {
            out.push_str("{  }");
            return;
        }
        [only] => {
            if force {
                out.push_str("{ ");
                write_quoted(out, only, false);
                out.push_str(" }");
            } else {
                write_quoted(out, only, false);
            }
            return;
        }
        _ => {}
    }
    // first occurrence of each item, in order (ucode `uniq`)
    let mut seen: Vec<&str> = Vec::with_capacity(v.len());
    for item in v {
        let s = item.as_str();
        if !seen.contains(&s) {
            seen.push(s);
        }
    }
    if force || seen.len() != 1 {
        out.push_str("{ ");
        for (i, item) in seen.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            write_quoted(out, item, false);
        }
        out.push_str(" }");
    } else {
        write_quoted(out, seen[0], false);
    }
}

pub fn set(v: &[String], force: bool) -> String {
    let mut out = String::new();
    write_set(&mut out, v, force);
    out
}

pub fn write_set_i64(out: &mut String, v: &[i64], force: bool) {
    match v {
        [] => {
            out.push_str("{  }");
            return;
        }
        [only] => {
            if force {
                let _ = write!(out, "{{ {only} }}");
            } else {
                let _ = write!(out, "{only}");
            }
            return;
        }
        _ => {}
    }
    let mut seen: Vec<i64> = Vec::with_capacity(v.len());
    for &item in v {
        if !seen.contains(&item) {
            seen.push(item);
        }
    }
    if force || seen.len() != 1 {
        out.push_str("{ ");
        for (i, item) in seen.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            let _ = write!(out, "{item}");
        }
        out.push_str(" }");
    } else {
        let _ = write!(out, "{}", seen[0]);
    }
}

#[allow(dead_code)]
pub fn set_i64(v: &[i64], force: bool) -> String {
    let mut out = String::new();
    write_set_i64(&mut out, v, force);
    out
}

pub fn concat(v: &[String]) -> String {
    v.join(" . ")
}

/// `{{ fw4.ipproto(family) }}`: expression tags print nothing for null.
pub fn ipproto(family: i64) -> &'static str {
    match family {
        4 => "ip",
        6 => "ip6",
        _ => "",
    }
}

pub fn nfproto(family: i64, human: bool) -> &'static str {
    match family {
        4 => {
            if human {
                "IPv4"
            } else {
                "ipv4"
            }
        }
        6 => {
            if human {
                "IPv6"
            } else {
                "ipv6"
            }
        }
        _ => {
            if human {
                "IPv4/IPv6"
            } else {
                ""
            }
        }
    }
}

/// `fw4.l4proto(family, proto)`: matches `fw4.uc` / `rule.uc` / `redirect.uc`,
/// which never read `proto.invert` (and `NO_INVERT` only checks scalar options).
pub fn l4proto<'a>(family: i64, proto: &'a Proto) -> Cow<'a, str> {
    match proto.name() {
        "icmp" => Cow::Borrowed(match family {
            0 => "{ \"icmp\", \"ipv6-icmp\" }",
            6 => "ipv6-icmp",
            _ => "icmp",
        }),
        other => Cow::Borrowed(other),
    }
}

pub fn datetime(d: &DateTime) -> String {
    format!(
        "\"{:04}-{:02}-{:02} {:02}:{:02}:{:02}\"",
        d.year, d.month, d.day, d.hour, d.min, d.sec
    )
}

/// `datestamp`: dates always carry a time in fw4 (parse_date merges parse_time).
pub fn datestamp(d: &DateTime) -> String {
    datetime(d)
}

pub fn time(t: &Time) -> String {
    format!("\"{:02}:{:02}:{:02}\"", t.hour, t.min, t.sec)
}

pub fn hex(n: i64) -> String {
    format!("0x{:x}", n)
}

pub fn num(n: Num) -> String {
    n.to_ucode_string()
}

impl Fw4 {
    pub fn is_loopback_dev(&self, dev: &str) -> bool {
        if let Some(cached) = self.inputs.is_loopback_cached(dev) {
            return cached;
        }
        let flags = self.inputs.readfile(&format!("/sys/class/net/{dev}/flags"));
        let n = match flags {
            Some(s) => crate::val::parse_num_str(&s),
            None => Num::Int(0),
        };
        let is_lo = (n.as_i64() & 0x8) != 0;
        self.inputs.cache_loopback(dev, is_lo);
        is_lo
    }

    pub fn is_loopback_addr(&self, addr: &str) -> bool {
        addr.starts_with("127.") || addr == "::1" || addr == "::1/128"
    }

    pub fn filter_loopback_devs(
        &self,
        devs: Option<&Vec<String>>,
        invert: bool,
    ) -> Option<Vec<String>> {
        let out: Vec<String> = devs?
            .iter()
            .filter(|d| self.is_loopback_dev(d) == invert)
            .cloned()
            .collect();
        if out.is_empty() {
            None
        } else {
            Some(out)
        }
    }

    pub fn filter_loopback_addrs(
        &self,
        addrs: Option<&Vec<String>>,
        invert: bool,
    ) -> Option<Vec<String>> {
        let out: Vec<String> = addrs?
            .iter()
            .filter(|a| self.is_loopback_addr(a) == invert)
            .cloned()
            .collect();
        if out.is_empty() {
            None
        } else {
            Some(out)
        }
    }

    pub fn defaults(&self) -> &Defaults {
        static EMPTY: Defaults = Defaults {
            input: None,
            output: None,
            forward: None,
            drop_invalid: None,
            tcp_reject_code: None,
            any_reject_code: None,
            synflood_protect: None,
            synflood_rate: None,
            synflood_burst: None,
            auto_helper: None,
            flow_offloading: None,
            flow_offloading_hw: None,
            auto_includes: None,
        };
        self.state.defaults.as_ref().unwrap_or(&EMPTY)
    }

    fn policy(&self, which: &str, reject_as_drop: bool) -> String {
        let d = self.defaults();
        let p = match which {
            "input" => &d.input,
            "output" => &d.output,
            _ => &d.forward,
        };
        match p.as_deref() {
            Some(p) if reject_as_drop && p == "reject" => "drop".into(),
            Some(p) => p.to_owned(),
            None => "null".into(),
        }
    }

    pub fn input_policy(&self, reject_as_drop: bool) -> String {
        self.policy("input", reject_as_drop)
    }
    pub fn output_policy(&self, reject_as_drop: bool) -> String {
        self.policy("output", reject_as_drop)
    }
    pub fn forward_policy(&self, reject_as_drop: bool) -> String {
        self.policy("forward", reject_as_drop)
    }

    pub fn rules<'a>(&'a self, chain: &'a str) -> impl Iterator<Item = &'a Rule> + 'a {
        self.state.rules.iter().filter(move |r| r.chain == chain)
    }

    pub fn redirects<'a>(&'a self, chain: &'a str) -> impl Iterator<Item = &'a Redirect> + 'a {
        self.state
            .redirects
            .iter()
            .filter(move |r| r.chain == chain)
    }

    /// `fw4.includes(position, chain)` output, appended to `out`: the leading
    /// separator only when at least one include matches.
    pub fn write_includes(&self, position: &str, chain: Option<&str>, out: &mut String) {
        let (pad, pre) = match position {
            "table-prepend" | "table-append" => ("\t", "\n"),
            "chain-prepend" | "chain-append" => ("\t\t", ""),
            _ => ("", "\n"),
        };
        let mut any = false;
        for inc in &self.state.includes {
            if inc.ty == "nftables"
                && inc.position == position
                && (chain.is_none() || inc.chain.as_deref() == chain)
            {
                if !any {
                    out.push_str(pre);
                    any = true;
                }
                out.push_str(pad);
                out.push_str("include \"");
                out.push_str(&inc.path);
                out.push_str("\"\n");
            }
        }
    }

    /// `parse_setfile(set, cb)`: entries from `loadfile`.
    pub fn parse_setfile(&self, set: &Ipset, cb: &mut dyn FnMut(&[String])) -> Option<usize> {
        let path = set.loadfile.as_deref()?;
        let data = match self.inputs.read_open(path) {
            Ok(data) => data,
            Err(error) => {
                self.raw_warn(&format!(
                    "Unable to load file '{}' for set '{}': {}\n",
                    path,
                    set.name,
                    crate::input::fs_error(&error)
                ));
                return None;
            }
        };
        let mut count = 0;
        for line in data.split_inclusive('\n') {
            let line = crate::val::trim(line);
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            match self.parse_ipsetentry(line, set) {
                Some(v) => {
                    cb(&v);
                    count += 1;
                }
                None => self.warn(&format!(
                    "Skipping invalid entry '{}' in file '{}' for set '{}'",
                    line, path, set.name
                )),
            }
        }
        Some(count)
    }

    pub fn print_setentries(&self, set: &Ipset, out: &mut String) {
        let mut first = true;
        let mut printer = |entry: &[String], out: &mut String| {
            if first {
                out.push_str("\t\telements = {\n");
                first = false;
            }
            out.push_str("\t\t\t");
            for (i, part) in entry.iter().enumerate() {
                if i > 0 {
                    out.push_str(" . ");
                }
                out.push_str(part);
            }
            out.push_str(",\n");
        };
        for e in &set.entries {
            printer(e, out);
        }
        if set.loadfile.is_some() {
            self.parse_setfile(set, &mut |e| printer(e, out));
        }
        if !first {
            out.push_str("\t\t}\n");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting() {
        assert_eq!(quote("br-lan", false), "\"br-lan\"");
        assert_eq!(quote("10.0.0.0/24", false), "10.0.0.0/24");
        assert_eq!(quote("ff", false), "ff");
        assert_eq!(quote("1 . 2", false), "1 . 2");
        assert_eq!(quote("a\"b", true), "\"a'b\"");
        assert_eq!(set(&["a".into(), "a".into()], false), "a");
        assert_eq!(set(&["lan".into(), "lan".into()], false), "\"lan\"");
        assert_eq!(set(&["a".into(), "b".into()], false), "{ a, b }");
        assert_eq!(
            set(&["lan".into(), "wan".into()], false),
            "{ \"lan\", \"wan\" }"
        );
        assert_eq!(set(&["eth0".into()], true), "{ \"eth0\" }");
        assert_eq!(set(&[], true), "{  }");
        let a = Addr {
            family: 4,
            addr: "10.0.0.5".into(),
            mask: Some("255.255.255.0".into()),
            bits: Some(24),
            addr2: None,
            range: false,
            invert: false,
        };
        assert_eq!(cidr(&a), "10.0.0.0/24");
        let a = Addr {
            family: 4,
            addr: "10.0.0.0".into(),
            mask: Some("255.0.255.0".into()),
            bits: Some(-1),
            addr2: None,
            range: false,
            invert: false,
        };
        assert_eq!(cidr(&a), "10.0.0.0/255.0.255.0");
        assert_eq!(nfproto(0, true), "IPv4/IPv6");
        assert_eq!(hex(4294967290), "0xfffffffa");
    }
}
