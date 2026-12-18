//! DHCPv4 client identifier and DHCPv6 PD hint share this exact byte ABI.
use std::io::{self, Write};

pub const ACTION: &str = "--dhcp-iaid";

pub(super) fn hex(input: &[u8]) -> [u8; 8] {
    let digest = owrt_ubus::digest::md5(input);
    let mut result = [0; 8];
    let alphabet = b"0123456789abcdef";
    let (pairs, _) = result.as_chunks_mut::<2>();
    for (pair, byte) in pairs.iter_mut().zip(digest) {
        pair.copy_from_slice(&[
            alphabet[usize::from(byte >> 4)],
            alphabet[usize::from(byte & 15)],
        ]);
    }
    result
}

pub fn run(input: &[u8], mut stdout: impl Write) -> io::Result<u8> {
    stdout.write_all(&hex(input))?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_and_v041_byte_vectors() {
        let cases = [
            (b"".as_slice(), b"d41d8cd9"),
            (b"wan", b"bc6680c1"),
            (b"eth0", b"a1a5b3d2"),
            (b"eth0.35", b"0c93fa56"),
            (b"br-lan", b"eb351e8c"),
            (b"two words", b"573eb82c"),
            (b"-lead", b"7f113dd8"),
            ("λ".as_bytes(), b"6af8e2f0"),
            (b"x\ny", b"16151ff1"),
            (b"\xff", b"00594fd4"),
            (&[b'0'; 80], b"ec817c0c"),
        ];
        for (input, expected) in cases {
            let mut out = Vec::new();
            assert_eq!(run(input, &mut out).unwrap(), 0);
            assert_eq!(out.as_slice(), [expected.as_slice(), b"\n"].concat());
        }
    }

    #[test]
    fn reports_output_failure() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        assert_eq!(
            run(b"wan", Broken).unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }
}
