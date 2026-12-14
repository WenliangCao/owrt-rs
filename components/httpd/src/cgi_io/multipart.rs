//! Streaming multipart framing for the four LuCI part names. Body storage
//! is independent of file size, including a file with no line endings.

use std::io::{self, BufRead, Read};

// RFC 2046 §5.1.1. The delimiter is CRLF, two dashes and the boundary.
// With no CR inside the boundary, a failed prefix can be emitted in full
// and matching resumes at the first unconsumed byte (no backtracking).
const MAX_BOUNDARY: usize = 70;
const MAX_HEADERS: usize = 16 * 1024; // same budget as C3 request headers

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Session,
    Filename,
    Mode,
    Data,
    Unknown,
}

pub(super) struct Parts<'a, R> {
    input: &'a mut R,
    marker: Vec<u8>,
    line: Vec<u8>,
    done: bool,
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn boundary(content_type: &str) -> Option<&[u8]> {
    if content_type.contains(['\r', '\n']) {
        return None;
    }
    let mut params = content_type.split(';');
    if !params
        .next()?
        .trim()
        .eq_ignore_ascii_case("multipart/form-data")
    {
        return None;
    }
    let mut token = None;
    for param in params {
        let (key, value) = param.split_once('=')?;
        if !key.trim().eq_ignore_ascii_case("boundary") {
            continue;
        }
        let value = value.trim();
        let value = if let Some(quoted) = value.strip_prefix('"') {
            quoted.strip_suffix('"')?
        } else {
            value
        };
        let b = value.as_bytes();
        if token.is_some()
            || !(1..=MAX_BOUNDARY).contains(&b.len())
            || b.ends_with(b" ")
            || !b
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || b"'()+_,-./:=? ".contains(c))
        {
            return None;
        }
        token = Some(b);
    }
    token
}

fn trim(mut slice: &[u8]) -> &[u8] {
    while matches!(slice.first(), Some(b' ' | b'\t')) {
        slice = &slice[1..];
    }
    slice
}

fn disposition(value: &[u8]) -> Part {
    let mut items = value.split(|&b| b == b';');
    if !items
        .next()
        .is_some_and(|v| trim(v).eq_ignore_ascii_case(b"form-data"))
    {
        return Part::Unknown;
    }
    // Like header_value(), select the first name parameter and ignore
    // the browser's filename (never a server-side destination).
    let Some(name) = items.next().map(trim) else {
        return Part::Unknown;
    };
    if !name
        .get(..6)
        .is_some_and(|v| v.eq_ignore_ascii_case(b"name=\""))
    {
        return Part::Unknown;
    }
    match name[6..].strip_suffix(b"\"") {
        Some(b"sessionid") => Part::Session,
        Some(b"filename") => Part::Filename,
        Some(b"filemode") => Part::Mode,
        Some(b"filedata") => Part::Data,
        _ => Part::Unknown,
    }
}

impl<'a, R: BufRead> Parts<'a, R> {
    pub(super) fn start(input: &'a mut R, content_type: &str) -> io::Result<Self> {
        let boundary = boundary(content_type).ok_or_else(invalid)?;
        let marker = [b"\r\n--".as_slice(), boundary].concat();
        let mut line = Vec::with_capacity(128);
        input
            .by_ref()
            .take((marker.len() + 1) as u64)
            .read_until(b'\n', &mut line)?;
        if !line.ends_with(b"\r\n") || line[..line.len() - 2] != marker[2..] {
            return Err(invalid());
        }
        Ok(Self {
            input,
            marker,
            line,
            done: false,
        })
    }

    pub(super) fn header(&mut self) -> io::Result<Option<Part>> {
        if self.done {
            return Ok(None);
        }
        let mut part = None;
        let mut budget = self.input.by_ref().take(MAX_HEADERS as u64);
        loop {
            self.line.clear();
            budget.read_until(b'\n', &mut self.line)?;
            let line = self.line.strip_suffix(b"\r\n").ok_or_else(invalid)?;
            if line.is_empty() {
                return Ok(Some(part.unwrap_or(Part::Unknown)));
            }
            let colon = line.iter().position(|&b| b == b':').ok_or_else(invalid)?;
            if line[..colon].eq_ignore_ascii_case(b"content-disposition") {
                if part.is_some() {
                    return Err(invalid());
                }
                part = Some(disposition(&line[colon + 1..]));
            }
        }
    }

    /// Deliver only bytes that cannot belong to a boundary. A candidate at
    /// the end of a read is represented by its match length, not a growing
    /// line or a second full body buffer.
    pub(super) fn body(
        &mut self,
        mut write: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        'scan: loop {
            let buf = self.input.fill_buf()?;
            if buf.is_empty() {
                return Err(invalid());
            }
            let end = buf
                .iter()
                .enumerate()
                .find_map(|(i, &b)| {
                    if b != b'\r' {
                        return None;
                    }
                    let n = (buf.len() - i).min(self.marker.len());
                    (buf[i..i + n] == self.marker[..n]).then_some(i)
                })
                .unwrap_or(buf.len());
            let possible = end != buf.len();
            if end != 0 {
                write(&buf[..end])?;
                self.input.consume(end);
            }
            if !possible {
                continue;
            }

            // Only a possible delimiter takes the bytewise path. Leave any
            // mismatch (including the CR of a real delimiter) unconsumed.
            for (matched, &expected) in self.marker.iter().enumerate() {
                if self.input.fill_buf()?.first() != Some(&expected) {
                    write(&self.marker[..matched])?;
                    continue 'scan;
                }
                self.input.consume(1);
            }
            let first = *self.input.fill_buf()?.first().ok_or_else(invalid)?;
            self.input.consume(1);
            let second = self.input.fill_buf()?.first().copied();
            match (first, second) {
                (b'-', Some(b'-')) => {
                    self.input.consume(1);
                    match self.input.fill_buf()?.first() {
                        None => {}
                        Some(b'\r') => {
                            self.input.consume(1);
                            if self.input.fill_buf()?.first() != Some(&b'\n') {
                                write(&self.marker)?;
                                write(b"--\r")?;
                                continue;
                            }
                            self.input.consume(1);
                        }
                        Some(_) => {
                            write(&self.marker)?;
                            write(b"--")?;
                            continue;
                        }
                    }
                    self.done = true;
                    return Ok(());
                }
                (b'\r', Some(b'\n')) => {}
                _ => {
                    write(&self.marker)?;
                    write(&[first])?;
                    continue;
                }
            }
            self.input.consume(1);
            return Ok(());
        }
    }
}
