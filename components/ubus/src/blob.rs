//! libubox blob / blobmsg codec.
//!
//! blob attr: 4-byte big-endian `id_len` (bit 31 extended, bits 24..30 id,
//! bits 0..23 raw length including the 4-byte header) followed by the payload,
//! padded to 4 bytes. blobmsg fields are extended attrs whose id is the field
//! type and whose payload starts with `namelen(be16) name NUL pad4`.

use std::ffi::CStr;

pub const EXTENDED: u32 = 0x8000_0000;
const ID_MASK: u32 = 0x7f00_0000;
const LEN_MASK: u32 = 0x00ff_ffff;

#[inline]
pub fn pad4(len: usize) -> usize {
    (len + 3) & !3
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attr<'a> {
    pub id: u32,
    pub extended: bool,
    pub payload: &'a [u8],
}

impl<'a> Attr<'a> {
    pub fn as_u32(&self) -> Option<u32> {
        match self.payload.len() {
            4 => Some(u32::from_be_bytes(self.payload.try_into().unwrap())),
            2 => Some(u16::from_be_bytes(self.payload.try_into().unwrap()) as u32),
            1 => Some(self.payload[0] as u32),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&'a str> {
        CStr::from_bytes_until_nul(self.payload).ok()?.to_str().ok()
    }

    /// Interpret this attr as a blobmsg field.
    pub fn field(&self) -> Option<Field<'a>> {
        if !self.extended || self.payload.len() < 2 {
            return None;
        }
        let namelen = u16::from_be_bytes([self.payload[0], self.payload[1]]) as usize;
        let hdrlen = pad4(2 + namelen + 1);
        if self.payload.len() < hdrlen {
            return None;
        }
        let name = std::str::from_utf8(&self.payload[2..2 + namelen]).ok()?;
        Some(Field {
            name,
            ty: self.id,
            data: &self.payload[hdrlen..],
        })
    }
}

/// Parse the attr starting at `offset`; returns the attr and the next offset.
///
/// Stops where libubox's `blob_for_each_attr` stops: the attribute's *padded*
/// length must fit in what remains (`blob_pad_len(pos) <= rem`), so a trailing
/// attribute whose padding bytes are missing is not yielded.
pub fn attr_at(buf: &[u8], offset: usize) -> Option<(Attr<'_>, usize)> {
    let remaining = buf.get(offset..)?;
    let id_len = u32::from_be_bytes(remaining.get(..4)?.try_into().unwrap());
    let raw_len = (id_len & LEN_MASK) as usize;
    if raw_len < 4 || remaining.len() < pad4(raw_len) {
        return None;
    }
    Some((
        Attr {
            id: (id_len & ID_MASK) >> 24,
            extended: id_len & EXTENDED != 0,
            payload: &buf[offset + 4..offset + raw_len],
        },
        offset + pad4(raw_len),
    ))
}

pub struct AttrIter<'a> {
    buf: &'a [u8],
    offset: usize,
}

impl std::fmt::Debug for AttrIter<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AttrIter")
            .field("bytes", &self.buf.len())
            .field("offset", &self.offset)
            .finish_non_exhaustive()
    }
}

impl<'a> Iterator for AttrIter<'a> {
    type Item = Attr<'a>;
    fn next(&mut self) -> Option<Attr<'a>> {
        let (attr, next) = attr_at(self.buf, self.offset)?;
        self.offset = next;
        Some(attr)
    }
}

/// Iterate the attrs packed in `payload`.
pub fn iter(payload: &[u8]) -> AttrIter<'_> {
    AttrIter {
        buf: payload,
        offset: 0,
    }
}

/// Iterate blobmsg fields packed in `payload` (skips non-field attrs).
pub fn fields(payload: &[u8]) -> impl Iterator<Item = Field<'_>> {
    iter(payload).filter_map(|attr| attr.field())
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MsgType {
    Unspec = 0,
    Array = 1,
    Table = 2,
    String = 3,
    Int64 = 4,
    Int32 = 5,
    Int16 = 6,
    Int8 = 7,
    Double = 8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field<'a> {
    pub name: &'a str,
    pub ty: u32,
    pub data: &'a [u8],
}

impl<'a> Field<'a> {
    /// The bytes of a STRING field up to its NUL terminator, whatever they
    /// are: libubox never validates string contents, so a provider can and
    /// does put non-UTF-8 bytes (a Latin-1 or GBK SSID) on the bus.
    pub fn as_bytes(&self) -> Option<&'a [u8]> {
        if self.ty != MsgType::String as u32 {
            return None;
        }
        Some(CStr::from_bytes_until_nul(self.data).ok()?.to_bytes())
    }

    pub fn as_str(&self) -> Option<&'a str> {
        std::str::from_utf8(self.as_bytes()?).ok()
    }

    pub fn as_u32(&self) -> Option<u32> {
        match (self.ty, self.data.len()) {
            (t, 4) if t == MsgType::Int32 as u32 => {
                Some(u32::from_be_bytes(self.data.try_into().unwrap()))
            }
            (t, 2) if t == MsgType::Int16 as u32 => {
                Some(u16::from_be_bytes(self.data.try_into().unwrap()) as u32)
            }
            (t, 1) if t == MsgType::Int8 as u32 => Some(self.data[0] as u32),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        if self.ty == MsgType::Int64 as u32 && self.data.len() == 8 {
            return Some(u64::from_be_bytes(self.data.try_into().unwrap()));
        }
        self.as_u32().map(u64::from)
    }

    pub fn as_bool(&self) -> Option<bool> {
        self.as_u32().map(|v| v != 0)
    }

    pub fn as_f64(&self) -> Option<f64> {
        if self.ty == MsgType::Double as u32 && self.data.len() == 8 {
            return Some(f64::from_bits(u64::from_be_bytes(
                self.data.try_into().unwrap(),
            )));
        }
        None
    }

    /// Nested table/array contents.
    pub fn children(&self) -> impl Iterator<Item = Field<'a>> + 'a {
        fields(self.data)
    }
}

/// One unfinished raw attribute. Pass it to [`BlobBuf::nest_end`] once.
///
/// ```compile_fail,E0308
/// let mut blob = owrt_ubus::BlobBuf::new();
/// let attr = blob.nest_start(1);
/// blob.msg_close(attr); // a raw attribute is not a blobmsg container
/// ```
#[derive(Debug)]
#[must_use = "finish the raw attribute with BlobBuf::nest_end"]
pub struct AttrCookie(usize);

/// One unfinished blobmsg table or array. Pass it to [`BlobBuf::msg_close`] once.
///
/// ```compile_fail,E0382
/// let mut blob = owrt_ubus::BlobBuf::new();
/// let table = blob.msg_open_table("info");
/// blob.msg_close(table);
/// blob.msg_close(table); // closing the same table twice is a move error
/// ```
#[derive(Debug)]
#[must_use = "finish the table or array with BlobBuf::msg_close"]
pub struct MsgCookie(usize);

/// Builder for a blob head attr containing raw ubus attrs and/or blobmsg fields.
///
/// Close nested attributes in reverse opening order on this same buffer, before
/// resetting or reading it. Cookies distinguish the two wire shapes and cannot
/// be reused, but do not identify their buffer or enforce nesting order.
pub struct BlobBuf {
    data: Vec<u8>,
}

impl std::fmt::Debug for BlobBuf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlobBuf")
            .field("bytes", &self.data.len())
            .finish_non_exhaustive()
    }
}

impl Default for BlobBuf {
    fn default() -> Self {
        Self::new()
    }
}

impl BlobBuf {
    /// Head attr with id 0 and (for now) empty payload.
    /// Lazily allocates the 4-byte head on first write so empty/reset buffers
    /// avoid a tiny 4-byte malloc + realloc cycle.
    #[inline]
    pub fn new() -> Self {
        Self { data: Vec::new() }
    }

    /// Reserve storage for a known common reply size; larger values still grow.
    pub fn with_capacity(capacity: usize) -> Self {
        let mut data = Vec::with_capacity(capacity.max(4));
        data.extend_from_slice(&[0, 0, 0, 4]);
        Self { data }
    }

    #[inline]
    fn ensure_head(&mut self) {
        if self.data.is_empty() {
            self.data.extend_from_slice(&[0, 0, 0, 4]);
        }
    }

    /// Reserve backing capacity for an upcoming multi-field reply to avoid
    /// repeated reallocations when the caller can bound the output size.
    #[inline]
    pub fn reserve(&mut self, additional: usize) {
        let extra = if self.data.is_empty() { 4 } else { 0 };
        self.data.reserve(additional.saturating_add(extra));
    }

    /// blob_buf_init(): drop everything but the empty head, keeping the allocation.
    #[inline]
    pub fn reset(&mut self) {
        self.data.clear();
        if self.data.capacity() >= 4 {
            self.data.extend_from_slice(&[0, 0, 0, 4]);
        }
    }

    /// Reset, discarding backing storage that exceeds `limit` bytes.
    /// A large one-off reply must not set a daemon's permanent footprint.
    #[inline]
    pub fn reset_bounded(&mut self, limit: usize) {
        if self.data.capacity() > limit {
            *self = Self::new();
        } else {
            self.reset();
        }
    }

    #[inline]
    fn set_raw_len(&mut self, offset: usize, raw_len: usize) {
        let id_len = u32::from_be_bytes(self.data[offset..offset + 4].try_into().unwrap());
        let value = (id_len & !LEN_MASK) | (raw_len as u32 & LEN_MASK);
        self.data[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }

    #[inline]
    fn open(&mut self, id: u32) -> usize {
        self.ensure_head();
        let offset = self.data.len();
        let id_len = (id << 24) & ID_MASK;
        self.data.extend_from_slice(&(id_len | 4).to_be_bytes());
        offset
    }

    #[inline]
    fn close(&mut self, offset: usize) {
        let raw_len = self.data.len() - offset;
        self.set_raw_len(offset, raw_len);
        let padded = pad4(self.data.len());
        if padded != self.data.len() {
            self.data.resize(padded, 0);
        }
    }

    pub fn put(&mut self, id: u32, payload: &[u8]) -> &mut Self {
        self.ensure_head();
        let raw_len = 4 + payload.len();
        let padded = pad4(raw_len);
        let id_len = ((id << 24) & ID_MASK) | (raw_len as u32 & LEN_MASK);
        let pad = padded - raw_len;
        self.data.reserve(padded);
        self.data.extend_from_slice(&id_len.to_be_bytes());
        self.data.extend_from_slice(payload);
        if pad != 0 {
            self.data.extend_from_slice(&[0u8; 4][..pad]);
        }
        self
    }

    #[inline]
    pub fn put_u32(&mut self, id: u32, value: u32) -> &mut Self {
        self.ensure_head();
        let id_len = ((id << 24) & ID_MASK) | 8;
        let mut buf = [0u8; 8];
        buf[..4].copy_from_slice(&id_len.to_be_bytes());
        buf[4..8].copy_from_slice(&value.to_be_bytes());
        self.data.extend_from_slice(&buf);
        self
    }

    #[inline]
    pub fn put_u8(&mut self, id: u32, value: u8) -> &mut Self {
        self.ensure_head();
        let id_len = ((id << 24) & ID_MASK) | 5;
        let mut buf = [0u8; 8];
        buf[..4].copy_from_slice(&id_len.to_be_bytes());
        buf[4] = value;
        self.data.extend_from_slice(&buf);
        self
    }

    #[inline]
    pub fn put_string(&mut self, id: u32, value: &str) -> &mut Self {
        self.put_string_bytes(id, value.as_bytes())
    }

    /// Append the supplied bytes and a terminating NUL, without a temporary
    /// allocation or UTF-8 conversion. Callers choose their C-string length.
    pub fn put_string_bytes(&mut self, id: u32, value: &[u8]) -> &mut Self {
        self.ensure_head();
        let raw_len = 4 + value.len() + 1;
        let padded = pad4(raw_len);
        let id_len = ((id << 24) & ID_MASK) | (raw_len as u32 & LEN_MASK);
        let pad = padded - (4 + value.len());
        self.data.reserve(padded);
        self.data.extend_from_slice(&id_len.to_be_bytes());
        self.data.extend_from_slice(value);
        self.data.extend_from_slice(&[0u8; 4][..pad]);
        self
    }

    /// Start a nested raw attr; finish with `nest_end`.
    pub fn nest_start(&mut self, id: u32) -> AttrCookie {
        AttrCookie(self.open(id))
    }

    /// Finalize the innermost raw attribute opened on this buffer.
    pub fn nest_end(&mut self, cookie: AttrCookie) {
        self.close(cookie.0);
    }

    #[inline]
    fn append_field(&mut self, ty: u32, name: &[u8], data: &[u8], nul: bool) -> usize {
        self.ensure_head();
        let header = 4 + pad4(2 + name.len() + 1);
        let raw_len = header + data.len() + usize::from(nul);
        let padded = pad4(raw_len);
        let tag = EXTENDED | ((ty << 24) & ID_MASK) | (raw_len as u32 & LEN_MASK);
        let offset = self.data.len();
        if padded <= 32 {
            let mut buf = [0u8; 32];
            buf[..4].copy_from_slice(&tag.to_be_bytes());
            buf[4..6].copy_from_slice(&(name.len() as u16).to_be_bytes());
            buf[6..6 + name.len()].copy_from_slice(name);
            buf[header..header + data.len()].copy_from_slice(data);
            self.data.extend_from_slice(&buf[..padded]);
            return offset;
        }
        if padded <= 64 {
            let mut buf = [0u8; 64];
            buf[..4].copy_from_slice(&tag.to_be_bytes());
            buf[4..6].copy_from_slice(&(name.len() as u16).to_be_bytes());
            buf[6..6 + name.len()].copy_from_slice(name);
            buf[header..header + data.len()].copy_from_slice(data);
            self.data.extend_from_slice(&buf[..padded]);
            return offset;
        }
        let hdr_pad = header - (6 + name.len());
        let tail_pad = padded - (header + data.len());
        self.data.reserve(padded);
        self.data.extend_from_slice(&tag.to_be_bytes());
        self.data
            .extend_from_slice(&(name.len() as u16).to_be_bytes());
        self.data.extend_from_slice(name);
        self.data.extend_from_slice(&[0u8; 4][..hdr_pad]);
        self.data.extend_from_slice(data);
        if tail_pad != 0 {
            self.data.extend_from_slice(&[0u8; 4][..tail_pad]);
        }
        offset
    }

    #[inline]
    pub fn msg_string(&mut self, name: &str, value: &str) -> &mut Self {
        self.msg_string_bytes(name, value.as_bytes())
    }

    #[inline]
    pub fn msg_string_bytes(&mut self, name: &str, value: &[u8]) -> &mut Self {
        let value = CStr::from_bytes_until_nul(value).map_or(value, CStr::to_bytes);
        self.append_field(MsgType::String as u32, name.as_bytes(), value, true);
        self
    }

    #[inline]
    pub fn msg_u32(&mut self, name: &str, value: u32) -> &mut Self {
        self.msg_field(MsgType::Int32 as u32, name, &value.to_be_bytes())
    }

    #[inline]
    pub fn msg_u16(&mut self, name: &str, value: u16) -> &mut Self {
        self.msg_field(MsgType::Int16 as u32, name, &value.to_be_bytes())
    }

    #[inline]
    pub fn msg_u64(&mut self, name: &str, value: u64) -> &mut Self {
        self.msg_field(MsgType::Int64 as u32, name, &value.to_be_bytes())
    }

    #[inline]
    pub fn msg_i64(&mut self, name: &str, value: i64) -> &mut Self {
        self.msg_field(MsgType::Int64 as u32, name, &value.to_be_bytes())
    }

    #[inline]
    pub fn msg_double(&mut self, name: &str, value: f64) -> &mut Self {
        self.msg_field(MsgType::Double as u32, name, &value.to_be_bytes())
    }

    /// Null field (BLOBMSG_TYPE_UNSPEC, empty payload), as libubox emits for
    /// JSON null.
    #[inline]
    pub fn msg_null(&mut self, name: &str) -> &mut Self {
        self.msg_field(MsgType::Unspec as u32, name, &[])
    }

    #[inline]
    pub fn msg_bool(&mut self, name: &str, value: bool) -> &mut Self {
        self.msg_field(MsgType::Int8 as u32, name, &[u8::from(value)])
    }

    /// blobmsg_add_field(ty, name, data): append a field with an arbitrary
    /// blobmsg type and already-encoded payload (used to re-emit stored
    /// session data with its original type).
    #[inline]
    pub fn msg_field(&mut self, ty: u32, name: &str, data: &[u8]) -> &mut Self {
        self.append_field(ty, name.as_bytes(), data, false);
        self
    }

    /// Start a blobmsg table. Finish with [`Self::msg_close`].
    #[inline]
    pub fn msg_open_table(&mut self, name: &str) -> MsgCookie {
        MsgCookie(self.append_field(MsgType::Table as u32, name.as_bytes(), &[], false))
    }

    /// Start a blobmsg array. Finish with [`Self::msg_close`].
    #[inline]
    pub fn msg_open_array(&mut self, name: &str) -> MsgCookie {
        MsgCookie(self.append_field(MsgType::Array as u32, name.as_bytes(), &[], false))
    }

    /// Session ACLs use filesystem paths as object keys, including byte paths.
    #[inline]
    pub fn msg_open_array_bytes(&mut self, name: &[u8]) -> MsgCookie {
        MsgCookie(self.append_field(MsgType::Array as u32, name, &[], false))
    }

    /// Finalize the innermost blobmsg table or array opened on this buffer.
    #[inline]
    pub fn msg_close(&mut self, cookie: MsgCookie) {
        self.close(cookie.0);
    }

    /// Append already-encoded attrs/fields verbatim.
    #[inline]
    pub fn put_raw_fields(&mut self, encoded: &[u8]) -> &mut Self {
        if encoded.is_empty() {
            return self;
        }
        self.ensure_head();
        self.data.extend_from_slice(encoded);
        let padded = pad4(self.data.len());
        if padded != self.data.len() {
            self.data.resize(padded, 0);
        }
        self
    }

    /// Whole head attr (header + payload), length patched.
    pub fn as_bytes(&mut self) -> &[u8] {
        self.ensure_head();
        let raw_len = self.data.len();
        self.set_raw_len(0, raw_len);
        &self.data
    }

    /// Whole head attr, finalized as above, for in-place payload updates.
    pub fn as_mut_bytes(&mut self) -> &mut [u8] {
        self.as_bytes();
        &mut self.data
    }

    /// Payload of the head attr: the packed attrs/fields only.
    #[inline]
    pub fn payload(&self) -> &[u8] {
        if self.data.len() <= 4 {
            &[]
        } else {
            &self.data[4..]
        }
    }

    pub fn into_payload(mut self) -> Vec<u8> {
        if self.data.len() <= 4 {
            return Vec::new();
        }
        self.data.drain(..4);
        self.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arbitrary_offsets_do_not_overflow_or_read_outside_the_packet() {
        let bytes = [0, 0, 0, 4];
        assert!(attr_at(&bytes, 0).is_some());
        for offset in [1, 4, 5, usize::MAX - 3, usize::MAX] {
            assert!(attr_at(&bytes, offset).is_none(), "offset {offset}");
        }
        let truncated = [0, 0, 0, 5, 42];
        assert!(attr_at(&truncated, 0).is_none());
    }

    #[test]
    fn builder_debug_does_not_disclose_encoded_credentials() {
        let mut buffer = BlobBuf::new();
        buffer.msg_string("password", "unlogged-secret");
        assert_eq!(format!("{buffer:?}"), "BlobBuf { bytes: 36, .. }");
    }

    #[test]
    fn mutable_bytes_finalize_head_and_preserve_nested_padding() {
        let mut b = BlobBuf::with_capacity(128);
        b.put_u32(3, 0x11223344);
        let data = b.nest_start(7);
        let array = b.msg_open_array("a");
        let table = b.msg_open_table("");
        b.msg_u16("v", 0x1234).msg_string("s", "xy");
        b.msg_close(table);
        b.msg_close(array);
        b.nest_end(data);
        let storage = b.data.as_ptr();
        // Do not finalize through as_bytes before testing the mutable API.
        let bytes = b.as_mut_bytes();
        assert_eq!(bytes.as_ptr(), storage);
        assert_eq!(
            bytes,
            &[
                0x00, 0x00, 0x00, 0x38, // whole blob: 56 bytes
                0x03, 0x00, 0x00, 0x08, 0x11, 0x22, 0x33, 0x44, 0x07, 0x00, 0x00,
                0x2c, // DATA: 44 bytes
                0x81, 0x00, 0x00, 0x28, 0x00, 0x01, b'a', 0x00, 0x82, 0x00, 0x00, 0x20, 0x00, 0x00,
                0x00, 0x00, 0x86, 0x00, 0x00, 0x0a, 0x00, 0x01, b'v', 0x00, 0x12, 0x34, 0x00,
                0x00, // INT16 raw length 10, padded to 12
                0x83, 0x00, 0x00, 0x0b, 0x00, 0x01, b's', 0x00, b'x', b'y', 0x00,
                0x00, // STRING raw length 11, padded to 12
            ]
        );
        bytes[8..12].copy_from_slice(&0xaabbccddu32.to_be_bytes());
        let (head, next) = attr_at(b.as_bytes(), 0).unwrap();
        assert_eq!(next, 56);
        let attrs: Vec<_> = iter(head.payload).collect();
        assert_eq!(attrs[0].as_u32(), Some(0xaabbccdd));
        let array = fields(attrs[1].payload).next().unwrap();
        assert_eq!((array.name, array.ty), ("a", MsgType::Array as u32));
        let table = array.children().next().unwrap();
        assert_eq!(table.ty, MsgType::Table as u32);
        let values: Vec<_> = table.children().collect();
        assert_eq!(values.len(), 2);
        assert_eq!((values[0].name, values[0].as_u32()), ("v", Some(0x1234)));
        assert_eq!(
            (values[1].name, values[1].as_bytes()),
            ("s", Some(&b"xy"[..]))
        );
    }

    #[test]
    fn bounded_reset_clears_old_fields_and_releases_large_storage() {
        let mut b = BlobBuf::with_capacity(128);
        b.msg_string("old", "value");
        let storage = b.data.as_ptr();
        b.reset_bounded(128);
        assert_eq!(b.data.as_ptr(), storage);
        assert!(b.payload().is_empty());
        b.msg_string("large", &"x".repeat(4096));
        b.reset_bounded(128);
        assert!(b.data.capacity() <= 128);
        b.msg_u32("new", 42);
        let fields: Vec<_> = fields(b.payload()).collect();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].name, "new");
        assert_eq!(fields[0].as_u32(), Some(42));
    }

    #[test]
    fn raw_attr_roundtrip() {
        let mut b = BlobBuf::new();
        b.put_u32(3, 0x11223344).put_string(4, "read").put_u8(10, 1);
        let bytes = b.as_bytes().to_vec();
        assert_eq!(bytes.len() % 4, 0);
        let (head, _) = attr_at(&bytes, 0).unwrap();
        assert_eq!(head.id, 0);
        let attrs: Vec<Attr> = iter(head.payload).collect();
        assert_eq!(attrs.len(), 3);
        assert_eq!(attrs[0].id, 3);
        assert_eq!(attrs[0].as_u32(), Some(0x11223344));
        assert_eq!(attrs[1].as_str(), Some("read"));
        assert_eq!(attrs[2].as_u32(), Some(1));
    }

    #[test]
    fn raw_fields_and_strings_have_distinct_termination_contracts() {
        let bytes = b"caf\xff\0tail";
        let mut b = BlobBuf::new();
        b.put_string_bytes(4, bytes)
            .msg_string_bytes("name", bytes)
            .msg_field(MsgType::String as u32, "copy", bytes)
            .msg_field(MsgType::String as u32, "no-nul", b"raw")
            .msg_field(42, "unknown", &[0x80, 0, 0xff])
            .put_u32(3, 7);
        let payload = b.into_payload();
        let attrs: Vec<_> = iter(&payload).collect();
        assert_eq!(attrs.len(), 6);
        assert_eq!(attrs[0].payload, b"caf\xff\0tail\0");
        assert_eq!(attrs[0].as_str(), None);
        let name = attrs[1].field().unwrap();
        assert_eq!(name.data, b"caf\xff\0");
        assert_eq!(name.as_bytes(), Some(&b"caf\xff"[..]));
        assert_eq!(name.as_str(), None);
        let copy = attrs[2].field().unwrap();
        assert_eq!(copy.data, bytes);
        assert_eq!(copy.as_bytes(), name.as_bytes());
        assert_eq!(copy.as_str(), None);
        assert_eq!(attrs[3].field().unwrap().as_bytes(), None);
        let unknown = attrs[4].field().unwrap();
        assert_eq!((unknown.ty, unknown.data), (42, &[0x80, 0, 0xff][..]));
        assert_eq!(attrs[5].as_u32(), Some(7));
    }

    #[test]
    fn blobmsg_field_layout_matches_libubox() {
        // blobmsg_add_u32(&b, "lines", 5): extended attr, type INT32, name "lines"
        let mut b = BlobBuf::new();
        b.msg_u32("lines", 5);
        let bytes = b.as_bytes().to_vec();
        // head(4) + attr hdr(4) + namelen(2) + "lines"(5) + NUL(1) -> pad to 8 + value 4 = 20
        assert_eq!(bytes.len(), 20);
        assert_eq!(&bytes[4..8], &[0x85, 0x00, 0x00, 0x10]);
        let field = fields(&bytes[4..]).next().unwrap();
        assert_eq!(field.name, "lines");
        assert_eq!(field.as_u32(), Some(5));
    }

    // libubox blob_for_each_attr() stops when blob_pad_len(pos) > rem
    // (blob.h:254-256): a trailing attribute whose padding is missing is
    // skipped by C, so it must be skipped here too, at every nesting level.
    #[test]
    fn iter_requires_the_padded_length_to_fit() {
        // one INT16-typed blobmsg field "a": hdr pad4(2+1+1)=4, payload 2:
        // raw_len = 4 + 4 + 2 = 10, pad_len = 12
        let mut v = Vec::new();
        let id_len: u32 = EXTENDED | (MsgType::Int16 as u32) << 24 | 10;
        v.extend_from_slice(&id_len.to_be_bytes());
        v.extend_from_slice(&1u16.to_be_bytes());
        v.extend_from_slice(b"a\0");
        v.extend_from_slice(&7u16.to_be_bytes());
        assert_eq!(v.len(), 10, "exactly raw_len bytes, no padding");
        assert_eq!(
            iter(&v).count(),
            0,
            "C sees rem=10 < pad_len=12 and yields nothing"
        );
        assert_eq!(fields(&v).count(), 0);
        // with the padding present both agree
        v.extend_from_slice(&[0, 0]);
        assert_eq!(iter(&v).count(), 1);
        assert_eq!(fields(&v).next().unwrap().as_u32(), Some(7));
    }

    #[test]
    fn nested_table_and_array() {
        let mut b = BlobBuf::new();
        let arr = b.msg_open_array("log");
        let t = b.msg_open_table("");
        b.msg_string("msg", "hello")
            .msg_u32("id", 7)
            .msg_u64("time", 1_700_000_000_123);
        b.msg_close(t);
        b.msg_close(arr);
        let bytes = b.as_bytes().to_vec();
        let log = fields(&bytes[4..]).next().unwrap();
        assert_eq!(log.name, "log");
        assert_eq!(log.ty, MsgType::Array as u32);
        let entry = log.children().next().unwrap();
        let mut names = Vec::new();
        for f in entry.children() {
            names.push(f.name.to_owned());
            if f.name == "time" {
                assert_eq!(f.as_u64(), Some(1_700_000_000_123));
            }
        }
        assert_eq!(names, ["msg", "id", "time"]);
    }
}
