//! One-shot Linux argv adapter. No business code sees a process pointer.
#![cfg_attr(not(test), no_main)]
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

#[cfg(not(test))]
mod argv;

#[cfg(not(test))]
#[unsafe(no_mangle)]
/// # Safety
/// The Linux C runtime supplies argc valid, separate, writable terminated
/// argument strings at single-threaded startup. Do not call from Rust.
pub unsafe extern "C" fn main(argc: i32, argv: *mut *mut std::ffi::c_char) -> i32 {
    // SAFETY: called once before any other access to argv.
    unsafe { argv::fetch(argc, argv) }
}
