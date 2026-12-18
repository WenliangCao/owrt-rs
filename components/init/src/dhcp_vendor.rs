//! Encode the configured vendor class and detect an explicit Option 60
//! argument, without shell glob matching across unrelated arguments.
#[cfg(test)]
use std::io::{self, Write};

pub(super) fn vendor_option(argument: &[u8]) -> bool {
    let delim = |byte: &u8| matches!(byte, b':' | b'=' | b' ' | b'\t');
    let argument = argument.trim_ascii_start();
    let Some(end) = argument.iter().position(delim) else {
        return false;
    };
    let name = &argument[..end];
    if name == b"vendor" {
        return true;
    }
    let (radix, digits) = match name {
        [b'0', b'x' | b'X', tail @ ..] => (16, tail),
        [b'0', _, ..] => (8, name),
        _ => (10, name),
    };
    std::str::from_utf8(digits)
        .ok()
        .and_then(|digits| u8::from_str_radix(digits, radix).ok())
        == Some(60)
}

#[cfg(test)]
fn has_override(options: &[u8]) -> bool {
    let mut args = options
        .split(|byte| matches!(byte, b' ' | b'\t' | b'\n'))
        .filter(|value| !value.is_empty());
    while let Some(flag) = args.next() {
        match flag {
            b"-x" if args.next().is_some_and(vendor_option) => return true,
            b"-O" => {
                let _ = args.next();
            }
            _ => {}
        }
    }
    false
}

pub(super) fn encode(vendor: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vendor.len().saturating_mul(2));
    let ascii = b"0123456789abcdef";
    for byte in vendor {
        out.extend([ascii[usize::from(byte >> 4)], ascii[usize::from(byte & 15)]]);
    }
    out
}

#[cfg(test)]
fn run(vendor: &[u8], options: &[u8], mut stdout: impl Write) -> io::Result<u8> {
    let omit_default = !vendor.is_empty() || has_override(options);
    stdout.write_all(if omit_default { b"1:" } else { b"0:" })?;
    stdout.write_all(&encode(vendor))?;
    stdout.flush()?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_dispatch_keeps_normal_forms_and_corrects_false_classification() {
        let cases: &[(&[u8], &[u8], &[u8])] = &[
            (b"", b"-O dns -O 42", b"0:"),
            (b"ACME", b"-O dns", b"1:41434d45"),
            (b"ACME  a", b"", b"1:41434d45202061"),
            ("λ".as_bytes(), b"", b"1:cebb"),
            (b"-n", b"", b"1:2d6e"),
            (b"-e", b"", b"1:2d65"),
            (b"--", b"", b"1:2d2d"),
            (b"", b"-x vendor:text", b"1:"),
            (b"", b"-x 60:abcd", b"1:"),
            (b"", b"-x 0x3c:abcd", b"1:"),
            (b"", b"-x 0X3C:abcd", b"1:"),
            (b"", b"-x 0x003c:abcd", b"1:"),
            (b"", b"-x 074:abcd", b"1:"),
            (b"", b"-x 60=abcd", b"1:"),
            (b"ACME", b"-x vendor:text", b"1:41434d45"),
            (b"", b"-x 0x3d:aa -x 126:3c:bb", b"0:"),
            (b"", b"-x 0x3d:abcd", b"0:"),
            (b"", b"-x 60:aa -x vendor:text", b"1:"),
            (b"", b"-O vendor -x 060:aa", b"0:"),
        ];
        for (vendor, options, expected) in cases {
            let mut out = Vec::new();
            assert_eq!(run(vendor, options, &mut out).unwrap(), 0);
            assert_eq!(out.as_slice(), *expected);
        }
    }
}
