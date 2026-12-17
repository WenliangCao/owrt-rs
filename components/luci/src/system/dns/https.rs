//! DNS type 65 in LuCI: textual parameters in the modal, wire-format
//! hex in UCI. An unrepresentable record is not an empty editable one.
use owrt_ubus::base64;
use std::collections::{BTreeMap, BTreeSet};
use std::net::{Ipv4Addr, Ipv6Addr};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Binding {
    pub priority: u16,
    pub target: String,
    pub params: Vec<String>,
}

const KEYS: [&str; 7] = [
    "mandatory",
    "alpn",
    "no-default-alpn",
    "port",
    "ipv4hint",
    "ech",
    "ipv6hint",
];

fn key(raw: &str) -> Option<u16> {
    let s = raw.trim().to_ascii_lowercase();
    if let Some(i) = KEYS.iter().position(|&k| k == s) {
        return Some(i as u16);
    }
    let digits = s.strip_prefix("key")?;
    if digits.len() > 5 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn label(k: u16) -> String {
    KEYS.get(usize::from(k))
        .map_or_else(|| format!("key{k}"), |s| (*s).to_owned())
}

fn plain(s: &str) -> &str {
    let s = s.trim();
    s.strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(s)
}

fn bounded_text(s: &str, max: usize) -> Option<&[u8]> {
    (!s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_graphic()))
        .then_some(s.as_bytes())
}

fn encoded(k: u16, s: &str) -> Option<Vec<u8>> {
    if s.is_empty() != (k == 2) {
        return None;
    }
    let mut data = Vec::new();
    match k {
        0 => {
            let needed = s.split(',').map(key).collect::<Option<BTreeSet<_>>>()?;
            if needed.contains(&0) {
                return None;
            }
            for id in needed {
                data.extend(id.to_be_bytes())
            }
        }
        1 => {
            for value in s.split(',') {
                let alpn = bounded_text(value, 255)?;
                data.push(alpn.len() as u8);
                data.extend(alpn);
            }
        }
        2 => {}
        3 => {
            if !s.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            data.extend(s.parse::<u16>().ok()?.to_be_bytes());
        }
        4 => {
            for item in s.split(',') {
                data.extend(item.trim().parse::<Ipv4Addr>().ok()?.octets());
            }
        }
        5 => {
            let mut raw = s.as_bytes().to_vec();
            if !s.contains('=') {
                raw.resize(raw.len().next_multiple_of(4), b'=');
            }
            data = base64::decode(&raw)?;
        }
        6 => {
            for item in s.split(',') {
                data.extend(item.trim().parse::<Ipv6Addr>().ok()?.octets());
            }
        }
        _ => data.extend(bounded_text(s, u16::MAX as usize)?),
    }
    Some(data)
}

fn ipv6_string(value: Ipv6Addr) -> String {
    // Match the form's shortest-hextet spelling, including mapped v4.
    if value.to_ipv4_mapped().is_some() {
        let words = value.segments();
        format!("::ffff:{:x}:{:x}", words[6], words[7])
    } else {
        value.to_string()
    }
}

fn fixed<const N: usize>(bytes: &mut &[u8]) -> Option<[u8; N]> {
    bytes.split_off(..N)?.try_into().ok()
}

fn read_u16(bytes: &mut &[u8]) -> Option<u16> {
    Some(u16::from_be_bytes(fixed(bytes)?))
}

fn read_text<'a>(bytes: &mut &'a [u8]) -> Option<&'a str> {
    let len = usize::from(*bytes.split_off_first()?);
    std::str::from_utf8(bytes.split_off(..len)?).ok()
}

fn decoded(k: u16, mut data: &[u8]) -> Option<String> {
    let mut parts = Vec::new();
    match k {
        0 => {
            while !data.is_empty() {
                parts.push(label(read_u16(&mut data)?));
            }
        }
        1 => {
            while !data.is_empty() {
                parts.push(read_text(&mut data)?.to_owned());
            }
        }
        2 if data.is_empty() => return Some(String::new()),
        2 => return None,
        3 => return Some(u16::from_be_bytes(data.try_into().ok()?).to_string()),
        4 => {
            while !data.is_empty() {
                parts.push(Ipv4Addr::from(fixed::<4>(&mut data)?).to_string());
            }
        }
        5 => return Some(base64::encode(data)),
        6 => {
            while !data.is_empty() {
                parts.push(ipv6_string(Ipv6Addr::from(fixed::<16>(&mut data)?)));
            }
        }
        _ => return Some(std::str::from_utf8(data).ok()?.to_owned()),
    }
    Some(parts.join(","))
}

pub(super) fn unhex(raw: &str) -> Option<Vec<u8>> {
    let mut digits = raw
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b':');
    let mut out = Vec::new();
    let digit = |b: u8| char::from(b).to_digit(16).map(|d| d as u8);
    while let Some(hi) = digits.next() {
        if out.len() == u16::MAX as usize {
            return None;
        }
        out.push((digit(hi)? << 4) | digit(digits.next()?)?);
    }
    Some(out)
}

impl Binding {
    fn bytes(&self) -> Option<Vec<u8>> {
        let mut wire = self.priority.to_be_bytes().to_vec();
        let target = self.target.strip_suffix('.').unwrap_or(&self.target);
        if target.is_empty() && self.priority == 0 {
            return None;
        }
        if !target.is_empty() {
            for name in target.split('.') {
                let bytes = bounded_text(name, 63)?;
                wire.push(bytes.len() as u8);
                wire.extend(bytes);
            }
        }
        wire.push(0);
        if wire.len() > 2 + 255 {
            return None;
        }
        if self.priority == 0 {
            return Some(wire);
        }

        let mut params = BTreeMap::new();
        for line in self
            .params
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            let (name, raw) = line.split_once('=').unwrap_or((line, ""));
            let id = key(plain(name))?;
            if params.insert(id, encoded(id, plain(raw))?).is_some() {
                return None;
            }
        }
        if params.contains_key(&2) && !params.contains_key(&1) {
            return None;
        }
        if let Some(keys) = params.get(&0) {
            let mut ids = keys.as_slice();
            while !ids.is_empty() {
                if !params.contains_key(&read_u16(&mut ids)?) {
                    return None;
                }
            }
        }
        for (k, data) in params {
            wire.extend(k.to_be_bytes());
            wire.extend(u16::try_from(data.len()).ok()?.to_be_bytes());
            wire.extend(data);
            if wire.len() > u16::MAX as usize {
                return None;
            }
        }
        Some(wire)
    }

    pub fn to_hex(&self) -> Option<String> {
        Some(crate::staging::hex(&self.bytes()?))
    }

    pub fn from_hex(hex: &str) -> Option<Self> {
        let data = unhex(hex)?;
        let mut bytes = data.as_slice();
        let priority = read_u16(&mut bytes)?;
        let mut target = String::new();
        loop {
            let name = read_text(&mut bytes)?;
            if name.is_empty() {
                break;
            }
            target.push_str(name);
            target.push('.');
        }
        if target.is_empty() {
            target.push('.')
        }
        let mut params = Vec::new();
        while !bytes.is_empty() {
            let id = read_u16(&mut bytes)?;
            let n = usize::from(read_u16(&mut bytes)?);
            let value = decoded(id, bytes.split_off(..n)?)?;
            let mut key = label(id);
            if id != 2 {
                key.push('=');
                key.push_str(&value)
            }
            params.push(key);
        }
        let record = Self {
            priority,
            target,
            params,
        };
        // Do not turn malformed lengths, unsupported text or duplicate
        // parameters into an apparently editable partial record.
        (record.bytes()? == data).then_some(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    // The digest is from executing both installed dnsrecordhandlers.js
    // modules in Chromium. It includes the encoded bytes AND decoded form.
    #[test]
    fn installed_type_65_oracle() {
        let mut hash = Sha256::new();
        for i in 0..4096_u16 {
            let target = if i % 7 == 6 {
                ".".to_owned()
            } else {
                format!("svc{i}.example.test{}", if i & 1 != 0 { "." } else { "" })
            };
            let priority = if i % 31 == 0 && target != "." {
                0
            } else {
                i + 1
            };
            let mut params = Vec::new();
            if i & 1 != 0 {
                params.push(format!("ipv4hint=192.0.2.{},198.51.100.2", i % 256))
            }
            if i & 2 != 0 {
                params.push("mandatory=port,alpn".to_owned())
            }
            if i & 4 != 0 {
                params.push(format!("ipv6hint=2001:db8::{:x},::ffff:192.0.2.1", i % 256))
            }
            if i & 8 != 0 {
                params.push("ech=AQIDBA==".to_owned())
            }
            if i & 16 != 0 {
                params.push("no-default-alpn".to_owned())
            }
            if i & 32 != 0 {
                params.push(format!("key65401=opaque{i}"))
            }
            params.push(format!("port={}", i + 1000));
            params.push("alpn=h2,h3".to_owned());
            let wire = Binding {
                priority,
                target,
                params,
            }
            .to_hex()
            .unwrap();
            let decoded = Binding::from_hex(&wire).unwrap();
            hash.update(format!("{wire}|{}|{}", decoded.priority, decoded.target));
            for part in decoded.params {
                hash.update(format!("|{part}"))
            }
            hash.update(b"\n");
        }
        assert_eq!(
            crate::staging::hex(&hash.finalize()),
            "2647206c001068f0ed5f77ad68f6d10d12a5b29a37a1662cf063ed2b13630073"
        );
    }

    #[test]
    fn do_not_silently_discard_unrepresentable_members() {
        let encode = |params: &str| {
            Binding {
                priority: 1,
                target: ".".to_owned(),
                params: params.lines().map(str::to_owned).collect(),
            }
            .to_hex()
        };
        let data = "00:01:00:00:01:00:03:02:68:32";
        assert_eq!(Binding::from_hex(data).unwrap().params, ["alpn=h2"]);
        assert_eq!(
            encode("alpn=\"h2\""),
            Some("00010000010003026832".to_owned())
        );
        for invalid in [
            "0",
            "ff",
            "0001",
            "0001036162",
            "0001000011",
            "000100000100030268",
            "00010000030003000201",
            "00010000020000",
            "0001-00",
        ] {
            assert!(Binding::from_hex(invalid).is_none(), "{invalid}");
        }
        for invalid in [
            "mandatory=port",
            "no-default-alpn",
            "unknown=123",
            "key65536=x",
            "port=-1",
            "port=65536",
            "port=80\nport=123",
            "alpn=h2\nkey1=h3",
            "ipv4hint=300.0.0.1",
            "ipv6hint=::fffff",
            "mandatory=mandatory",
            "key0=port\nport=42\nmandatory=port",
        ] {
            assert!(encode(invalid).is_none(), "{invalid}");
        }
    }
}
