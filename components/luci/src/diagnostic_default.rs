//! A package default, not an HTTP action. Treat release metadata as data.
use owrt_uci::{Context, Error, Ptr, file, ops};
use std::io;

pub const ENTRY: &str = "/usr/libexec/luci-diagnostic-default";

fn host(release: &str) -> &str {
    const KEYS: [&str; 3] = ["HOME_URL", "BUG_URL", "OPENWRT_DEVICE_MANUFACTURER_URL"];
    let mut urls = [""; 3];
    for line in release.lines() {
        let Some((key, raw)) = line.split_once('=') else {
            continue;
        };
        let Some(index) = KEYS.iter().position(|name| *name == key) else {
            continue;
        };
        let raw = raw.trim();
        urls[index] = if raw.starts_with(['"', '\'']) {
            let quote = raw.as_bytes()[0] as char;
            raw.strip_prefix(quote)
                .and_then(|value| value.strip_suffix(quote))
                .unwrap_or_default()
        } else {
            raw
        };
    }
    let url = urls
        .into_iter()
        .find(|url| !url.is_empty())
        .unwrap_or_default();
    let authority = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = authority.split('/').next().unwrap_or_default();
    if !host.is_empty()
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-_:%[]".contains(&byte))
    {
        host
    } else {
        "openwrt.org"
    }
}

fn configure(
    ctx: &mut Context<'_>,
    release: impl FnOnce() -> io::Result<String>,
) -> io::Result<()> {
    fn uci(error: Error) -> io::Error {
        io::Error::other(format!("LuCI diagnostic defaults: {error}"))
    }
    let mut diag = Ptr::default();
    match ops::lookup_ptr(ctx, &mut diag, Some(b"luci.diag"), false) {
        Ok(()) => {}
        Err(Error::NotFound) => return Ok(()),
        Err(error) => return Err(uci(error)),
    }
    let package = diag.p.ok_or_else(|| uci(Error::NotFound))?;
    if diag
        .s
        .is_some_and(|index| ctx.root[package].sections[index].ty == "internal")
    {
        return Ok(());
    }

    let release = match release() {
        Ok(value) => value,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let value = host(&release).as_bytes();
    diag.value = Some(b"internal".to_vec());
    ops::set(ctx, &mut diag, false).map_err(uci)?;
    for key in [
        b"luci.diag.dns".as_slice(),
        b"luci.diag.ping",
        b"luci.diag.route",
    ] {
        let mut option = Ptr::default();
        ops::lookup_ptr(ctx, &mut option, Some(key), false).map_err(uci)?;
        option.value = Some(value.to_vec());
        ops::set(ctx, &mut option, false).map_err(uci)?;
    }
    file::commit(ctx, package, false).map_err(uci)
}

pub fn run() -> io::Result<()> {
    configure(&mut Context::new(), || {
        std::fs::read_to_string("/etc/os-release")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme_default::tests::Fixture;
    use owrt_uci::delta;

    #[test]
    fn release_precedence_and_no_shell_evaluation() {
        let cases = [
            (
                "HOME_URL=\"https://home.example/a\"\nBUG_URL='https://bugs.example/'",
                "home.example",
            ),
            (
                "HOME_URL=\"\"\nBUG_URL=\"http://bugs.example:81/path\"",
                "bugs.example:81",
            ),
            (
                "OPENWRT_DEVICE_MANUFACTURER_URL=vendor.example/docs",
                "vendor.example",
            ),
            ("", "openwrt.org"),
            (
                "HOME_URL=\"$(probe)\"\nBUG_URL=https://ignored.example",
                "openwrt.org",
            ),
        ];
        for (release, expected) in cases {
            assert_eq!(host(release), expected);
        }
    }

    #[test]
    fn only_a_noninternal_section_is_initialized_and_commits_shared_changes() {
        for kind in [None, Some("custom"), Some("internal")] {
            let mut body = "config core main\n".to_owned();
            if let Some(kind) = kind {
                body.push_str(&format!(
                    "config {kind} diag\n option ping 'keep.example'\n option label 'stay'\n"
                ));
            }
            let fixture = Fixture::new(&body);
            let mut ctx = fixture.context();
            let mut ptr = Ptr::default();
            ops::lookup_ptr(&mut ctx, &mut ptr, Some(b"luci.main.probe=pending"), false).unwrap();
            ops::set(&mut ctx, &mut ptr, false).unwrap();
            delta::save(&mut ctx, ptr.p.unwrap()).unwrap();
            configure(&mut fixture.context(), || {
                assert_ne!(
                    kind,
                    Some("internal"),
                    "existing section needs no metadata read"
                );
                Ok("HOME_URL=https://home.example/".to_owned())
            })
            .unwrap();
            let bytes = fixture.committed();
            if kind == Some("internal") {
                assert_eq!(bytes, body);
            } else {
                assert!(bytes.contains("config internal 'diag'"));
                assert!(bytes.contains("option probe 'pending'"));
                for key in ["dns", "ping", "route"] {
                    assert!(bytes.contains(&format!("option {key} 'home.example'")));
                }
                assert_eq!(bytes.contains("option label 'stay'"), kind.is_some());
            }
        }
    }
}
