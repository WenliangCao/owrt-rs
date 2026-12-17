//! Convert the old slash-delimited dnsmasq binding into UCI ipset sections.
//! This is a package configuration migration; it never loads any rules.
use owrt_uci::{Context, Error, OptionValue, Ptr, Section, file, ops};
use std::io;

pub const ACTION: &str = "--dnsmasq-ipset-default";
const KEY: &[u8] = b"dhcp.@dnsmasq[0].ipset";

#[derive(Debug, PartialEq, Eq)]
struct Binding<'a> {
    domains: Vec<&'a [u8]>,
    names: Vec<&'a [u8]>,
}

impl<'a> Binding<'a> {
    fn parse(value: &'a [u8]) -> owrt_uci::Result<Self> {
        let value = value.strip_prefix(b"/").ok_or(Error::Inval)?;
        let split = value.iter().rposition(|b| *b == b'/').ok_or(Error::Inval)?;
        let (domains, names) = value.split_at(split);
        let tokens = |token: &&[u8]| {
            !token.is_empty()
                && token
                    .iter()
                    .all(|b| !b.is_ascii_whitespace() && !b.is_ascii_control())
        };
        let domains: Vec<_> = domains.split(|b| *b == b'/').collect();
        let names: Vec<_> = names[1..].split(|b| *b == b',').collect();
        if !domains.iter().all(tokens) || !names.iter().all(tokens) {
            return Err(Error::Inval);
        }
        Ok(Self { domains, names })
    }

    fn is_existing(&self, section: &Section) -> bool {
        section.ty == "ipset"
            && section.options.len() == 2
            && list_is(section, "name", &self.names)
            && list_is(section, "domain", &self.domains)
    }
}

fn list_is(section: &Section, key: &str, values: &[&[u8]]) -> bool {
    section.find_option(key).is_some_and(|index| {
        matches!(
            &section.options[index].value,
            OptionValue::List(items) if items.iter().map(|b| b.as_slice()).eq(values.iter().copied())
        )
    })
}

fn existing_values(value: &OptionValue) -> owrt_uci::Result<(Vec<Binding<'_>>, bool)> {
    match value {
        OptionValue::List(items) => {
            if items.iter().all(|item| item.is_empty()) {
                return Ok((Vec::new(), false));
            }
            items
                .iter()
                .map(|item| Binding::parse(item.as_slice()))
                .collect::<owrt_uci::Result<Vec<_>>>()
                .map(|items| (items, false))
        }
        OptionValue::Str(bytes) => bytes
            .split(|b| b.is_ascii_whitespace())
            .filter(|item| !item.is_empty())
            .map(Binding::parse)
            .collect::<owrt_uci::Result<Vec<_>>>()
            .map(|items| (items, true)),
    }
}

fn migrate(ctx: &mut Context<'_>) -> owrt_uci::Result<bool> {
    let mut previous = Ptr::default();
    match ops::lookup_ptr(ctx, &mut previous, Some(KEY), true) {
        Ok(()) => {}
        Err(Error::NotFound) => return Ok(false),
        Err(error) => return Err(error),
    }
    let (Some(package), Some(section), Some(option)) = (previous.p, previous.s, previous.o) else {
        return Ok(false);
    };
    let (bindings, scalar) =
        existing_values(&ctx.root[package].sections[section].options[option].value)?;
    if bindings.is_empty() {
        return Ok(false);
    }
    // Validate the entire source before changing UCI. Copy only rules that
    // need insertion so no borrow of the package survives into mutations.
    let new: Vec<_> = bindings
        .into_iter()
        .filter(|rule| {
            !scalar
                || !ctx.root[package]
                    .sections
                    .iter()
                    .any(|entry| rule.is_existing(entry))
        })
        .map(|rule| {
            (
                rule.names
                    .into_iter()
                    .map(<[u8]>::to_vec)
                    .collect::<Vec<_>>(),
                rule.domains
                    .into_iter()
                    .map(<[u8]>::to_vec)
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    for (names, domains) in new {
        let index = ops::add_section(ctx, package, "ipset", false)?;
        let section = ctx.root[package].sections[index].name.clone();
        for (key, values) in [("name", names), ("domain", domains)] {
            for value in values {
                let mut ptr = Ptr {
                    p: Some(package),
                    section: Some(section.clone()),
                    option: Some(key.to_owned()),
                    value: Some(value),
                    ..Default::default()
                };
                ops::add_list(ctx, &mut ptr, false)?;
            }
        }
    }
    // Remove the complete migrated option only after all replacement
    // sections are present in memory. Scalar inputs used to survive
    // del_list and could be converted again at the next upgrade.
    ops::delete(ctx, &mut previous, false)?;
    file::commit(ctx, package, false)?;
    Ok(true)
}

pub fn run() -> io::Result<u8> {
    migrate(&mut Context::new())
        .map(|_| 0)
        .map_err(|error| io::Error::other(format!("dnsmasq ipset defaults: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_uci::delta;
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn new(body: &str) -> Self {
            let time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir()
                .join(format!("owrt-ipset-default-{}-{time}", std::process::id()));
            fs::create_dir(&root).unwrap();
            let fixture = Self(root);
            fs::create_dir(fixture.0.join("config")).unwrap();
            fs::create_dir(fixture.0.join("pending")).unwrap();
            fs::write(fixture.config(), body).unwrap();
            fixture
        }

        fn config(&self) -> PathBuf {
            self.0.join("config/dhcp")
        }

        fn context(&self) -> Context<'static> {
            let mut ctx = Context::new();
            ctx.set_confdir(self.0.join("config").to_str().unwrap());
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
    fn list_order_and_duplicates_survive_the_old_option_replacement() {
        let f = Fixture::new(concat!(
            "config dnsmasq 'a'\n",
            " list ipset '/example.com/a.example/set1,set2'\n",
            " list ipset '/example.com/a.example/set1,set2'\n",
            "config ipset 'existing'\n list name 'keep'\n",
        ));
        assert!(migrate(&mut f.context()).unwrap());
        let mut ctx = f.context();
        let package = file::load(&mut ctx, "dhcp").unwrap();
        let config = &ctx.root[package].sections;
        assert!(config[0].find_option("ipset").is_none());
        assert_eq!(config[1].name, "existing");
        assert_eq!(config.len(), 4);
        for section in &config[2..] {
            assert!(list_is(section, "name", &[b"set1", b"set2"]));
            assert!(list_is(section, "domain", &[b"example.com", b"a.example"]));
        }
        assert!(!migrate(&mut f.context()).unwrap());
    }

    #[test]
    fn scalar_reuses_an_identical_existing_rule_and_malformed_input_is_not_consumed() {
        let f = Fixture::new(concat!(
            "config dnsmasq 'a'\n option ipset '/example.com/set1'\n",
            "config ipset 'same'\n list name 'set1'\n list domain 'example.com'\n",
        ));
        assert!(migrate(&mut f.context()).unwrap());
        let mut ctx = f.context();
        let package = file::load(&mut ctx, "dhcp").unwrap();
        assert_eq!(ctx.root[package].sections.len(), 2);
        assert!(ctx.root[package].sections[0].find_option("ipset").is_none());

        for bad in ["single", "/example.com//set1", "/example.com/set1,,set2"] {
            let body = format!(
                "config dnsmasq 'a'\n list ipset '/example.com/good'\n list ipset '{bad}'\n"
            );
            let f = Fixture::new(&body);
            assert_eq!(migrate(&mut f.context()), Err(Error::Inval));
            assert_eq!(fs::read_to_string(f.config()).unwrap(), body);
        }
    }
}
