//! Request-local, read-only view of installed UCI configuration. No
//! session deltas are committed or reused between clients.

use owrt_uci::{Context, OptionValue, Package, file};

pub fn load(name: &str) -> Option<Package> {
    let mut ctx = Context::new();
    let index = file::load(&mut ctx, name).ok()?;
    Some(ctx.root.remove(index))
}

pub struct Settings(Option<Package>);

impl Settings {
    pub fn read() -> Self {
        Self(load("luci"))
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        let package = self.0.as_ref()?;
        let section = &package.sections[package.find_section(section)?];
        match &section.options[section.find_option(key)?].value {
            OptionValue::Str(bytes) => std::str::from_utf8(bytes).ok().filter(|s| !s.is_empty()),
            OptionValue::List(_) => None,
        }
    }

    pub fn language(&self, accept: &str) -> String {
        let selected = self.get("main", "lang").unwrap_or("auto");
        if selected != "auto" && valid_language(selected) {
            return selected.replace('_', "-");
        }
        // Match the dispatcher's first installed tag, not a new q sort.
        for item in accept.split(',') {
            let mut tags = item.split(';').next().unwrap_or("").trim().split('-');
            let Some(tag) = tags.next().filter(|s| valid_language(s)) else {
                continue;
            };
            if let Some(country) = tags.next().filter(|s| valid_language(s)) {
                let cc = format!("{tag}_{}", country.to_ascii_lowercase());
                if self.get("languages", &cc).is_some() {
                    return cc.replace('_', "-");
                }
            }
            if self.get("languages", tag).is_some() {
                return tag.replace('_', "-");
            }
        }
        "en".into()
    }

    pub fn theme(&self) -> Theme {
        match self.get("main", "mediaurlbase") {
            Some("/luci-static/bootstrap-dark") => Theme::Dark,
            Some("/luci-static/bootstrap-light") => Theme::Light,
            _ => Theme::Auto,
        }
    }
    pub fn timeout(&self) -> i64 {
        self.get("sauth", "sessiontime")
            .and_then(|s| s.parse::<u32>().ok())
            .map_or(3600, i64::from)
    }
    pub fn rollback(&self) -> i64 {
        self.get("apply", "rollback")
            .and_then(|s| s.parse::<u32>().ok())
            .map_or(90, i64::from)
    }
}

pub fn valid_language(lang: &str) -> bool {
    !lang.is_empty()
        && lang.len() <= 32
        && lang
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

#[derive(Clone, Copy)]
pub enum Theme {
    Auto,
    Light,
    Dark,
}
impl Theme {
    /// The theme's asset directory and root attributes. `data-theme-default`
    /// keeps the server's choice after the head script sets `data-darkmode`.
    pub fn assets(self) -> (&'static str, &'static str) {
        match self {
            Self::Auto => ("bootstrap", " data-theme-default=\"auto\""),
            Self::Dark => (
                "bootstrap-dark",
                " data-theme-default=\"true\" data-darkmode=\"true\"",
            ),
            Self::Light => (
                "bootstrap-light",
                " data-theme-default=\"false\" data-darkmode=\"false\"",
            ),
        }
    }
}
