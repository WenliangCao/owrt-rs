//! Validate full pairs before writing anything. This is textual normalization,
//! not policy for individual DHCP client identifiers or DUID types.
use std::io::{self, Write};

pub const ACTION: &str = "--normalize-dhcp-hex";

fn blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

pub(super) fn normalize(input: &[u8]) -> Option<Vec<u8>> {
    let start = input.iter().position(|byte| !blank(*byte))?;
    let end = input.iter().rposition(|byte| !blank(*byte))? + 1;
    let mut remaining = &input[start..end];
    let mut out = Vec::with_capacity(remaining.len());
    loop {
        let [first, second, tail @ ..] = remaining else {
            return None;
        };
        if !(first.is_ascii_hexdigit() && second.is_ascii_hexdigit()) {
            return None;
        }
        out.extend([first.to_ascii_lowercase(), second.to_ascii_lowercase()]);
        remaining = match tail {
            [] => return Some(out),
            [b':' | b'-', tail @ ..] => tail,
            [byte, ..] if blank(*byte) => {
                let next = tail.iter().position(|byte| !blank(*byte))?;
                &tail[next..]
            }
            _ => tail,
        };
    }
}

pub fn run(input: &[u8], mut stdout: impl Write) -> io::Result<u8> {
    if let Some(output) = normalize(input) {
        stdout.write_all(&output)?;
        stdout.flush()?;
    }
    // A regex miss in the old sed pipeline was not an I/O/CLI error.
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_original_status_and_bytes_without_newline() {
        let cases: &[(&[u8], &[u8])] = &[
            (b"", b""),
            (b"AA", b"aa"),
            (b"AaBbCcDd", b"aabbccdd"),
            (b"AB:cd-01", b"abcd01"),
            (b" AB cd 01 ", b"abcd01"),
            (b"\tAB\tcd\n01\r", b"abcd01"),
            (b"A BC", b""),
            (b"Aa::bb", b""),
            (b"Aa- bb", b""),
            (b"Aa :bb", b""),
            (b"aa:", b""),
            (b":aa", b""),
            (b"aa b", b""),
            (b"-n", b""),
            (b"\\nAA", b""),
            (b"aa\\tbb", b""),
            (b"\x0bAA\x0cbb", b"aabb"),
            (b"G0", b""),
            (b"\xff", b""),
            (&[b'0'; 80], &[b'0'; 80]),
        ];
        for (input, expected) in cases {
            let mut out = Vec::new();
            assert_eq!(run(input, &mut out).unwrap(), 0);
            assert_eq!(out.as_slice(), *expected);
        }
    }

    #[test]
    fn every_pair_and_separator_round_trips() {
        for byte in 0..=u8::MAX {
            let expected = format!("{byte:02x}ff");
            for separator in ["", ":", "-", " ", "\t\n"] {
                let text = format!("\t{byte:02X}{separator}FF \r");
                assert_eq!(normalize(text.as_bytes()).unwrap(), expected.as_bytes());
            }
        }
    }
}
