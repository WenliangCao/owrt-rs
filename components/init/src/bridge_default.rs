//! Translate legacy bridge configuration in the ordinary UCI draft only.
//! The existing defaults runner owns committing it and starting networking.
use owrt_uci::{Context, Error, OptionValue, Ptr, Section, delta, ops};
use std::io;

fn has_scalar(section: &Section, key: &str, expected: &[u8]) -> bool {
    matches!(option(section, key), Some(OptionValue::Str(value)) if value.as_slice() == expected)
}

fn option<'a>(section: &'a Section, key: &str) -> Option<&'a OptionValue> {
    Some(&section.options[section.find_option(key)?].value)
}

fn values(value: Option<&OptionValue>) -> impl Iterator<Item = &[u8]> {
    match value {
        Some(OptionValue::Str(value)) => std::slice::from_ref(value),
        Some(OptionValue::List(values)) => values.as_slice(),
        None => &[],
    }
    .iter()
    .map(|value| value.as_slice())
}

enum Target {
    Device,
    KeepSelectedDevice,
    Interface(String),
}

struct Migration {
    section: String,
    ports: Vec<Vec<u8>>,
    target: Target,
}

fn plan(sections: &[Section]) -> owrt_uci::Result<Vec<Migration>> {
    let mut plans = Vec::new();
    for kind in ["device", "interface"] {
        for section in sections
            .iter()
            .filter(|section| section.ty == kind && has_scalar(section, "type", b"bridge"))
        {
            if kind == "device" && values(option(section, "ports")).any(|value| !value.is_empty()) {
                continue;
            }
            let ports: Vec<_> = values(option(section, "ifname"))
                .flat_map(|value| value.split(|b| matches!(b, b' ' | b'\t' | b'\n')))
                .filter(|port| !port.is_empty())
                .map(<[u8]>::to_vec)
                .collect();
            let target = if kind == "device" {
                if ports.is_empty() {
                    continue;
                }
                Target::Device
            } else {
                let name = format!("br-{}", section.name);
                // 25.12.7: netifd already uses an explicit device. With no
                // legacy ifname, only its redundant interface type is stale.
                // Compare the original value: whitespace is nonempty in the
                // shell predicate, even if it splits into zero ports.
                let no_ifname = match option(section, "ifname") {
                    None => true,
                    Some(OptionValue::Str(v)) => v.is_empty(),
                    Some(OptionValue::List(v)) => v.is_empty() || (v.len() == 1 && v[0].is_empty()),
                };
                if no_ifname
                    && matches!(option(section, "device"), Some(OptionValue::Str(v))
                    if !v.is_empty() && v.as_slice() != name.as_bytes())
                {
                    plans.push(Migration {
                        section: section.name.clone(),
                        ports,
                        target: Target::KeepSelectedDevice,
                    });
                    continue;
                }
                // Outside that unambiguous case retain the existing collision
                // guard: never replace an explicit device with another bridge.
                if sections.iter().any(|other| {
                    other.ty == "device" && values(option(other, "name")).any(|v| v == name.as_bytes())
                }) || option(section, "device").is_some_and(|value| {
                    !matches!(value, OptionValue::Str(value) if value.is_empty() || value.as_slice() == name.as_bytes())
                }) {
                    return Err(Error::Inval);
                }
                Target::Interface(name)
            };
            plans.push(Migration {
                section: section.name.clone(),
                ports,
                target,
            });
        }
    }
    Ok(plans)
}

fn update(
    ctx: &mut Context<'_>,
    section: &str,
    name: &str,
    value: Option<&[u8]>,
    list: bool,
) -> owrt_uci::Result<()> {
    let mut ptr = Ptr::default();
    let key = format!("network.{section}.{name}");
    ops::lookup_ptr(ctx, &mut ptr, Some(key.as_bytes()), false)?;
    match value {
        Some(value) => {
            ptr.value = Some(value.to_vec());
            if list {
                ops::add_list(ctx, &mut ptr, false)
            } else {
                ops::set(ctx, &mut ptr, false)
            }
        }
        None if ptr.o.is_some() => ops::delete(ctx, &mut ptr, false),
        None => Ok(()),
    }
}

fn migrate(ctx: &mut Context<'_>, offline: bool) -> owrt_uci::Result<()> {
    if offline {
        return Ok(());
    }
    let mut ptr = Ptr::default();
    match ops::lookup_ptr(ctx, &mut ptr, Some(b"network"), false) {
        Ok(()) => {}
        Err(Error::NotFound) => return Ok(()),
        Err(error) => return Err(error),
    }
    let package = ptr.p.ok_or(Error::NotFound)?;
    let plans = plan(&ctx.root[package].sections)?;
    if plans.is_empty() {
        return Ok(());
    }
    for entry in plans {
        match entry.target {
            Target::Device => {
                for port in &entry.ports {
                    update(ctx, &entry.section, "ports", Some(port), true)?;
                }
                update(ctx, &entry.section, "ifname", None, false)?;
            }
            Target::KeepSelectedDevice => {
                update(ctx, &entry.section, "type", None, false)?;
            }
            Target::Interface(name) => {
                let index = ops::add_section(ctx, package, "device", false)?;
                let device = ctx.root[package].sections[index].name.clone();
                update(ctx, &device, "name", Some(name.as_bytes()), false)?;
                update(ctx, &device, "type", Some(b"bridge"), false)?;
                for port in &entry.ports {
                    update(ctx, &device, "ports", Some(port), true)?;
                }
                update(ctx, &entry.section, "type", None, false)?;
                update(ctx, &entry.section, "ifname", None, false)?;
                update(ctx, &entry.section, "device", Some(name.as_bytes()), false)?;
            }
        }
    }
    delta::save(ctx, package)
}

pub fn run() -> io::Result<u8> {
    migrate(
        &mut Context::new(),
        std::env::var_os("IPKG_INSTROOT").is_some_and(|root| !root.is_empty()),
    )
    .map(|()| 0)
    .map_err(|error| io::Error::other(format!("network bridge defaults: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf, time::SystemTime};

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(body: &str) -> Self {
            let time = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root =
                std::env::temp_dir().join(format!("owrt-bridge-{}-{time}", std::process::id()));
            fs::create_dir(&root).unwrap();
            let fixture = Self(root);
            fs::create_dir(fixture.0.join("pending")).unwrap();
            fs::write(fixture.0.join("network"), body).unwrap();
            fixture
        }

        fn context(&self) -> Context<'static> {
            let mut ctx = Context::new();
            ctx.set_confdir(self.0.to_str().unwrap());
            ctx.set_conf2dir("");
            ctx.delta_path.clear();
            delta::set_savedir(&mut ctx, self.0.join("pending").to_str().unwrap());
            ctx
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn migrates_two_section_types_only_in_draft_preserves_order_and_replays() {
        let body = concat!(
            "config device sw\n option name br-sw\n option type bridge\n option ifname 'eth1 eth0 eth1'\n",
            "config interface lan\n option type bridge\n list ifname eth2\n list ifname eth3\n",
            "config interface guest\n option type bridge\n",
            "config device keep\n option name br-keep\n option type bridge\n option ifname eth9\n list ports eth5\n",
        );
        let fixture = Fixture::new(body);
        migrate(&mut fixture.context(), false).unwrap();
        let pending = fixture.0.join("pending/network");
        let draft = fs::read(&pending).unwrap();
        assert_eq!(fs::read_to_string(fixture.0.join("network")).unwrap(), body);
        let mut read = fixture.context();
        let mut ptr = Ptr::default();
        ops::lookup_ptr(&mut read, &mut ptr, Some(b"network"), false).unwrap();
        let sections = &read.root[ptr.p.unwrap()].sections;
        assert_eq!(sections.len(), 6);
        for (index, key, expected) in [
            (0, "ports", vec![b"eth1", b"eth0", b"eth1"]),
            (4, "ports", vec![b"eth2", b"eth3"]),
            (3, "ports", vec![b"eth5"]),
        ] {
            assert_eq!(
                values(option(&sections[index], key)).collect::<Vec<_>>(),
                expected
            );
        }
        assert!(has_scalar(&sections[1], "device", b"br-lan"));
        assert!(has_scalar(&sections[2], "device", b"br-guest"));
        assert!(has_scalar(&sections[3], "ifname", b"eth9"));
        assert!(option(&sections[5], "ports").is_none());
        migrate(&mut fixture.context(), false).unwrap();
        assert_eq!(fs::read(pending).unwrap(), draft);
    }

    #[test]
    fn explicit_device_without_ifname_only_drops_legacy_type() {
        for ifname in ["", " option ifname ''\n"] {
            let body = format!(
                "config interface lan\n option type bridge\n option device eth0.7\n{ifname}config device existing\n option name br-lan\n"
            );
            let fixture = Fixture::new(&body);
            migrate(&mut fixture.context(), false).unwrap();
            let pending = fixture.0.join("pending/network");
            let draft = fs::read(&pending).unwrap();
            assert_eq!(fs::read_to_string(fixture.0.join("network")).unwrap(), body);
            let mut ctx = fixture.context();
            let mut ptr = Ptr::default();
            ops::lookup_ptr(&mut ctx, &mut ptr, Some(b"network"), false).unwrap();
            let sections = &ctx.root[ptr.p.unwrap()].sections;
            assert_eq!(sections.len(), 2);
            assert!(has_scalar(&sections[0], "device", b"eth0.7"));
            assert!(option(&sections[0], "type").is_none());
            // UCI normalizes an empty scalar on import. The hook must not
            // emit any ifname change, regardless of its original spelling.
            assert!(!draft.windows(6).any(|s| s == b"ifname"));
            assert!(has_scalar(&sections[1], "name", b"br-lan"));
            migrate(&mut fixture.context(), false).unwrap();
            assert_eq!(fs::read(pending).unwrap(), draft);
        }
    }

    #[test]
    fn offline_or_collision_never_partially_stages() {
        for conflict in [
            "config device existing\n option name br-lan\n option type bridge\n",
            "config note irrelevant\n",
        ] {
            let existing = if conflict.starts_with("config note") {
                " option device custom\n option ifname eth1\n"
            } else {
                ""
            };
            let body = format!(
                "config device sw\n option type bridge\n option ifname eth0\nconfig interface lan\n option type bridge\n{existing}{conflict}"
            );
            let fixture = Fixture::new(&body);
            migrate(&mut fixture.context(), true).unwrap();
            assert!(matches!(
                migrate(&mut fixture.context(), false),
                Err(Error::Inval)
            ));
            assert!(!fixture.0.join("pending/network").exists());
            assert_eq!(fs::read_to_string(fixture.0.join("network")).unwrap(), body);
        }
    }
}
