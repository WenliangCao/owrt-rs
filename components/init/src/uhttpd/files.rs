//! Generated HTTP authentication never enters service argv or the bus.
use super::{get, list};
use owrt_uci::Section;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Error, ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

fn directory(path: &str) -> io::Result<()> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let d = fs::symlink_metadata(path)?;
    if !d.is_dir() || d.uid() != 0 || d.mode() & 0o022 != 0 {
        return Err(Error::other("untrusted uhttpd state directory"));
    }
    Ok(())
}

fn credentials<'a>(s: &'a Section, sections: &'a [Section]) -> impl Iterator<Item = [&'a str; 3]> {
    list(s, "httpauth")
        .filter_map(|name| sections.iter().find(|row| row.name == name))
        .map(|row| ["prefix", "username", "password"].map(|key| get(Some(row), key, "")))
        .filter(|fields| fields.iter().all(|v| !v.is_empty()))
}

fn render(
    mut tmp: impl Write,
    mut base: impl io::Read,
    s: &Section,
    sections: &[Section],
) -> io::Result<()> {
    for [prefix, username, password] in credentials(s, sections) {
        if [prefix, username, password]
            .iter()
            .any(|v| v.contains(['\r', '\n']))
        {
            return Err(Error::other("invalid multi-line HTTP authentication field"));
        }
        writeln!(tmp, "{prefix}:{username}:{password}")?;
    }
    io::copy(&mut base, &mut tmp)?;
    Ok(())
}

fn publish(
    mut tmp: File,
    dest: &Path,
    source: &Path,
    s: &Section,
    sections: &[Section],
) -> io::Result<()> {
    match File::open("/etc/httpd.conf") {
        Ok(f) => render(&mut tmp, f, s, sections)?,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            render(&mut tmp, io::empty(), s, sections)?;
        }
        Err(e) => return Err(e),
    }
    tmp.sync_all()?;
    fs::rename(source, dest)
}

pub(super) enum Auth {
    Explicit,
    Remove(String),
    Install(String),
}

impl Auth {
    pub fn plan(s: &Section, sections: &[Section]) -> io::Result<Self> {
        if !get(Some(s), "config", "").is_empty() {
            return Ok(Self::Explicit);
        }
        if !s
            .name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return Err(Error::other("invalid uhttpd instance name"));
        }
        let path = format!("/var/etc/uhttpd/httpd.{}.conf", s.name);
        if credentials(s, sections).next().is_none() {
            Ok(Self::Remove(path))
        } else {
            Ok(Self::Install(path))
        }
    }

    pub fn generated(&self) -> Option<&str> {
        match self {
            Self::Install(path) => Some(path),
            _ => None,
        }
    }

    pub fn commit(self, s: &Section, sections: &[Section]) -> io::Result<()> {
        if !matches!(self, Self::Explicit) {
            directory("/var/etc")?;
            directory("/var/etc/uhttpd")?;
        }
        match self {
            Self::Explicit => Ok(()),
            Self::Remove(path) => match fs::remove_file(path) {
                Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
            Self::Install(path) => {
                let source = format!("{path}.{}", std::process::id());
                let tmp = OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .mode(0o600)
                    .open(&source)?;
                let result = publish(tmp, Path::new(&path), Path::new(&source), s, sections);
                if result.is_err() {
                    let _ = fs::remove_file(source);
                }
                result
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_uci::{Opt, OptionValue};

    #[test]
    fn auth_references_precede_static_rules_and_reject_record_breaks() -> io::Result<()> {
        let site = Section {
            ty: "uhttpd".into(),
            name: "test".into(),
            anonymous: false,
            options: vec![Opt {
                name: "httpauth".into(),
                value: OptionValue::List(vec!["missing".into(), "example".into()]),
            }],
        };
        let rule = |value: &str| Section {
            ty: "httpauth".into(),
            name: "example".into(),
            anonymous: false,
            options: [
                ("prefix", "/example"),
                ("username", "name"),
                ("password", value),
            ]
            .into_iter()
            .map(|(k, v)| Opt {
                name: k.into(),
                value: OptionValue::Str(v.into()),
            })
            .collect(),
        };
        let spec = *crate::catalog::UNITS
            .iter()
            .find(|s| s.name == "uhttpd")
            .unwrap();
        let mut reg = crate::wire::Registration::new(spec, &spec.path(), false);
        let auth = super::super::instance(&mut reg, &site, &[rule("fixture")], &[])?;
        let path = auth.generated().unwrap();
        let request = owrt_ubus::convert::fields_to_json(reg.finish()?.payload()).unwrap();
        let json = request.to_compact();
        assert!(!json.contains("fixture"));
        assert!(json.contains(&format!(r#""-c","{path}""#)));
        assert!(json.contains(&format!(r#""file":["{path}"]"#)));
        assert!(Auth::plan(&site, &[])?.generated().is_none());
        let mut data = Vec::new();
        let base = b"static\n".as_slice();
        render(&mut data, base, &site, &[rule("fixture")])?;
        assert_eq!(data.as_slice(), b"/example:name:fixture\nstatic\n");
        data.clear();
        render(&mut data, base, &site, &[rule("")])?;
        assert_eq!(data.as_slice(), base);
        assert!(render(io::sink(), base, &site, &[rule("bad\nline")]).is_err());
        Ok(())
    }
}
