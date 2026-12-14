//! Exercise the built command, including both file descriptors and paths.
use std::fs;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::process::{Command, Output, Stdio};

fn fwtool(args: &[&str], data: &[u8]) -> Output {
    let mut proc = Command::new(env!("CARGO_BIN_EXE_fwtool"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    proc.stdin.take().unwrap().write_all(data).unwrap();
    proc.wait_with_output().unwrap()
}

#[test]
fn attach_stream_and_truncate_only_after_delivery() {
    let dir = std::env::temp_dir().join(format!("fwtool-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("image");
    let alias = dir.join("alias");
    let image = path.to_str().unwrap();
    let hard = alias.to_str().unwrap();
    let base: Vec<u8> = (0..131_067).map(|n| n as u8).collect();
    let meta = b"{\"version\":1}\0\xff";
    fs::write(&path, &base).unwrap();
    fs::hard_link(&path, &alias).unwrap();
    let inode = path.metadata().unwrap().ino();
    assert!(fwtool(&["-I", "-", image], meta).status.success());
    let annotated = fs::read(&path).unwrap();
    assert!(fwtool(&["-S", "-", image], b"opaque").status.success());
    let signed = fs::read(&path).unwrap();
    let result = fwtool(&["-T", "-s", "/dev/null", "-"], &signed);
    assert!(result.status.success());
    assert_eq!(result.stdout, annotated);
    assert_eq!(fwtool(&["-i", "-", image], &[]).stdout, meta);
    for args in [["-ti", "/dev/full", image], ["-ts", hard, image]] {
        assert_eq!(fwtool(&args, &[]).status.code(), Some(1));
        assert_eq!(fs::read(&path).unwrap(), signed);
    }
    let result = fwtool(&["-ti", "-", hard], &[]);
    assert!(result.status.success());
    assert_eq!(result.stdout, meta);
    assert_eq!(path.metadata().unwrap().ino(), inode);
    assert_eq!(fs::read(&path).unwrap(), base);
    fs::remove_dir_all(dir).unwrap();
}
