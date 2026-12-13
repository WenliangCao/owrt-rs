//! Entry-point smoke tests. The SDK ELF is checked separately under QEMU;
//! nested cross-architecture exec would require binfmt_misc on the host.
#![cfg(target_arch = "x86_64")]
#![forbid(unsafe_code)]
use std::process::Command;

#[test]
fn help_and_preflight_never_start_the_transport() {
    let executable = env!("CARGO_BIN_EXE_udhcpc-rs");
    let help = Command::new(executable).arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("/usr/share/udhcpc/default.script")
    );
    for args in [
        &["-f"][..],
        &["-ieth0.7", "--client-port=6768"],
        &["-ieth0.7", "-O255"],
        &["-ieth0.7", "-r", "invalid"],
    ] {
        let result = Command::new(executable).args(args).output().unwrap();
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        assert!(
            !String::from_utf8(result.stderr)
                .unwrap()
                .contains("started")
        );
    }
}
