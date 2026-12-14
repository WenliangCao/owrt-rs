//! OpenWrt firmware trailer operations. Metadata and certificates stay opaque;
//! the caller, not this container reader, authenticates bytes and checks policy.
#![forbid(unsafe_code)]
#![no_std]

mod crc;
mod format;
mod image;
#[cfg(test)]
mod tests;

use crate::format::Kind;
use core::ffi::CStr;
use rustix::fd::BorrowedFd;

/// Startup inputs. A missing descriptor was closed at entry; never use a later open.
#[derive(Clone, Copy, Debug)]
pub struct Environment<'a> {
    pub input: Option<BorrowedFd<'a>>,
    pub output: Option<BorrowedFd<'a>>,
    pub error: Option<BorrowedFd<'a>>,
    /// Whether option processing ends at the first non-option operand.
    pub stop_at_operand: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Error {
    Usage,
    Option(u8),
    Argument(u8),
    Mixed,
    Repeated,
    Both,
    Firmware,
    Payload,
    StdinTruncate,
    Header,
    Data,
    Missing,
    NoSignature,
    Crc,
    Size,
    Input,
    Output,
    Alias,
    Changed,
    Mutation,
    Rollback,
}

impl Error {
    fn message(&self) -> &'static [u8] {
        match self {
            Self::Mixed => b"Error: mixing appending and extracting data is not supported\n",
            Self::Repeated => {
                b"Error: the same append/extract option cannot be used multiple times\n"
            }
            Self::Both => b"Cannot append/extract metadata and signature in one run\n",
            Self::Firmware => b"Failed to open firmware file\n",
            Self::StdinTruncate => b"Cannot truncate file when reading from stdin\n",
            Self::Header => b"unable to extract trailer header\n",
            Self::Data => b"unable to extract trailer data\n",
            Self::Missing => b"Data not found\n",
            Self::Crc => b"CRC error\n",
            Self::Size => b"Size error\n",
            Self::Input => b"Read error\n",
            Self::Output => b"Write error\n",
            Self::Alias => b"Conflicting input and output files\n",
            Self::Changed => b"Firmware file busy or changed\n",
            Self::Mutation => b"Firmware update failed\n",
            Self::Rollback => b"Firmware rollback failed; discard this working copy\n",
            Self::Usage
            | Self::Argument(_)
            | Self::Option(_)
            | Self::Payload
            | Self::NoSignature => b"",
        }
    }
}

fn report(error: Error, program: &CStr, quiet: bool, streams: Environment<'_>) {
    let Some(fd) = streams.error else { return };
    let print = |text: &[u8]| {
        let _ = image::write_all(fd, text);
    };
    if let Error::Argument(ch) | Error::Option(ch) = error {
        print(program.to_bytes());
        if cfg!(target_env = "musl") {
            if matches!(error, Error::Argument(_)) {
                print(b": option requires an argument: ");
            } else {
                print(b": unrecognized option: ");
            }
            print(&[ch, b'\n']);
        } else {
            if matches!(error, Error::Argument(_)) {
                print(b": option requires an argument -- '");
            } else {
                print(b": invalid option -- '");
            }
            print(&[ch, b'\'', b'\n']);
        }
    }
    if matches!(error, Error::Usage | Error::Argument(_) | Error::Option(_)) {
        print(b"Usage: ");
        print(program.to_bytes());
        print(
            b" <options> <firmware>\n\nOptions:\n\
  \x20 -S <file>:\t\tAppend signature file to firmware image\n\
  \x20 -I <file>:\t\tAppend metadata file to firmware image\n\
  \x20 -s <file>:\t\tExtract signature file from firmware image\n\
  \x20 -i <file>:\t\tExtract metadata file from firmware image\n\
  \x20 -t:\t\t\tRemove extracted chunks from firmare image (using -s, -i)\n\
  \x20 -T:\t\t\tOutput firmware image without extracted chunks to stdout (using -s, -i)\n\
  \x20 -q:\t\t\tQuiet (suppress error messages)\n\n",
        );
    } else if !quiet {
        print(error.message());
    }
}

enum Operation<'a> {
    Append(&'a CStr),
    Extract {
        output: &'a CStr,
        truncate: bool,
        stream: bool,
    },
}

struct Request<'a> {
    firmware: &'a CStr,
    kind: Kind,
    operation: Operation<'a>,
}

fn parse<'a>(
    mut args: impl Iterator<Item = &'a CStr>,
    quiet: &mut bool,
    stop_at_operand: bool,
) -> Result<Request<'a>, Error> {
    let mut firmware = None;
    let mut selected = None;
    let mut both = false;
    let mut truncate = false;
    let mut stream = false;
    while let Some(arg) = args.next() {
        let bytes = arg.to_bytes();
        if bytes == b"--" {
            firmware = firmware.or_else(|| args.next());
            break;
        }
        if !bytes.starts_with(b"-") || bytes == b"-" {
            firmware.get_or_insert(arg);
            if stop_at_operand {
                break;
            }
            continue;
        }
        for (i, &ch) in bytes.iter().enumerate().skip(1) {
            match ch {
                b'q' => *quiet = true,
                b't' => truncate = true,
                b'T' => stream = true,
                b'i' | b'I' | b's' | b'S' => {
                    let file = if i + 1 == bytes.len() {
                        args.next().ok_or(Error::Argument(ch))?
                    } else {
                        CStr::from_bytes_with_nul(&arg.to_bytes_with_nul()[i + 1..])
                            .map_err(|_| Error::Argument(ch))?
                    };
                    let kind = if ch.eq_ignore_ascii_case(&b'i') {
                        Kind::Metadata
                    } else {
                        Kind::Signature
                    };
                    let append = ch.is_ascii_uppercase();
                    if let Some((current, writing, _)) = selected {
                        if append != writing {
                            return Err(Error::Mixed);
                        }
                        if kind == current || both {
                            return Err(Error::Repeated);
                        }
                        // Unlike repeated options, this error is reported
                        // after all flags, including any later -q.
                        both = true;
                    } else {
                        selected = Some((kind, append, file));
                    }
                    break;
                }
                _ => return Err(Error::Option(ch)),
            }
        }
    }
    let firmware = firmware.ok_or(Error::Usage)?;
    let (kind, append, file) = selected.ok_or(Error::Usage)?;
    if both {
        return Err(Error::Both);
    }
    let operation = if append {
        Operation::Append(file)
    } else {
        Operation::Extract {
            output: file,
            truncate,
            stream,
        }
    };
    Ok(Request {
        firmware,
        kind,
        operation,
    })
}

/// Run one CLI invocation including argv[0]. Returns 0 on success, 1 on error.
/// A failed -T may already have emitted a prefix; check status before using it.
pub fn command<'a>(mut args: impl Iterator<Item = &'a CStr>, mut streams: Environment<'_>) -> i32 {
    let program = args.next().unwrap_or(c"fwtool");
    let mut quiet = false;
    match parse(args, &mut quiet, streams.stop_at_operand)
        .and_then(|request| image::run(request, &mut streams))
    {
        Ok(()) => 0,
        Err(error) => {
            report(error, program, quiet, streams);
            1
        }
    }
}
