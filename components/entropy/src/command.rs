//! The getrandom utility emits only bytes returned by blocking getrandom(2).
use super::{KernelOutput, Secret, fill, kernel_random, send};
use owrt_platform::unix::error_text;
use rustix::io::{Errno, Result};
use std::io::{self, Write};

fn count(raw: &[u8]) -> Option<usize> {
    // musl atoi consumes a decimal prefix. Overflow is not a valid count.
    let mut digits = raw;
    while matches!(digits.first(), Some(b' ' | 9..=13)) {
        digits = &digits[1..];
    }
    let digits = digits.strip_prefix(b"+").unwrap_or(digits);
    let mut n = 0i32;
    for &d in digits.iter().take_while(|c| c.is_ascii_digit()) {
        n = n.checked_mul(10)?.checked_add(i32::from(d - b'0'))?;
    }
    (n > 0).then_some(n as usize)
}

#[derive(Debug, PartialEq)]
enum Failure {
    Get(Errno),
    Write(Errno),
}

fn stream(
    mut n: usize,
    mut read: impl FnMut(&mut [u8]) -> Result<usize>,
    mut write: impl FnMut(&[u8]) -> Result<usize>,
) -> std::result::Result<(), Failure> {
    let mut block = Secret::<KernelOutput, 256>::empty();
    while n > 0 {
        let len = n.min(block.bytes.len());
        let part = &mut block.bytes[..len];
        fill(part, &mut read).map_err(Failure::Get)?;
        send(part, &mut write).map_err(Failure::Write)?;
        n -= len;
    }
    Ok(())
}

pub(super) fn run<'a>(name: &[u8], mut args: impl Iterator<Item = &'a [u8]>) -> i32 {
    let err = &mut io::stderr();
    let (Some(amount), None) = (args.next(), args.next()) else {
        let _ = err.write_all(b"Usage: ");
        let _ = err.write_all(name);
        let _ = err.write_all(b" <nb>\n => return <nb> bytes from getrandom()\n");
        return 1;
    };
    let stdout = rustix::stdio::stdout();
    if rustix::termios::isatty(stdout) {
        let _ = writeln!(err, "Not outputting random to a tty");
        return 1;
    }
    let Some(n) = count(amount) else {
        let _ = writeln!(err, "Invalid <nb> param (must be > 0)");
        return 1;
    };
    let (operation, error) =
        match stream(n, kernel_random, |bytes| rustix::io::write(stdout, bytes)) {
            Ok(()) => return 0,
            Err(Failure::Get(e)) => ("getrandom", e),
            Err(Failure::Write(e)) => ("write", e),
        };
    let _ = writeln!(
        err,
        "{operation}() failed: {}",
        error_text(error.raw_os_error())
    );
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_prefix_and_limit() {
        for n in 1..=4096 {
            for sign in ["", "+", " \t\r\n\x0b\x0c+0"] {
                assert_eq!(count(format!("{sign}{n}junk").as_bytes()), Some(n));
            }
        }
        for bad in [
            "",
            "0",
            "++2",
            "--2",
            " -1",
            "x1",
            "2147483648",
            "4294967297",
        ] {
            assert_eq!(count(bad.as_bytes()), None);
        }
        assert_eq!(count(b"2147483647"), Some(2147483647));
    }

    #[test]
    fn partial_interrupted_reads_and_writes_neither_duplicate_nor_skip() {
        for n in [1, 2, 255, 256, 257, 511, 512, 513, 65536] {
            for step in [1, 3, 37, 256] {
                let (mut reads, mut writes) = (0, 0);
                let (mut generated, mut emitted) = (0usize, 0usize);
                stream(
                    n,
                    |dst| {
                        reads += 1;
                        if reads % 3 == 1 {
                            return Err(Errno::INTR);
                        }
                        assert!(dst.len() <= 256);
                        let k = step.min(dst.len());
                        for b in &mut dst[..k] {
                            *b = generated as u8;
                            generated += 1;
                        }
                        Ok(k)
                    },
                    |src| {
                        writes += 1;
                        if writes % 5 == 1 {
                            return Err(Errno::INTR);
                        }
                        let k = (step + 1).min(src.len());
                        for &b in &src[..k] {
                            assert!(b == emitted as u8);
                            emitted += 1;
                        }
                        Ok(k)
                    },
                )
                .unwrap();
                assert_eq!((generated, emitted), (n, n));
            }
        }
    }

    #[test]
    fn errors_and_no_progress_do_not_publish_incomplete_blocks() {
        for result in [Ok(0), Ok(257), Err(Errno::AGAIN), Err(Errno::NOSYS)] {
            let mut first = true;
            let mut emitted = 0;
            let cause = result.err().unwrap_or(Errno::IO);
            let got = stream(
                512,
                |dst| {
                    if std::mem::take(&mut first) {
                        Ok(dst.len())
                    } else {
                        result
                    }
                },
                |src| {
                    emitted += src.len();
                    Ok(src.len())
                },
            );
            assert_eq!(got, Err(Failure::Get(cause)));
            assert_eq!(emitted, 256);
            assert_eq!(
                stream(256, |d| Ok(d.len()), |_| result),
                Err(Failure::Write(cause))
            );
        }
    }
}
