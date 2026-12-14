//! Optional Linux multi-call executable. The pre-runtime adapter needs
//! access to the original writable argv to erase downloader credentials.
//! All other entries retain rustc's *ordinary* main/startup, std::env,
//! signal handling, thread runtime and HTTP/CGI dispatch.
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

#[path = "../../platform/argv.rs"]
mod argv;

use std::ffi::{c_char, CStr};

unsafe extern "C" {
    // The pinned Linux rustc emits a two-argument C ABI main. The linker
    // maps this reference to that entry, not to our Rust fn main directly.
    fn __real_main(argc: i32, argv: *mut *mut c_char) -> i32;
}

/// # Safety
/// Called only at Linux C process startup. The kernel supplies argc separate
/// writable NUL-terminated strings. No concurrent reader or Rust runtime yet.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn __wrap_main(argc: i32, argv: *mut *mut c_char) -> i32 {
    if argc > 0 {
        // SAFETY: argv[0] exists by the entry contract. This short borrow
        // ends before the callee takes over the process argument array.
        let name = unsafe { CStr::from_ptr(*argv) }.to_bytes();
        let base = name.rsplit(|&b| b == b'/').next().unwrap_or_default();
        if matches!(base, b"uclient-fetch" | b"wget") {
            // SAFETY: forward the untouched startup storage exactly once.
            return unsafe { argv::fetch(argc, argv) };
        }
    }
    // SAFETY: exactly the same arguments, once, without mutating storage.
    unsafe { __real_main(argc, argv) }
}

fn main() {
    owrt_http_suite::main();
}
