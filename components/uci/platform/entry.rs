//! Only the libc startup ABI lives here; all CLI/business code is in the
//! forbid(unsafe_code) library. Preserve inherited SIGPIPE and avoid adding
//! the Rust runtime prologue to every one-shot command.
#![cfg_attr(not(test), no_main)]
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(not(test))]
#[no_mangle]
/// # Safety
/// libc calls this once with argc valid, terminated argument strings.
pub unsafe extern "C" fn main(argc: i32, argv: *const *const std::ffi::c_char) -> i32 {
    let args = (0..argc.max(0) as usize).map(|i| {
        // SAFETY: libc's entry contract supplies each terminated argument;
        // the slices are only used during this call, before main returns.
        unsafe { std::ffi::CStr::from_ptr(*argv.add(i)) }.to_bytes()
    });
    #[cfg(feature = "kmodloader")]
    if args.clone().next().is_some_and(owrt_uci::kmod::is_applet) {
        return owrt_uci::kmod::command(&args.collect::<Vec<_>>());
    }
    #[cfg(feature = "validation")]
    if args
        .clone()
        .next()
        .is_some_and(|p| p.rsplit(|&b| b == b'/').next() == Some(b"validate_data".as_slice()))
    {
        return owrt_uci::validate::command(&args.collect::<Vec<_>>());
    }
    owrt_uci::cli::run(args.map(<[u8]>::to_vec).collect())
}
