//! Keep board discovery and retry ordering while retiring the hotplug shell
//! wrapper. The selected /sbin/wifi applet still owns profile fallback.
use crate::wire::request;
use owrt_ubus::BlobBuf;
use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::Command;

fn run_if_ready(
    action: Option<&OsStr>,
    board_present: impl FnOnce() -> bool,
    discover: impl FnOnce(),
    retry: impl FnOnce() -> u8,
) -> u8 {
    if action != Some(OsStr::new("add")) || !board_present() {
        return 1;
    }
    discover();
    retry()
}

pub fn run() -> u8 {
    run_if_ready(
        std::env::var_os("ACTION").as_deref(),
        || Path::new("/etc/board.json").is_file(),
        || {
            // The upstream hook retries even if wifi config returns nonzero.
            if let Err(error) = Command::new("/sbin/wifi").arg("config").status() {
                eprintln!("10-wifi-detect: {error}");
            }
        },
        || match request("network.wireless", "retry", &BlobBuf::new()) {
            Ok(_) => 0,
            Err(error) => {
                eprintln!("10-wifi-detect: {error}");
                if error.kind() == io::ErrorKind::NotFound {
                    4
                } else {
                    1
                }
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn only_a_ready_add_discovers_then_retries() {
        for (action, board, want) in [("add", true, 4), ("add", false, 1), ("remove", true, 1)] {
            let calls = RefCell::new(Vec::new());
            let code = run_if_ready(
                Some(OsStr::new(action)),
                || board,
                || calls.borrow_mut().push("config"),
                || {
                    calls.borrow_mut().push("retry");
                    4
                },
            );
            assert_eq!(code, want);
            assert_eq!(
                calls.into_inner().as_slice(),
                if want == 4 {
                    &["config", "retry"][..]
                } else {
                    &[]
                }
            );
        }
    }
}
