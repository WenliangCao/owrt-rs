//! The four installed applets share one short-lived, non-setuid process image.
#![forbid(unsafe_code)]

use std::os::unix::ffi::OsStrExt;

fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().collect();
    let bytes: Vec<_> = args.iter().map(|arg| arg.as_bytes()).collect();
    std::process::ExitCode::from(owrt_fstools::run(&bytes))
}
