//! Minimal JSON value with parser and compact serializer. The parser accepts
//! the json-c leniencies OpenWrt relies on (trailing commas, C/C++ comments);
//! output format matches libubox blobmsg_format_json: no whitespace.

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    /// json-c and blobmsg STRING carry bytes, including non-UTF-8 SSIDs and
    /// file contents. Keep those bytes until a text-only caller asks for text.
    Bytes(Vec<u8>),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            Json::Bytes(s) => std::str::from_utf8(s).ok(),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Json::Str(s) => Some(s.as_bytes()),
            Json::Bytes(s) => Some(s),
            _ => None,
        }
    }

    pub fn from_string_bytes(bytes: Vec<u8>) -> Self {
        match String::from_utf8(bytes) {
            Ok(s) => Json::Str(s),
            Err(e) => Json::Bytes(e.into_bytes()),
        }
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn to_compact(&self) -> String {
        // For text-only consumers. Wire/file consumers must use to_bytes().
        if !self.has_bytes() {
            let mut out = String::with_capacity(self.estimated_len());
            self.write_utf8(&mut out);
            return out;
        }
        String::from_utf8_lossy_owned(self.to_bytes())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.estimated_len());
        self.write(&mut out);
        out
    }

    fn has_bytes(&self) -> bool {
        match self {
            Json::Bytes(_) => true,
            Json::Array(items) => items.iter().any(Json::has_bytes),
            Json::Object(items) => items.iter().any(|(_, v)| v.has_bytes()),
            _ => false,
        }
    }

    fn estimated_len(&self) -> usize {
        match self {
            Json::Null => 4,
            Json::Bool(b) => {
                if *b {
                    4
                } else {
                    5
                }
            }
            Json::Int(_) => 12,
            Json::Float(_) => 24,
            Json::Str(s) => s.len() + 2,
            Json::Bytes(s) => s.len() + 2,
            Json::Array(items) => {
                2 + items.len().saturating_sub(1)
                    + items.iter().map(Json::estimated_len).sum::<usize>()
            }
            Json::Object(items) => {
                2 + items.len().saturating_sub(1)
                    + items
                        .iter()
                        .map(|(k, v)| k.len() + 3 + v.estimated_len())
                        .sum::<usize>()
            }
        }
    }

    /// Append compact wire JSON without allocating a separate output buffer.
    /// Byte strings and number formatting follow the same rules as to_bytes().
    pub fn append_to(&self, out: &mut Vec<u8>) {
        self.write(out);
    }

    fn write_utf8(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Int(i) => append_int_str(out, *i),
            Json::Float(f) => {
                let mut buf = Vec::with_capacity(32);
                append_double(&mut buf, *f);
                if let Ok(s) = std::str::from_utf8(&buf) {
                    out.push_str(s);
                }
            }
            Json::Str(s) => write_string_utf8(out, s),
            Json::Bytes(s) => {
                let mut buf = Vec::with_capacity(s.len() + 2);
                write_string(&mut buf, s);
                out.push_str(&String::from_utf8_lossy(&buf));
            }
            Json::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write_utf8(out);
                }
                out.push(']');
            }
            Json::Object(items) => {
                out.push('{');
                for (i, (k, v)) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_string_utf8(out, k);
                    out.push(':');
                    v.write_utf8(out);
                }
                out.push('}');
            }
        }
    }

    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Json::Null => out.extend_from_slice(b"null"),
            Json::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
            Json::Int(i) => append_int(out, *i),
            Json::Float(f) => append_double(out, *f),
            Json::Str(s) => write_string(out, s.as_bytes()),
            Json::Bytes(s) => write_string(out, s),
            Json::Array(items) => {
                out.push(b'[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    item.write(out);
                }
                out.push(b']');
            }
            Json::Object(items) => {
                out.push(b'{');
                for (i, (k, v)) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    write_string(out, k.as_bytes());
                    out.push(b':');
                    v.write(out);
                }
                out.push(b'}');
            }
        }
    }
}

#[inline]
fn format_int_stack(value: i64, bytes: &mut [u8; 20]) -> usize {
    const DIGITS: &[u8; 200] = b"00010203040506070809101112131415161718192021222324252627282930313233343536373839404142434445464748495051525354555657585960616263646566676869707172737475767778798081828384858687888990919293949596979899";
    let mut end = bytes.len();
    let mut magnitude = value.unsigned_abs();
    while magnitude >= 100 {
        let pair = (magnitude % 100) as usize * 2;
        end -= 2;
        bytes[end..end + 2].copy_from_slice(&DIGITS[pair..pair + 2]);
        magnitude /= 100;
    }
    if magnitude < 10 {
        end -= 1;
        bytes[end] = b'0' + magnitude as u8;
    } else {
        let pair = magnitude as usize * 2;
        end -= 2;
        bytes[end..end + 2].copy_from_slice(&DIGITS[pair..pair + 2]);
    }
    if value < 0 {
        end -= 1;
        bytes[end] = b'-';
    }
    end
}

// Two decimal digits per step; 20 bytes also hold the sign of i64::MIN.
// Keep formatting on the stack instead of allocating a String per field.
pub(crate) fn append_int(out: &mut Vec<u8>, value: i64) {
    let mut bytes = [0u8; 20];
    let end = format_int_stack(value, &mut bytes);
    out.extend_from_slice(&bytes[end..]);
}

#[inline]
fn append_int_str(out: &mut String, value: i64) {
    let mut bytes = [0u8; 20];
    let end = format_int_stack(value, &mut bytes);
    // ASCII digits and '-' are always valid UTF-8.
    out.push_str(std::str::from_utf8(&bytes[end..]).unwrap());
}

struct StackFmt {
    buf: [u8; 64],
    len: usize,
}

impl StackFmt {
    fn new() -> Self {
        Self {
            buf: [0u8; 64],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

impl std::fmt::Write for StackFmt {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let bytes = s.as_bytes();
        let end = self.len.checked_add(bytes.len()).ok_or(std::fmt::Error)?;
        if end > self.buf.len() {
            return Err(std::fmt::Error);
        }
        self.buf[self.len..end].copy_from_slice(bytes);
        self.len = end;
        Ok(())
    }
}

/// `printf("%.17g", d)` -- what libubox blobmsg_format_json emits for a DOUBLE
/// (blobmsg_json.c: `snprintf(buf, sizeof(buf), "%.17g", ...)`). Not the
/// shortest round-trip form: 0.1 prints as 0.10000000000000001.
pub(crate) fn append_double(out: &mut Vec<u8>, f: f64) {
    use std::fmt::Write as _;
    if !f.is_finite() {
        // glibc and musl print the sign bit, then inf/nan (invalid JSON, but
        // it is what the C library puts on the wire)
        if f.is_sign_negative() {
            out.push(b'-');
        }
        out.extend_from_slice(if f.is_nan() { b"nan" } else { b"inf" });
        return;
    }
    const PRECISION: i32 = 17;
    // %g: round to PRECISION significant digits, then pick %e or %f style
    // from the resulting decimal exponent X: %e when X < -4 or X >= P.
    let mut sci = StackFmt::new();
    let _ = write!(sci, "{:.*e}", (PRECISION - 1) as usize, f);
    let sci_str = sci.as_str();
    let (mantissa, exp) = sci_str.split_once('e').unwrap_or((sci_str, "0"));
    let x: i32 = exp.parse().unwrap_or(0);
    if !(-4..PRECISION).contains(&x) {
        out.extend_from_slice(trim_fraction(mantissa).as_bytes());
        out.push(b'e');
        out.push(if x < 0 { b'-' } else { b'+' });
        let abs_x = x.abs();
        if abs_x < 100 {
            out.push(b'0' + (abs_x / 10) as u8);
            out.push(b'0' + (abs_x % 10) as u8);
        } else {
            append_int(out, i64::from(abs_x));
        }
    } else {
        let mut fixed = StackFmt::new();
        let _ = write!(fixed, "{:.*}", (PRECISION - 1 - x) as usize, f);
        out.extend_from_slice(trim_fraction(fixed.as_str()).as_bytes());
    }
}

/// %g without the `#` flag: trailing zeros of the fraction go, and so does a
/// decimal point left with nothing after it.
fn trim_fraction(s: &str) -> &str {
    if !s.contains('.') {
        return s;
    }
    let s = s.trim_end_matches('0');
    s.strip_suffix('.').unwrap_or(s)
}

// Detect any control byte, quote or backslash in eight bytes. The subtraction
// tests may also flag a neighbouring byte after a borrow; only the any-bit
// result is used, then the entire flagged block is checked byte by byte.
fn string_needs_escape(word: u64) -> bool {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let below_space = word.wrapping_sub(LO * 0x20) & !word & HI;
    let quote = word ^ (LO * u64::from(b'"'));
    let slash = word ^ (LO * u64::from(b'\\'));
    let quote = quote.wrapping_sub(LO) & !quote & HI;
    let slash = slash.wrapping_sub(LO) & !slash & HI;
    (below_space | quote | slash) != 0
}

#[inline]
fn byte_needs_escape(c: u8) -> bool {
    c < 0x20 || c == b'"' || c == b'\\'
}

#[inline]
fn append_escaped_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    for &c in bytes {
        match c {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            8 => out.extend_from_slice(b"\\b"),
            c if c < 0x20 => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                out.extend_from_slice(&[
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX[(c >> 4) as usize],
                    HEX[(c & 15) as usize],
                ]);
            }
            c => out.push(c),
        }
    }
}

pub(crate) fn write_string(out: &mut Vec<u8>, s: &[u8]) {
    out.reserve(s.len() + 3);
    out.push(b'"');
    let mut start = 0;
    let mut i = 0;
    let chunks_end = s.len() & !7;
    while i < chunks_end {
        let word = u64::from_ne_bytes(s[i..i + 8].try_into().unwrap());
        if !string_needs_escape(word) {
            i += 8;
            continue;
        }
        if i != start {
            out.extend_from_slice(&s[start..i]);
        }
        append_escaped_bytes(out, &s[i..i + 8]);
        i += 8;
        start = i;
    }
    if i < s.len() && s[i..].iter().any(|&c| byte_needs_escape(c)) {
        if i != start {
            out.extend_from_slice(&s[start..i]);
        }
        append_escaped_bytes(out, &s[i..]);
        start = s.len();
    }
    if start < s.len() {
        out.extend_from_slice(&s[start..]);
    }
    out.push(b'"');
}

fn append_escaped_utf8(out: &mut String, s: &str) {
    let bytes = s.as_bytes();
    let mut seg = 0;
    for (idx, &c) in bytes.iter().enumerate() {
        let esc = match c {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            8 => "\\b",
            c if c < 0x20 => {
                if idx != seg {
                    out.push_str(&s[seg..idx]);
                }
                const HEX: &[u8; 16] = b"0123456789abcdef";
                let buf = [
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX[(c >> 4) as usize],
                    HEX[(c & 15) as usize],
                ];
                out.push_str(std::str::from_utf8(&buf).unwrap());
                seg = idx + 1;
                continue;
            }
            _ => continue,
        };
        if idx != seg {
            out.push_str(&s[seg..idx]);
        }
        out.push_str(esc);
        seg = idx + 1;
    }
    if seg < s.len() {
        out.push_str(&s[seg..]);
    }
}

fn write_string_utf8(out: &mut String, s: &str) {
    let bytes = s.as_bytes();
    out.reserve(bytes.len() + 3);
    out.push('"');
    let mut start = 0;
    let mut i = 0;
    while i + 8 <= bytes.len() {
        let word = u64::from_ne_bytes(bytes[i..i + 8].try_into().unwrap());
        if !string_needs_escape(word) {
            i += 8;
            continue;
        }
        // Only split at an ASCII escape byte so both sides are valid UTF-8 boundaries.
        let mut j = i;
        while j < i + 8 && !byte_needs_escape(bytes[j]) {
            j += 1;
        }
        if j < i + 8 {
            if j != start {
                out.push_str(&s[start..j]);
            }
            let mut flush_end = i + 8;
            while flush_end < bytes.len() && !s.is_char_boundary(flush_end) {
                flush_end += 1;
            }
            append_escaped_utf8(out, &s[j..flush_end]);
            i = flush_end;
            start = flush_end;
            continue;
        }
        i += 8;
    }
    if i < bytes.len() {
        if let Some(rel) = bytes[i..].iter().position(|&c| byte_needs_escape(c)) {
            let cut = i + rel;
            if cut != start {
                out.push_str(&s[start..cut]);
            }
            append_escaped_utf8(out, &s[cut..]);
            start = bytes.len();
        }
    }
    if start < bytes.len() {
        out.push_str(&s[start..]);
    }
    out.push('"');
}

pub fn parse(input: &str) -> Result<Json, String> {
    parse_bytes(input.as_bytes())
}

pub fn parse_bytes(input: &[u8]) -> Result<Json, String> {
    parse_document(input, false)
}

/// Parse one document, rejecting repeated object keys at every depth.
/// Policy consumers cannot safely select either the first or the last value.
pub fn parse_unique(input: &[u8]) -> Result<Json, String> {
    parse_document(input, true)
}

fn parse_document(input: &[u8], unique: bool) -> Result<Json, String> {
    let mut p = Parser {
        bytes: input,
        pos: 0,
        depth: 0,
        unique,
    };
    p.skip_ws();
    let value = p.value()?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err("trailing characters".into());
    }
    Ok(value)
}

/// json_tokener_parse in its default (non-strict) mode: the first complete
/// value is returned and whatever follows it is ignored.
pub fn parse_prefix(input: &str) -> Result<Json, String> {
    parse_prefix_bytes(input.as_bytes())
}

pub fn parse_prefix_bytes(input: &[u8]) -> Result<Json, String> {
    let mut p = Parser {
        bytes: input,
        pos: 0,
        depth: 0,
        unique: false,
    };
    p.skip_ws();
    p.value()
}

// Keep json-c insertion order: replace a duplicate in its original
// slot. Wide objects get a temporary sorted index, not a second set of
// owned keys or a permanent per-object map. Only indices move on insert.
#[derive(Default)]
struct Members {
    entries: Vec<(String, Json)>,
    // None proves the keys so far are strictly increasing. On the first
    // reversal or repetition, use Some(empty) for scans and promote to
    // sorted (tag, offset) entries only if lookup work justifies it.
    by_key: Option<Vec<(u64, usize)>>,
}

impl Members {
    // host_paths sweeps the crossover at 16–32 keys. Skip promotion if
    // <128 bytes remain: even a shortest possible member takes five bytes
    // including its separator, so at most 25 more lookups could use it.
    const SMALL: usize = 16;
    const SHORT_TAIL: usize = 128;

    fn insert(&mut self, key: String, value: Json, remaining: usize) {
        let n = self.entries.len();
        if self.by_key.is_none() && self.entries.last().is_none_or(|(name, _)| name < &key) {
            self.entries.push((key, value));
            return;
        }

        let index = self.by_key.get_or_insert_with(Vec::new);
        if n < Self::SMALL || (index.is_empty() && remaining < Self::SHORT_TAIL) {
            // Numbered names often differ near the end. Reject unequal
            // lengths or final bytes before comparing the whole key.
            let suffix = key.as_bytes().last();
            if let Some((_, old)) = self
                .entries
                .iter_mut()
                .find(|(k, _)| k.len() == key.len() && k.as_bytes().last() == suffix && *k == key)
            {
                *old = value;
                return;
            }
        } else {
            if index.is_empty() {
                index.reserve(2 * n);
            }
            // On promotion this covers the existing prefix and the incoming
            // key. From then on only the incoming key needs a lookup.
            for i in index.len()..=n {
                let name = self.entries.get(i).map_or(&key, |(k, _)| k);
                let tag = Self::tag(name);
                match Self::slot(&self.entries, index, name, tag) {
                    Ok(slot) => {
                        let (_, offset) = index[slot];
                        self.entries[offset].1 = value;
                        return;
                    }
                    Err(slot) => index.insert(slot, (tag, i)),
                }
            }
        }
        self.entries.push((key, value));
    }

    // Compare a cached word before following an offset to a heap string.
    // Mix the middle (swapping its halves) for names with common ends.
    // This is a sort key, not a hash table: ties compare full decoded keys.
    fn tag(key: &str) -> u64 {
        let bytes = key.as_bytes();
        let mut word = [0; 8];
        let n = bytes.len().min(word.len());
        word[..n].copy_from_slice(&bytes[..n]);
        let head = u64::from_be_bytes(word);
        if bytes.len() > word.len() {
            let middle = (bytes.len() - 8) / 2;
            let word = u64::from_be_bytes(*bytes[middle..].first_chunk::<8>().unwrap());
            head ^ word.rotate_left(u64::BITS / 2)
                ^ u64::from_be_bytes(*bytes.last_chunk::<8>().unwrap())
        } else {
            head
        }
    }

    fn slot(
        entries: &[(String, Json)],
        index: &[(u64, usize)],
        key: &str,
        tag: u64,
    ) -> Result<usize, usize> {
        if index.first().is_some_and(|&(first, _)| first > tag) {
            return Err(0);
        }
        if index.last().is_some_and(|&(last, _)| last < tag) {
            return Err(index.len());
        }
        // A missing tag needs no string dereference. On a tie, the
        // full sort order still gives logarithmic lookup.
        let at = index.partition_point(|&(cached, _)| cached < tag);
        if index.get(at).is_none_or(|item| item.0 != tag) {
            return Err(at);
        }
        if entries[index[at].1].0 == key {
            return Ok(at);
        }
        index.binary_search_by(|&(other, offset)| {
            other
                .cmp(&tag)
                .then_with(|| entries[offset].0.as_str().cmp(key))
        })
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
    unique: bool,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        loop {
            while self.pos < self.bytes.len()
                && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\n' | b'\r')
            {
                self.pos += 1;
            }
            if self.bytes[self.pos..].starts_with(b"//") {
                while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                    self.pos += 1;
                }
            } else if self.bytes[self.pos..].starts_with(b"/*") {
                self.pos += 2;
                while self.pos < self.bytes.len() && !self.bytes[self.pos..].starts_with(b"*/") {
                    self.pos += 1;
                }
                self.pos = (self.pos + 2).min(self.bytes.len());
            } else {
                return;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn expect(&mut self, literal: &str, value: Json) -> Result<Json, String> {
        if self.bytes[self.pos..].starts_with(literal.as_bytes()) {
            self.pos += literal.len();
            Ok(value)
        } else {
            Err(format!("expected {literal}"))
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        if self.depth > 64 {
            return Err("nesting too deep".into());
        }
        match self.peek() {
            None => Err("unexpected end".into()),
            Some(b'n') => self.expect("null", Json::Null),
            Some(b't') => self.expect("true", Json::Bool(true)),
            Some(b'f') => self.expect("false", Json::Bool(false)),
            Some(b'"') => self.string().map(Json::from_string_bytes),
            Some(b'[') => {
                self.pos += 1;
                self.depth += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_ws();
                    if self.peek() == Some(b']') {
                        self.pos += 1;
                        break;
                    }
                    items.push(self.value()?);
                    self.skip_ws();
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b']') => {
                            self.pos += 1;
                            break;
                        }
                        _ => return Err("expected , or ]".into()),
                    }
                }
                self.depth -= 1;
                Ok(Json::Array(items))
            }
            Some(b'{') => {
                self.pos += 1;
                self.depth += 1;
                let mut members = Members::default();
                loop {
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        self.pos += 1;
                        break;
                    }
                    if self.peek() != Some(b'"') {
                        return Err("expected string key".into());
                    }
                    let key = String::from_utf8(self.string()?).map_err(|_| "bad UTF-8 key")?;
                    self.skip_ws();
                    if self.peek() != Some(b':') {
                        return Err("expected :".into());
                    }
                    self.pos += 1;
                    self.skip_ws();
                    let value = self.value()?;
                    let before = members.entries.len();
                    members.insert(key, value, self.bytes.len() - self.pos);
                    if self.unique && members.entries.len() == before {
                        return Err("duplicate object member".into());
                    }
                    self.skip_ws();
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b'}') => {
                            self.pos += 1;
                            break;
                        }
                        _ => return Err("expected , or }".into()),
                    }
                }
                self.depth -= 1;
                Ok(Json::Object(members.entries))
            }
            Some(_) => self.number(),
        }
    }

    fn string(&mut self) -> Result<Vec<u8>, String> {
        let bytes = self.bytes;
        let mut pos = self.pos + 1; // opening quote
                                    // A string without escapes needs one allocation and one copy.
                                    // Control bytes also stop the word scan; json-c still accepts
                                    // them here, so only quote and backslash stop the scalar tail.
        let start = pos;
        while let Some(block) = bytes[pos..].first_chunk::<8>() {
            if string_needs_escape(u64::from_ne_bytes(*block)) {
                break;
            }
            pos += 8;
        }
        pos += bytes[pos..]
            .iter()
            .position(|&b| matches!(b, b'"' | b'\\'))
            .ok_or("unterminated string")?;
        if bytes[pos] == b'"' {
            let out = bytes[start..pos].to_vec();
            self.pos = pos + 1;
            return Ok(out);
        }
        let mut out = Vec::with_capacity((pos - start).saturating_add(64));
        out.extend_from_slice(&bytes[start..pos]);
        while pos < bytes.len() {
            let c = bytes[pos];
            pos += 1;
            match c {
                b'"' => {
                    self.pos = pos;
                    return Ok(out);
                }
                b'\\' => {
                    let e = *bytes.get(pos).ok_or("bad escape")?;
                    pos += 1;
                    match e {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            self.pos = pos;
                            let mut code = self.hex4()?;
                            if (0xD800..0xDC00).contains(&code)
                                && bytes[self.pos..].starts_with(b"\\u")
                            {
                                self.pos += 2;
                                let low = self.hex4()?;
                                if (0xDC00..0xE000).contains(&low) {
                                    code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                                }
                            }
                            pos = self.pos;
                            let mut utf8 = [0; 4];
                            out.extend_from_slice(
                                char::from_u32(code)
                                    .unwrap_or('\u{fffd}')
                                    .encode_utf8(&mut utf8)
                                    .as_bytes(),
                            );
                        }
                        _ => return Err("bad escape".into()),
                    }
                }
                _ => out.push(c),
            }
        }
        Err("unterminated string".into())
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let s = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or("bad \\u escape")?;
        self.pos += 4;
        u32::from_str_radix(std::str::from_utf8(s).map_err(|_| "bad hex")?, 16)
            .map_err(|_| "bad hex".into())
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        while self.pos < self.bytes.len()
            && matches!(
                self.bytes[self.pos],
                b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
            )
        {
            self.pos += 1;
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| "bad number")?;
        if text.is_empty() {
            return Err("unexpected character".into());
        }
        if let Ok(i) = text.parse::<i64>() {
            return Ok(Json::Int(i));
        }
        text.parse::<f64>()
            .map(Json::Float)
            .map_err(|_| "bad number".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scalar_string(out: &mut Vec<u8>, s: &[u8]) {
        out.push(b'"');
        for &c in s {
            match c {
                b'"' => out.extend_from_slice(b"\\\""),
                b'\\' => out.extend_from_slice(b"\\\\"),
                b'\n' => out.extend_from_slice(b"\\n"),
                b'\r' => out.extend_from_slice(b"\\r"),
                b'\t' => out.extend_from_slice(b"\\t"),
                8 => out.extend_from_slice(b"\\b"),
                c if c < 0x20 => out.extend_from_slice(format!("\\u{c:04x}").as_bytes()),
                c => out.push(c),
            }
        }
        out.push(b'"');
    }

    #[test]
    fn integer_output_matches_standard_formatting_at_boundaries_and_full_width() {
        let check = |value: i64| {
            let mut out = b"prefix".to_vec();
            Json::Int(value).append_to(&mut out);
            assert_eq!(out, format!("prefix{value}").as_bytes());
        };
        for value in [i64::MIN, i64::MIN + 1, i64::MAX - 1, i64::MAX] {
            check(value);
        }
        for value in -1000..=1000 {
            check(value);
        }
        let mut power = 1i64;
        loop {
            for value in [power - 1, power, power + 1] {
                check(value);
                check(-value);
            }
            let Some(next) = power.checked_mul(10) else {
                break;
            };
            power = next;
        }
        let mut random = 0x0123_4567_89ab_cdefu64;
        for _ in 0..100_000 {
            random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
            check(random as i64);
        }
    }

    #[test]
    fn compact_utf8_matches_to_bytes_across_multibyte_escape_boundaries() {
        for pad in 0..16 {
            for tail in 0..12 {
                let text = format!("{}\"\\中\n\x01é{}", "a".repeat(pad), "世".repeat(tail));
                let val = Json::Object(vec![
                    ("key\"é".into(), Json::Str(text)),
                    ("n".into(), Json::Int(-42)),
                    ("f".into(), Json::Float(0.1)),
                    ("b".into(), Json::Bool(true)),
                    ("z".into(), Json::Null),
                ]);
                assert_eq!(val.to_compact().as_bytes(), val.to_bytes().as_slice());
            }
        }
    }

    #[test]
    fn word_escape_detection_matches_scalar_bytes() {
        let check = |bytes: [u8; 8]| {
            let expected = bytes.iter().any(|&c| c < 0x20 || c == b'"' || c == b'\\');
            assert_eq!(
                string_needs_escape(u64::from_ne_bytes(bytes)),
                expected,
                "{bytes:?}"
            );
        };
        for background in [
            0, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x5b, 0x5c, 0x5d, 0x7f, 0x80, 0xff,
        ] {
            for lane in 0..8 {
                for byte in 0..=255 {
                    let mut bytes = [background; 8];
                    bytes[lane] = byte;
                    check(bytes);
                }
            }
        }
        let mut word = 0x0123_4567_89ab_cdefu64;
        for _ in 0..100_000 {
            word = word.wrapping_mul(6364136223846793005).wrapping_add(1);
            check(word.to_ne_bytes());
        }
    }

    #[test]
    fn bulk_string_runs_preserve_every_byte_and_append_boundary() {
        for offset in 0..32 {
            for byte in 0..=255u8 {
                let mut input = vec![b'a'; 64];
                input[offset] = byte;
                input[63 - offset] = byte;
                let mut expected = b"prefix".to_vec();
                scalar_string(&mut expected, &input);
                for spare in [0, 1, 7, 64, 128] {
                    let mut actual = Vec::with_capacity(6 + spare);
                    actual.extend_from_slice(b"prefix");
                    write_string(&mut actual, &input);
                    assert_eq!(actual, expected, "offset {offset}, byte {byte}");
                }
            }
        }
        // Exercise every tail length after zero, one and two complete words.
        for len in 1..=24 {
            for byte in [b'a', b'"', b'\\', 0, 0x1f, 0x80, 0xff] {
                let mut input = vec![b'a'; len];
                input[len - 1] = byte;
                let mut expected = Vec::new();
                scalar_string(&mut expected, &input);
                assert_eq!(Json::Bytes(input).to_bytes(), expected);
            }
        }
        for input in [
            vec![],
            (0..=255u8).collect(),
            vec![b'x'; 32768],
            b"\n\t\r\\\"\x08\x00\xff".repeat(100),
        ] {
            let mut expected = Vec::new();
            scalar_string(&mut expected, &input);
            assert_eq!(Json::Bytes(input).to_bytes(), expected);
        }
    }

    #[test]
    fn parse_keeps_plain_bytes_and_decodes_escapes_across_word_boundaries() {
        for len in (0..=24).chain([63, 64, 65, 1024]) {
            let prefix = vec![b'x'; len];
            let mut input = vec![b'"'];
            input.extend_from_slice(&prefix);
            input.extend_from_slice(br#"\/\b\f\n\r\t\"\\\uD83D\uDE00"#);
            input.extend_from_slice(b"\xff\x01end\"");
            let mut expected = prefix;
            expected.extend_from_slice(b"/\x08\x0c\n\r\t\"\\\xf0\x9f\x98\x80\xff\x01end");
            assert_eq!(parse_bytes(&input), Ok(Json::Bytes(expected)));
            input.pop();
            assert_eq!(parse_bytes(&input).unwrap_err(), "unterminated string");
        }
        assert_eq!(parse_bytes(b"{\"\xff\":0}").unwrap_err(), "bad UTF-8 key");
        assert_eq!(parse(r#""abc\q""#).unwrap_err(), "bad escape");
        assert_eq!(parse(r#""\u123"#).unwrap_err(), "bad \\u escape");
        assert_eq!(parse(r#""\uD800""#), Ok(Json::Str("�".into())));
        assert_eq!(
            parse("[/* empty */ {},[]]").unwrap().to_compact(),
            "[{},[]]"
        );
    }

    #[test]
    fn wide_objects_keep_first_key_order_and_last_values() {
        for n in [
            2, 15, 16, 17, 23, 24, 25, 31, 32, 33, 47, 48, 49, 63, 64, 65, 95, 96, 97, 127, 128,
            129, 256,
        ] {
            for order in [
                (0..n).collect::<Vec<_>>(),
                (0..n).rev().collect(),
                // 251 is coprime to every width here.
                (0..n).map(|i| (251 * i) % n).collect(),
            ] {
                let mut input = String::from("{");
                let mut expected = Vec::new();
                let greatest = n - 1;
                for i in order {
                    input.push_str(&format!(r#""k{i:03}":{i},"#));
                    let value = match i {
                        0 => Json::Bool(true),
                        1 => Json::Null,
                        _ if i == greatest => Json::Bool(false),
                        _ => Json::Int(i),
                    };
                    expected.push((format!("k{i:03}"), value));
                }
                // The largest decoded key can be the last entry in a sorted
                // prefix, or greater than the last entry in an unsorted one.
                input.push_str(&format!(r#""\u006b{greatest:03}":false,"#));
                input.push_str(r#""\u006b000":false,"k001":null,"k000":true,}"#);
                assert_eq!(parse(&input), Ok(Json::Object(expected)), "{n} keys");
            }
        }
    }

    #[test]
    fn matching_key_fragments_do_not_merge_distinct_names() {
        // The long form shares its beginning, middle and end. Mix the keys
        // so lookup and replacement cannot rely on monotonic insertion.
        for tail in [
            ".dhcp.label-end",
            ".dhcp.profile.address.options.client.config.label-end",
        ] {
            let mut input = String::from("{");
            let mut expected = Vec::new();
            for i in (0..96).map(|i| (37 * i) % 96) {
                let key = format!("network.interface.{i:03}{tail}");
                input.push_str(&format!(r#""{key}":{i},"#));
                let value = if i == 42 {
                    Json::Bool(true)
                } else {
                    Json::Int(i)
                };
                expected.push((key, value));
            }
            input.push_str(&format!(r#""\u006eetwork.interface.042{tail}":true}}"#));
            assert_eq!(parse(&input), Ok(Json::Object(expected)));
        }
    }

    #[test]
    fn roundtrip() {
        let v = parse(r#"{"jsonrpc":"2.0","id":1,"method":"call","params":["0000",{"a":[true,null,-2,1.5,"x\"y"]}]}"#).unwrap();
        assert_eq!(v.get("method").and_then(Json::as_str), Some("call"));
        assert_eq!(
            v.to_compact(),
            r#"{"jsonrpc":"2.0","id":1,"method":"call","params":["0000",{"a":[true,null,-2,1.5,"x\"y"]}]}"#
        );
        assert_eq!(parse("[1,]").unwrap(), Json::Array(vec![Json::Int(1)]));
        assert_eq!(parse("{\"a\":1,}").unwrap().get("a"), Some(&Json::Int(1)));
        assert_eq!(
            parse("/* c */ [1, // x\n 2]").unwrap(),
            Json::Array(vec![Json::Int(1), Json::Int(2)])
        );
        assert!(parse("[1,,]").is_err());
        assert_eq!(parse_prefix("true false"), Ok(Json::Bool(true)));
        assert_eq!(parse("true false").unwrap_err(), "trailing characters");
        assert_eq!(parse(r#""é😀""#).unwrap(), Json::Str("é😀".into()));
        // libubox emits \u000c for form feed, not \f
        assert_eq!(Json::Str("a\u{0c}b".into()).to_compact(), r#""a\u000cb""#);
        // json-c keeps one entry per key, last value wins, first position
        let dup = parse(r#"{"a":1,"b":2,"a":3}"#).unwrap();
        assert_eq!(dup.to_compact(), r#"{"a":3,"b":2}"#);
    }

    // libubox prints doubles with "%.17g" (blobmsg_json.c). Expected strings
    // are the output of printf("%.17g") on glibc and musl for the same input.
    #[test]
    fn double_formatting_matches_printf_17g() {
        for (v, want) in [
            (0.1, "0.10000000000000001"),
            (1.1, "1.1000000000000001"),
            (0.3, "0.29999999999999999"),
            (0.5, "0.5"),
            (2.5, "2.5"),
            (-2.5, "-2.5"),
            (100.0, "100"),
            (0.0, "0"),
            (-0.0, "-0"),
            (12345.678, "12345.678"),
            (std::f64::consts::PI, "3.1415926535897931"),
            (1e15, "1000000000000000"),
            (1e16, "10000000000000000"),
            (1e17, "1e+17"),
            (1e20, "1e+20"),
            (1e21, "1e+21"),
            (123456789012345678.0, "1.2345678901234568e+17"),
            (9007199254740993.0, "9007199254740992"),
            (0.0001, "0.0001"),
            (0.00001, "1.0000000000000001e-05"),
            (1.5e-7, "1.4999999999999999e-07"),
            (1e-320, "9.9998886718268301e-321"),
            (5e-324, "4.9406564584124654e-324"),
            (f64::MAX, "1.7976931348623157e+308"),
            (f64::MIN_POSITIVE, "2.2250738585072014e-308"),
            // exact ties at the 18th digit round half to even, as printf does
            (2f64.powi(-25), "2.9802322387695312e-08"),
            (3.0 * 2f64.powi(-25), "8.9406967163085938e-08"),
        ] {
            assert_eq!(Json::Float(v).to_compact(), want, "value {v:e}");
        }
        assert_eq!(Json::Float(f64::INFINITY).to_compact(), "inf");
        assert_eq!(Json::Float(f64::NEG_INFINITY).to_compact(), "-inf");
        assert_eq!(Json::Float(f64::NAN).to_compact(), "nan");
        assert_eq!(Json::Float(-f64::NAN).to_compact(), "-nan");
    }
}

#[cfg(test)]
mod unique_members {
    use super::*;
    #[test]
    fn only_policy_mode_rejects_repeated_decoded_keys() {
        for input in [
            br#"{"x":[{"id":1,"\u0069d":2}]}"#.as_slice(),
            br#"{"x":0,"x":1}"#.as_slice(),
        ] {
            assert!(parse_unique(input).is_err());
            assert!(parse_bytes(input).is_ok());
        }
    }
}
