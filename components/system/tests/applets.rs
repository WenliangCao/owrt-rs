//! Exercise the real argument and exit handling through installed names.

#![forbid(unsafe_code)]

use std::os::unix::process::CommandExt;
use std::process::{Command, Output};

fn run(name: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_system-rs"))
        .arg0(name)
        .args(args)
        .env_clear()
        .env("serverid", "192.0.2.1")
        .output()
        .expect("run installed applet")
}

#[test]
fn cli_name_is_the_only_selector() {
    let output = run("system-rs", &["ifup", "wan"]);
    assert_eq!(output.status.code(), Some(127));
    assert!(output.stdout.is_empty());
    let output = run("/sbin/ifstatus", &[]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout, b"Usage: /sbin/ifstatus <interface>\n");
    let output = run("/lib/netifd/dhcp-get-server.sh", &["bound"]);
    assert!(output.status.success());
    assert_eq!(output.stdout, b"192.0.2.1\n");
    let output = run("/lib/netifd/dhcp-get-server.sh", &["renew"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
}

#[test]
fn range_failures_preserve_the_base_projection() {
    let result = run("ipcalc.sh", &["255.255.255.255/32", "0", "1"]);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(result.stdout,b"IP=255.255.255.255\nNETMASK=255.255.255.255\nNETWORK=255.255.255.255\nPREFIX=32\nCOUNT=1\n");
    assert_eq!(result.stderr, b"network (255.255.255.255/32) too small\n");
    let pair = run(
        "ipcalc.sh",
        &["-x", "192.0.2.0", "255.255.255.254", "0", "20"],
    );
    assert!(pair.status.success());
    assert_eq!(pair.stdout,b"IP=c0000200\nNETMASK=fffffffe\nNETWORK=c0000200\nPREFIX=31\nCOUNT=2\nSTART=c0000201\nEND=c0000201\n");
    let full = run("ipcalc.sh", &["-d", "1.2.3.4/0", "1", "4294967295"]);
    assert!(full.status.success());
    assert_eq!(full.stdout,b"IP=16909060\nNETMASK=0\nBROADCAST=4294967295\nNETWORK=0\nPREFIX=0\nCOUNT=4294967296\nSTART=1\nEND=4294967294\n");
    assert_eq!(
        full.stderr,
        b"warning: address 16909060 inside range 1..4294967294\n"
    );
}

#[test]
fn invalid_text_and_huge_lease_numbers_fail_without_panicking() {
    use std::os::unix::ffi::OsStrExt;
    let result = Command::new(env!("CARGO_BIN_EXE_system-rs"))
        .arg0("ipcalc.sh")
        .arg(std::ffi::OsStr::from_bytes(b"\xff"))
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    let result = run("ipcalc.sh", &["1.2.3.4/24", "1", "9999999999999999999999"]);
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.ends_with(b"COUNT=256\n"));
    assert!(result.stderr.starts_with(b"Out of range"));
}
