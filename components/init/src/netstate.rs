//! Runtime network state from the legacy 00-netstate hook, never a commit.
use owrt_uci::{Context, Error, Ptr, delta, ops};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

fn tuples<'a>(interface: &str, device: &'a [u8]) -> impl Iterator<Item = (String, &'a [u8])> {
    [
        Some((format!("network.{interface}.up"), b"1".as_slice())),
        (!device.is_empty()).then(|| (format!("network.{interface}.ifname"), device)),
    ]
    .into_iter()
    .flatten()
}

fn context(config: Option<&str>, state: &str) -> Context<'static> {
    let mut ctx = Context::new();
    if let Some(path) = config.filter(|path| !path.is_empty()) {
        ctx.set_confdir(path);
    }
    delta::set_savedir(&mut ctx, state);
    ctx
}

fn toggle(config: Option<&str>, state: &str, key: &str, value: &[u8]) -> owrt_uci::Result<()> {
    // Match the two independent CLI transactions, including attempting the
    // set after a failed revert and reading a fresh package each time.
    let mut before = context(config, state);
    let mut ptr = Ptr::default();
    match ops::lookup_ptr(&mut before, &mut ptr, Some(key.as_bytes()), false) {
        Ok(()) => {
            let _ = delta::revert(&mut before, &mut ptr);
        }
        Err(error) => eprintln!("uci: {error}"),
    }
    let mut after = context(config, state);
    let mut ptr = Ptr::default();
    let tuple = [key.as_bytes(), b"=", value].concat();
    ops::lookup_ptr(&mut after, &mut ptr, Some(&tuple), false)?;
    ops::set(&mut after, &mut ptr, false)?;
    delta::save(&mut after, ptr.p.ok_or(Error::Inval)?)
}

pub fn run() -> u8 {
    if std::env::var_os("ACTION").as_deref() != Some(OsStr::new("ifup")) {
        return 1;
    }
    let Ok(interface) = std::env::var("INTERFACE") else {
        return 1;
    };
    if interface.is_empty()
        || !interface
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return 1;
    }
    let device = std::env::var_os("DEVICE").unwrap_or_default();
    let config = std::env::var("UCI_CONFIG_DIR").ok();
    let mut result = 0;
    for (key, value) in tuples(&interface, device.as_bytes()) {
        result = match toggle(config.as_deref(), "/var/state", &key, value) {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("uci: {error}");
                1
            }
        };
    }
    if device.is_empty() { 1 } else { result }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_state_fields_are_written_in_original_order() {
        assert_eq!(
            tuples("lan", b"br-lan").collect::<Vec<_>>(),
            [
                (String::from("network.lan.up"), b"1".as_slice()),
                (String::from("network.lan.ifname"), b"br-lan".as_slice()),
            ]
        );
        assert_eq!(tuples("wan", b"").count(), 1);
    }
    #[test]
    fn state_replacement_keeps_base_uci_and_does_not_accumulate_old_values() {
        let root = std::env::temp_dir().join(format!("owrt-netstate-{}", std::process::id()));
        let _cleanup = ScopedDir::new(root.clone());
        let conf = root.join("config");
        let state = root.join("state");
        std::fs::create_dir(&conf).unwrap();
        std::fs::create_dir(&state).unwrap();
        let base = "config interface 'lan'\n\toption proto 'static'\n";
        std::fs::write(conf.join("network"), base).unwrap();
        for device in [b"br-before".as_slice(), b"br-after".as_slice()] {
            for (key, value) in tuples("lan", device) {
                toggle(conf.to_str(), state.to_str().unwrap(), &key, value).unwrap();
            }
        }
        let deltas = std::fs::read_to_string(state.join("network")).unwrap();
        assert_eq!(deltas.matches("network.lan.up").count(), 1);
        assert_eq!(deltas.matches("network.lan.ifname").count(), 1);
        assert!(deltas.contains("br-after") && !deltas.contains("br-before"));
        assert_eq!(std::fs::read_to_string(conf.join("network")).unwrap(), base);
    }

    struct ScopedDir(std::path::PathBuf);

    impl ScopedDir {
        fn new(path: std::path::PathBuf) -> Self {
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for ScopedDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
