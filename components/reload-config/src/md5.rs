//! BusyBox md5sum's 32 lower-case hex digits, without a heap allocation.
//! Hashing is shared with procd and rpcd; these are change tokens, not credentials.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Checksum([u8; 32]);

impl Checksum {
    pub(super) fn of(data: &[u8]) -> Self {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut hex = [0; 32];
        for (pair, byte) in hex
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(owrt_ubus::digest::md5(data))
        {
            *pair = [DIGITS[(byte >> 4) as usize], DIGITS[(byte & 15) as usize]];
        }
        Self(hex)
    }

    pub(super) fn parse(text: &[u8]) -> Option<Self> {
        let mut hex: [u8; 32] = text.try_into().ok()?;
        if !hex.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        hex.make_ascii_lowercase();
        Some(Self(hex))
    }

    pub(super) fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}
