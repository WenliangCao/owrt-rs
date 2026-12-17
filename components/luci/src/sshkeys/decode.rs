//! OpenSSH's textual wrapper and length-prefixed public fields. This is
//! a display/shape check, not cryptographic verification or authorization.
use owrt_ubus::base64;
use std::collections::BTreeSet;

pub(super) struct Key<'a> {
    pub algorithm: &'static str,
    pub size: Size<'a>,
    pub comment: &'a str,
    pub options: BTreeSet<&'a str>,
    pub encoded: &'a str,
}

pub(super) enum Size<'a> {
    Bits(usize),
    Nist(&'a str),
    Curve25519,
}

// Quoted values may contain spaces, commas and escaped quotes. Never
// reserialize them: the option list is a display projection only.
fn options<'a>(mut input: &'a str, names: &mut BTreeSet<&'a str>) -> Option<&'a str> {
    loop {
        let (name, rest) = input.split_at(input.find(['=', ' ', ','])?);
        if name.is_empty() || name.contains('"') {
            return None;
        }
        names.insert(name);
        input = rest;
        if let Some(value) = rest.strip_prefix('=') {
            input = if let Some(quoted) = value.strip_prefix('"') {
                let mut chars = quoted.chars();
                loop {
                    match chars.next()? {
                        '"' => break chars.as_str(),
                        '\\' => {
                            chars.next()?;
                        }
                        _ => {}
                    }
                }
            } else {
                let n = value.find([' ', ',', '"'])?;
                if n == 0 {
                    return None;
                }
                &value[n..]
            };
        }
        if let Some(next) = input.strip_prefix(',') {
            input = next;
        } else {
            return Some(input.strip_prefix(' ')?.trim_start_matches(' '));
        }
    }
}

fn word(input: &str) -> Option<(&str, &str)> {
    let (token, rest) = input.split_once(' ')?;
    Some((token, rest.trim_start_matches(' ')))
}

fn field<'a>(buf: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (prefix, tail) = buf.split_first_chunk::<4>()?;
    let n = u32::from_be_bytes(*prefix) as usize;
    let (value, rest) = tail.split_at_checked(n)?;
    *buf = rest;
    (!value.is_empty()).then_some(value)
}

pub(super) fn decode(line: &str) -> Option<Key<'_>> {
    if line.contains(['\0', '\r', '\n']) || line.starts_with('#') {
        return None;
    }
    let mut names = BTreeSet::new();
    let (head, tail) = word(line)?;
    let (kind, body) = if matches!(
        head,
        "ssh-rsa"
            | "ssh-dss"
            | "ssh-ed25519"
            | "sk-ssh-ed25519@openssh.com"
            | "sk-ecdsa-sha2-nistp256@openssh.com"
    ) || head.starts_with("ecdsa-sha2-nistp")
    {
        (head, tail)
    } else {
        word(options(line, &mut names)?)?
    };
    let (encoded, comment) = body.split_once(' ').unwrap_or((body, ""));
    if !encoded.is_ascii() || encoded.bytes().any(|b| b.is_ascii_whitespace()) {
        return None;
    }
    let decoded = match encoded.len() % 4 {
        0 => base64::decode(encoded.as_bytes())?,
        2 | 3 if !encoded.ends_with('=') => {
            let mut padded = encoded.as_bytes().to_vec();
            padded.resize(encoded.len().next_multiple_of(4), b'=');
            base64::decode(&padded)?
        }
        _ => return None,
    };
    let mut wire = decoded.as_slice();
    if field(&mut wire)? != kind.as_bytes() {
        return None;
    }
    let first = field(&mut wire)?;
    let (algorithm, size) = match kind {
        "ssh-ed25519" if first.len() == 32 => ("EdDSA", Size::Curve25519),
        "sk-ssh-ed25519@openssh.com" if first.len() == 32 => {
            field(&mut wire)?;
            ("EdDSA-SK", Size::Curve25519)
        }
        "ssh-dss" => {
            for _ in 0..3 {
                field(&mut wire)?;
            }
            ("DSA", Size::Bits((first.len() & !1) * 8))
        }
        "ssh-rsa" => ("RSA", Size::Bits((field(&mut wire)?.len() & !1) * 8)),
        "sk-ecdsa-sha2-nistp256@openssh.com" if first == b"nistp256" => {
            field(&mut wire)?;
            field(&mut wire)?;
            ("ECDSA-SK", Size::Nist("256"))
        }
        _ => {
            let curve = kind.strip_prefix("ecdsa-sha2-")?;
            let bits = curve.strip_prefix("nistp")?;
            if bits.is_empty()
                || !bits.bytes().all(|c| c.is_ascii_digit())
                || first != curve.as_bytes()
            {
                return None;
            }
            field(&mut wire)?;
            ("ECDSA", Size::Nist(bits))
        }
    };
    wire.is_empty().then_some(Key {
        algorithm,
        size,
        comment: comment.trim(),
        options: names,
        encoded,
    })
}
