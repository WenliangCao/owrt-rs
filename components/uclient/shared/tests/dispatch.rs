//! Smoke test the actual linked entry, not a second applet-name predicate.
#![forbid(unsafe_code)]

use std::os::unix::process::CommandExt;
use std::process::{Command, Output};

fn invoke(name: &str) -> Output {
    let binary = env!("CARGO_BIN_EXE_httpd-rs");
    let mut command = if let Some(qemu) = std::env::var_os("OWRT_UCLIENT_TEST_QEMU") {
        let mut qemu = Command::new(qemu);
        qemu.args(["-0", name, binary]);
        qemu
    } else {
        let mut command = Command::new(binary);
        command.arg0(name);
        command
    };
    command.env_clear().output().expect("launch shared ELF")
}

#[test]
fn command_paths_never_start_the_service_or_cgi() {
    for name in [
        "wget",
        "/usr/bin/wget",
        "uclient-fetch",
        "/bin/uclient-fetch",
    ] {
        let output = invoke(name);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert!(output
            .stderr
            .starts_with(format!("Usage: {name} [options]").as_bytes()));
    }
}

#[test]
fn ordinary_runtime_is_still_used_by_daemon_and_cgi_entries() {
    for name in ["/usr/sbin/uhttpd", "httpd-rs", "not-wget"] {
        let output = invoke(name);
        assert_eq!(output.status.code(), Some(64));
        assert!(output.stderr.starts_with(b"httpd-rs:"));
    }
    for name in ["cgi-upload", "cgi-download", "cgi-exec", "cgi-backup"] {
        let output = invoke(name);
        assert_eq!(output.status.code(), Some(255));
        assert!(output.stdout.starts_with(b"Status: "));
    }
}
