//! libc-compatible text/regex operations, with no pointer escaping.
pub use crate::clock::local_epoch;
use std::ffi::CString;

extern "C" {
    fn regcomp(preg: *mut u8, pattern: *const u8, cflags: i32) -> i32;
    fn regexec(
        preg: *const u8,
        string: *const u8,
        nmatch: usize,
        pmatch: *mut u8,
        eflags: i32,
    ) -> i32;
    fn regfree(preg: *mut u8);
}

const REG_EXTENDED: i32 = 1;
const REG_NOSUB: i32 = 1 << 3;
/// `regex_t` is opaque and its size differs per libc: glibc 64 bytes,
/// musl 64 bytes (aarch64). 256 over-allocates safely because only the
/// library writes into it. The wrapper forces the ALIGNMENT the real
/// struct has (pointers inside -> 8): a bare [u8; N] is align-1, and
/// handing that to code that loads 8-byte fields is UB on paper even
/// where aarch64 tolerates the load. (R73 hygiene.)
const REGEX_T_SIZE: usize = 256;

#[repr(C, align(8))]
struct RegexStorage([u8; REGEX_T_SIZE]);

/// `eq_regex_cmp()`. Plain equality, or POSIX extended regex through the
/// platform's own regcomp/regexec -- the same implementation the C calls, so
/// there is no second regex dialect to keep in step. A pattern that fails to
/// compile is false, exactly as in the C.
pub fn regex_matches(s: &str, pattern: &str) -> bool {
    regex_matches_bytes(s.as_bytes(), pattern.as_bytes())
}

/// The same POSIX operation on byte-valued UCI data. A caller constructing
/// an anchored pattern can transfer its allocation directly.
pub fn regex_matches_bytes(s: &[u8], pattern: impl Into<Vec<u8>>) -> bool {
    let (Ok(cpat), Ok(cs)) = (CString::new(pattern), CString::new(s)) else {
        return false;
    };
    let mut reg = RegexStorage([0u8; REGEX_T_SIZE]);
    // SAFETY: `reg` is a zeroed, 8-aligned buffer at least as large as
    // regex_t on this platform, and `cpat` is a NUL-terminated string that
    // outlives the call.
    if unsafe {
        regcomp(
            reg.0.as_mut_ptr(),
            cpat.as_ptr().cast(),
            REG_EXTENDED | REG_NOSUB,
        )
    } != 0
    {
        return false;
    }
    // SAFETY: `reg` was successfully compiled above; nmatch 0 with a null
    // pmatch is what REG_NOSUB expects.
    let hit = unsafe {
        regexec(
            reg.0.as_ptr(),
            cs.as_ptr().cast(),
            0,
            std::ptr::null_mut(),
            0,
        ) == 0
    };
    // SAFETY: frees the compiled regex exactly once.
    unsafe { regfree(reg.0.as_mut_ptr()) };
    hit
}

unsafe extern "C" {
    fn openlog(ident: *const std::ffi::c_char, option: i32, facility: i32);
    fn syslog(priority: i32, format: *const std::ffi::c_char, ...);
    fn closelog();
    fn if_nametoindex(name: *const std::ffi::c_char) -> u32;
}
pub fn open_procd_log() {
    open_daemon_log(c"procd");
}

/// Set the process-wide daemon syslog identity at entry to a CLI or daemon.
pub fn open_daemon_log(ident: &'static std::ffi::CStr) {
    // SAFETY: libc can retain this static NUL-terminated identifier for
    // the lifetime of the process. LOG_DAEMON is 3 << 3 on Linux.
    unsafe { openlog(ident.as_ptr(), 0, 3 << 3) }
}
pub fn syslog_line(priority: i32, line: &std::ffi::CStr) {
    // SAFETY: format and message are terminated and live for the call.
    unsafe {
        syslog(priority, c"%s".as_ptr(), line.as_ptr());
    }
}
pub fn syslog_instance(
    ident: &std::ffi::CStr,
    facility: i32,
    priority: i32,
    line: &std::ffi::CStr,
) {
    // SAFETY: ident remains live until closelog and the static restore, so
    // openlog never retains a dangling caller pointer after this function.
    unsafe {
        openlog(ident.as_ptr(), 0, facility);
        syslog(priority, c"%s".as_ptr(), line.as_ptr());
        closelog();
        openlog(c"procd".as_ptr(), 0, 24);
    }
}
pub fn interface_index(name: &str) -> u32 {
    let Ok(name) = CString::new(name) else {
        return 0;
    };
    // SAFETY: terminated caller-owned name; scalar result does not borrow it.
    unsafe { if_nametoindex(name.as_ptr()) }
}
