//! libc text operations; no pointer escapes. Only crypt has shared output.
use std::ffi::{c_char, CStr};
use std::sync::Mutex;
#[cfg_attr(target_env = "gnu", link(name = "crypt"))]
unsafe extern "C" {
    fn crypt(key: *const c_char, salt: *const c_char) -> *mut c_char;
}
static CRYPT: Mutex<()> = Mutex::new(());
pub fn with_crypt(key: &CStr, salt: &CStr, compare: impl FnOnce(&[u8]) -> bool) -> bool {
    let _guard = CRYPT
        .lock()
        .expect("crypt comparison panicked while holding libc output");
    // SAFETY: terminated inputs live across crypt; its global buffer stays
    // locked until the borrowed comparison finishes. No result pointer escapes.
    let result = unsafe { crypt(key.as_ptr(), salt.as_ptr()) };
    if result.is_null() {
        return false;
    }
    // SAFETY: successful crypt output is terminated and held under CRYPT.
    compare(unsafe { CStr::from_ptr(result) }.to_bytes())
}

unsafe extern "C" {
    fn strtod(text: *const c_char, end: *mut *mut c_char) -> f64;
}

/// Parse a numeric prefix with the target libc's floating-point language
/// (including hexadecimal floats and infinities). The offset is measured in
/// input bytes. No conversion or an embedded NUL yields None.
pub fn float_prefix(bytes: &[u8]) -> Option<(f64, usize)> {
    // The usual rule argument or configuration number fits on the stack.
    // Longer strings must not be truncated or treated as a different number.
    let mut small = [0; 96];
    let long;
    let input = if bytes.len() < small.len() {
        small[..bytes.len()].copy_from_slice(bytes);
        CStr::from_bytes_with_nul(&small[..=bytes.len()]).ok()?
    } else {
        long = std::ffi::CString::new(bytes).ok()?;
        &long
    };
    let mut end = std::ptr::null_mut();
    // SAFETY: input is a live terminated C string. strtod writes one
    // pointer to end, into that string or its terminating byte. No input
    // is mutated and only the checked numeric offset leaves this function.
    let number = unsafe { strtod(input.as_ptr(), &mut end) };
    let consumed = (end as usize).checked_sub(input.as_ptr() as usize)?;
    (consumed > 0 && consumed <= bytes.len()).then_some((number, consumed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_endpoints_use_bytes_including_the_stack_heap_boundary() {
        for n in [0, 1, 90, 91, 94, 95, 96, 512] {
            let text = format!("{}0x1p3!", " ".repeat(n));
            assert_eq!(float_prefix(text.as_bytes()), Some((8.0, n + 5)));
            let text = format!("{}1\0x", " ".repeat(n));
            assert_eq!(float_prefix(text.as_bytes()), None);
        }
        assert_eq!(float_prefix(b""), None);
        assert_eq!(float_prefix(b"no"), None);
    }
}
