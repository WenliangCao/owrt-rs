//! The fixed libc entry preserves inherited SIGPIPE and closed output
//! descriptors (the std startup prologue may reopen a closed fd on /dev/null).
#![cfg_attr(not(test), no_main)]
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

#[cfg(not(test))]
mod startup {
    use owrt_entropy::Health;
    use owrt_platform::process_owner::unblock_entropy_signals;
    use owrt_platform::unix::{ignore_signal, set_signal_handler};
    use std::ffi::{CStr, c_char};

    unsafe extern "C" {
        fn owrt_jitter(out: *mut u8) -> i32;
        fn _exit(status: i32) -> !;
        fn alarm(seconds: u32) -> u32;
    }

    extern "C" fn stop(sig: i32) {
        // SAFETY: _exit is async-signal-safe. No callbacks, data access,
        // heap, locks or unwinding. Kernel owns final fd and memory teardown.
        unsafe { _exit(if sig == 14 { 124 } else { 0 }) }
    }

    fn signals() -> std::io::Result<()> {
        ignore_signal(13)?;
        for number in [2, 15, 14] {
            // SAFETY: stop is a fixed, async-signal-safe raw exit syscall.
            unsafe { set_signal_handler(number, stop)? };
        }
        // SAFETY: the single-thread, dedicated urngd entry owns these three
        // dispositions. Only these signals are unblocked, after installation.
        unsafe { unblock_entropy_signals() }
    }

    fn gather(out: &mut [u8; 64]) -> Result<(), Health> {
        // SAFETY: this dedicated, single-thread, non-reentrant process owns
        // SIGALRM. The adapter has no aliases, callbacks or retained state.
        // It writes at most 64 bytes through this exclusive, initialized
        // borrow, validates the final health latch, and destroys its context
        // before returning. A stuck upstream loop terminates, never credits.
        let result = unsafe {
            alarm(10);
            let result = owrt_jitter(out.as_mut_ptr());
            alarm(0);
            result
        };
        match result {
            0 => Ok(()),
            -1 => Err(Health::Allocation),
            -2 => Err(Health::Read),
            code => Err(Health::Initialization(code)),
        }
    }

    #[unsafe(no_mangle)]
    /// # Safety
    /// libc supplies argc valid pointers to terminated strings for this call.
    pub unsafe extern "C" fn main(argc: i32, argv: *const *const c_char) -> i32 {
        let args = (0..argc.max(0) as usize).map(|i| {
            // SAFETY: guaranteed by libc above. No slices outlive main.
            unsafe { CStr::from_ptr(*argv.add(i)) }.to_bytes()
        });
        #[cfg(feature = "shared-uci")]
        if args
            .clone()
            .next()
            .is_some_and(|p| p.rsplit(|&b| b == b'/').next() == Some(b"uci"))
        {
            owrt_uci::cli::run(args.map(<[u8]>::to_vec).collect());
        }
        owrt_entropy::run(args, signals, gather)
    }
}
