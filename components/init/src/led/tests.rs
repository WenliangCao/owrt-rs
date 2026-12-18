//! Hermetic checks use regular files only. They do not stand in for LED
//! drivers, trigger installation or the AX3000T device tree.
use super::*;
use owrt_uci::{Opt, OptionValue};
use std::os::unix::fs::DirBuilderExt;

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn section(id: &str, fields: &[(&str, &str)]) -> Section {
    let mut s = Section {
        name: "status".into(),
        ty: "led".into(),
        anonymous: false,
        options: vec![Opt {
            name: "sysfs".into(),
            value: OptionValue::Str(id.into()),
        }],
    };
    for &(key, value) in fields {
        s.options.push(Opt {
            name: key.into(),
            value: OptionValue::Str(value.into()),
        });
    }
    s
}

#[test]
fn configure_save_restore_and_boot_indication() -> io::Result<()> {
    let tmp = std::env::temp_dir().join(format!("owrt-led-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&tmp)?;
    let tmp = Fixture(tmp);
    let root = tmp.0.join("leds");
    let tree = tmp.0.join("tree");
    let state = tmp.0.join("state");
    let first = root.join("red:status");
    let next = root.join("blue:lan-1");
    for led in [&first, &next] {
        fs::create_dir_all(led)?;
        fs::write(led.join("brightness"), "12\n")?;
        fs::write(led.join("max_brightness"), "255\n")?;
        fs::write(led.join("trigger"), "none [timer] heartbeat\n")?;
        fs::write(led.join("invert"), "0\n")?;
    }
    fs::write(first.join("multi_index"), "red green blue\n")?;
    fs::write(first.join("multi_intensity"), "8 9 10\n")?;
    let entries = [
        section(
            "red:status",
            &[
                ("default", "1"),
                ("trigger", "heartbeat"),
                ("inverted", "yes"),
                ("color_red", "511"),
            ],
        ),
        section("blue:lan-1", &[]),
    ];
    apply(&root, &state, &entries, Some("red:status"), vec![])?;
    assert_eq!(read(&first.join("brightness"))?, "255");
    assert_eq!(read(&first.join("trigger"))?, "heartbeat");
    assert_eq!(read(&first.join("invert"))?, "1");
    assert_eq!(read(&first.join("multi_intensity"))?, "255 0 0");
    assert_eq!(read(&next.join("brightness"))?, "12");
    assert_eq!(read(&state)?, "red:status timer 12 8:9:10");
    let saved = Snapshot::parse(&read(&state)?)?;
    apply(&root, &state, &[], None, vec![saved])?;
    assert!(!state.try_exists()?);
    assert_eq!(read(&first.join("brightness"))?, "12");
    assert_eq!(read(&first.join("trigger"))?, "timer");
    assert_eq!(read(&first.join("multi_intensity"))?, "8 9 10");

    let aliases = tree.join("aliases");
    let boot = tree.join("one");
    let running = tree.join("two");
    for path in [&aliases, &boot, &running] {
        fs::create_dir_all(path)?;
    }
    fs::write(aliases.join("led-boot"), b"/one\0")?;
    fs::write(aliases.join("led-running"), b"/two\0")?;
    fs::write(boot.join("label"), b"red:status\0")?;
    fs::write(boot.join("linux,default-trigger"), b"heartbeat\0")?;
    fs::write(running.join("function"), b"lan\0")?;
    fs::write(running.join("color"), 3_u32.to_be_bytes())?;
    fs::write(running.join("function-enumerator"), 1_u32.to_be_bytes())?;
    for_all(&root, true)?;
    assert_eq!(read(&next.join("trigger"))?, "timer");
    dt::done(&tree, &root)?;
    assert_eq!(read(&first.join("trigger"))?, "heartbeat");
    assert_eq!(read(&first.join("brightness"))?, "0");
    assert_eq!(read(&next.join("trigger"))?, "none");
    assert_eq!(read(&next.join("brightness"))?, "255");
    Ok(())
}
