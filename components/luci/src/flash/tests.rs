use super::*;
fn test_out(code: i64) -> Output {
    Output {
        code,
        stdout: String::new(),
        stderr: String::new(),
    }
}
#[test]
fn image_policy_exhausts_storage_validation_and_flag_combinations() {
    for bits in 0..2048_u32 {
        let [
            valid,
            allow_force,
            allow_keep,
            failed,
            large,
            overlay,
            keep,
            force,
            skip,
            pkgs,
            unknown,
        ] = std::array::from_fn(|i| bits & (1 << i) != 0);
        let layout = Layout {
            reset: overlay,
            platform: true,
            bytes: if unknown { 0 } else { 64 },
            blocks: vec![],
        };
        let flags = object([
            ("valid", Json::Bool(valid)),
            ("forceable", Json::Bool(allow_force)),
            ("allow_backup", Json::Bool(allow_keep)),
        ]);
        let verdict = Verdict::from_reply(
            &flags,
            test_out(i64::from(failed)),
            &layout,
            if large { 65 } else { 64 },
        )
        .unwrap();
        let expected_force = !valid || failed || (large && !unknown);
        let accept = (!expected_force || allow_force)
            && force == expected_force
            && if keep {
                allow_keep && (!skip || overlay)
            } else {
                !skip && !pkgs
            };
        let args = verdict.args(keep, force, skip, pkgs);
        assert_eq!(args.is_ok(), accept, "mask={bits}");
        if let Ok(args) = args {
            assert_eq!(args.last(), Some(&"/tmp/firmware.bin"));
            assert_eq!(args.contains(&"-n"), !keep);
            assert_eq!(args.contains(&"--force"), force);
            assert_eq!(args.contains(&"-u"), skip);
            assert_eq!(args.contains(&"-k"), pkgs);
        }
    }
    assert!(Verdict::from_reply(&Json::Null, test_out(0), &Layout::default(), 0).is_err());
    let broken = object([
        ("valid", Json::Bool(false)),
        ("forcable", Json::Bool(true)),
        ("allow_backup", Json::Bool(false)),
    ]);
    assert!(Verdict::from_reply(&broken, test_out(1), &Layout::default(), 1).is_err());
}
