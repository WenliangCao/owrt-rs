//! Size-only counterfactual: a second, fully functional executable.
#![forbid(unsafe_code)]
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;

fn main() -> ExitCode {
    let argv: Vec<_> = std::env::args_os().collect();
    let words: Vec<_> = argv.iter().map(|arg| arg.as_bytes()).collect();
    ExitCode::from(owrt_uci::validate::command(&words) as u8)
}
