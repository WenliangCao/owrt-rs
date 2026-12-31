//! Produce a fresh candidate-only tree for inspection or a disposable guest.
//! Do not install onto an existing root. Derive first-paint dark colors from
//! the *same* Bootstrap stylesheet, not a second hand-maintained palette.

#![forbid(unsafe_code)]

#[path = "../src/assets.rs"]
mod assets;
use std::fs;
use std::io::{self, Error};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

fn auto_colors(css: &str) -> io::Result<String> {
    let colors = css
        .split_once(":root[data-darkmode=\"true\"]{")
        .and_then(|(_, tail)| tail.split_once('}'))
        .map(|(body, _)| body)
        .filter(|s| {
            s.starts_with("--")
                && !s.contains(['<', '>', '{'])
                && s.contains("--background-color-h:")
        })
        .ok_or_else(|| Error::other("expected Bootstrap dark color declarations"))?;
    Ok(format!(":root:not([data-darkmode]){{{colors}}}\n"))
}

fn matches_assets(packages: &str) -> bool {
    let mut base = packages
        .split("\n\n")
        .filter(|record| record.lines().any(|line| line == "P:luci-base"));
    let Some(record) = base.next() else {
        return false;
    };
    base.next().is_none()
        && record
            .lines()
            .filter_map(|line| line.strip_prefix("P:"))
            .eq(["luci-base"])
        && record
            .lines()
            .filter_map(|line| line.strip_prefix("V:"))
            .eq([assets::VERSION])
}

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [rom, exe, bindings, out] = args.as_slice() else {
        return Err(Error::other(
            "usage: stage PUBLIC_ROM CGI_ELF WEB_BINDINGS NEW_DIR",
        ));
    };
    let bindings = Path::new(bindings);
    let output = Path::new(out);
    let elf = fs::read(exe)?;
    if !elf.starts_with(b"\x7fELF\x02\x01") || elf.get(18..20) != Some(&[183, 0]) {
        return Err(Error::other("expected an AArch64 candidate"));
    }
    let packages = fs::read_to_string(Path::new(rom).join("lib/apk/db/installed"))?;
    if !matches_assets(&packages) {
        return Err(Error::other(format!(
            "expected {} ({})",
            assets::BRANCH,
            assets::VERSION
        )));
    }
    let css = fs::read_to_string(Path::new(rom).join("www/luci-static/bootstrap/cascade.css"))?;
    let colors = auto_colors(&css)?;
    let wasm = fs::read(bindings.join("luci_bg.wasm"))?;
    let js = fs::read_to_string(bindings.join("luci.js"))?;
    if !wasm.starts_with(b"\0asm\x01\0\0\0") || !js.contains("luci_bg.wasm") {
        return Err(Error::other("expected wasm-bindgen --target web output"));
    }
    stage(output, &elf, colors.as_bytes(), js.as_bytes(), &wasm)
}

// The staging container is private. Its children are the installed paths:
// uHTTPd checks the other-read bit even when it can read a file itself.
// Do not let the CI user's umask determine whether a browser can start.
fn stage(output: &Path, elf: &[u8], css: &[u8], js: &[u8], wasm: &[u8]) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(output)?;
    fs::set_permissions(output, fs::Permissions::from_mode(0o700))?;
    for dir in [
        "etc",
        "etc/init.d",
        "etc/rc.d",
        "etc/uci-defaults",
        "www",
        "www/cgi-bin",
        "www/luci-static",
        "www/luci-static/rs",
        "usr",
        "usr/libexec",
    ] {
        let path = output.join(dir);
        fs::create_dir(&path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    let cgi = output.join("www/cgi-bin/luci");
    fs::write(&cgi, elf)?;
    fs::set_permissions(&cgi, fs::Permissions::from_mode(0o755))?;
    let helpers = output.join("usr/libexec");
    for name in [
        "syslog-wrapper",
        "package-manager-call",
        "luci-peeraddr",
        "luci-wan-history",
    ] {
        fs::hard_link(&cgi, helpers.join(name))?;
    }
    let service = output.join("etc/init.d/luci-wan-history");
    fs::write(&service, include_bytes!("luci-wan-history.init"))?;
    fs::set_permissions(service, fs::Permissions::from_mode(0o755))?;
    for link in ["S99luci-wan-history", "K10luci-wan-history"] {
        std::os::unix::fs::symlink(
            "../init.d/luci-wan-history",
            output.join("etc/rc.d").join(link),
        )?;
    }
    for (name, entry) in [
        ("30_luci-theme-bootstrap", "luci-bootstrap-default"),
        ("50_luci-mod-admin-full", "luci-diagnostic-default"),
    ] {
        fs::hard_link(&cgi, helpers.join(entry))?;
        let defaults = output.join("etc/uci-defaults").join(name);
        fs::write(&defaults, format!("#!/bin/sh\nexec /usr/libexec/{entry}\n"))?;
        fs::set_permissions(defaults, fs::Permissions::from_mode(0o755))?;
    }
    let assets = output.join("www/luci-static/rs");
    for (name, contents) in [
        (
            "console.css",
            include_bytes!("../src/console.css").as_slice(),
        ),
        ("deck.css", include_bytes!("../src/deck.css").as_slice()),
        ("graph.css", include_bytes!("../src/graph.css").as_slice()),
        (
            "instances.css",
            include_bytes!("../src/instances.css").as_slice(),
        ),
        ("radio.css", include_bytes!("../src/radio.css").as_slice()),
        (
            "interfaces.css",
            include_bytes!("../src/interfaces.css").as_slice(),
        ),
        (
            "operations.css",
            include_bytes!("../src/operations.css").as_slice(),
        ),
        ("logs.css", include_bytes!("../src/logs.css").as_slice()),
        (
            "settings.css",
            include_bytes!("../src/settings.css").as_slice(),
        ),
        ("auto.css", css),
        ("luci.js", js),
        ("luci_bg.wasm", wasm),
    ] {
        let path = assets.join(name);
        fs::write(&path, contents)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o644))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_install_tree_is_public_and_assets_are_not_executable() -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;

        let output = std::env::temp_dir().join(format!("owrt-luci-stage-{}", std::process::id()));
        stage(&output, b"cgi", b"css", b"js", b"wasm")?;
        let mode = |path: &str| -> io::Result<u32> {
            Ok(output.join(path).symlink_metadata()?.mode() & 0o7777)
        };
        assert_eq!(mode("")?, 0o700);
        for dir in [
            "etc",
            "etc/uci-defaults",
            "www",
            "www/cgi-bin",
            "www/luci-static",
            "www/luci-static/rs",
            "usr",
            "usr/libexec",
        ] {
            assert_eq!(mode(dir)?, 0o755, "{dir}");
        }
        let entry = "www/cgi-bin/luci";
        assert_eq!(mode(entry)?, 0o755);
        assert_eq!(fs::metadata(output.join(entry))?.nlink(), 7);
        assert_eq!(mode("usr/libexec/luci-wan-history")?, 0o755);
        assert_eq!(mode("etc/init.d/luci-wan-history")?, 0o755);
        for link in ["S99luci-wan-history", "K10luci-wan-history"] {
            assert_eq!(
                fs::read(output.join("etc/rc.d").join(link))?,
                include_bytes!("luci-wan-history.init")
            );
        }
        let defaults = "etc/uci-defaults/30_luci-theme-bootstrap";
        assert_eq!(mode(defaults)?, 0o755);
        assert_eq!(
            fs::read(output.join(defaults))?,
            b"#!/bin/sh\nexec /usr/libexec/luci-bootstrap-default\n"
        );
        let defaults = "etc/uci-defaults/50_luci-mod-admin-full";
        assert_eq!(mode(defaults)?, 0o755);
        assert_eq!(
            fs::read(output.join(defaults))?,
            b"#!/bin/sh\nexec /usr/libexec/luci-diagnostic-default\n"
        );
        for file in [
            "auto.css",
            "console.css",
            "deck.css",
            "graph.css",
            "instances.css",
            "interfaces.css",
            "logs.css",
            "radio.css",
            "operations.css",
            "settings.css",
            "luci.js",
            "luci_bg.wasm",
        ] {
            assert_eq!(
                mode(&format!("www/luci-static/rs/{file}"))?,
                0o644,
                "{file}"
            );
        }
        let err = stage(&output, b"", b"", b"", b"").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(output.join(entry))?, b"cgi");
        fs::remove_dir_all(output)
    }

    #[test]
    fn exactly_one_matching_asset_release() {
        let record = format!("P:luci-base\nV:{}\n", assets::VERSION);
        assert!(matches_assets(&format!("P:other\nV:x\n\n{record}")));
        assert!(!matches_assets(&format!("{record}\n{record}")));
        assert!(!matches_assets(&format!("{record}V:x\n")));
        assert!(!matches_assets(&format!("{record}P:other\n")));
        assert!(!matches_assets("P:luci-base\nV:x\n"));
        assert!(!matches_assets("P:luci-base\n\nV:x\n"));
    }

    #[test]
    fn only_declarations_go_into_the_fallback() {
        let css =
            ":root{--normal:0}:root[data-darkmode=\"true\"]{--background-color-h:4}#p{color:red}";
        assert_eq!(
            auto_colors(css).unwrap(),
            ":root:not([data-darkmode]){--background-color-h:4}\n"
        );
        assert!(auto_colors(":root{--normal:4}").is_err());
    }
}
