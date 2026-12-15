//! Produce a fresh candidate-only tree for inspection or a disposable guest.
//! Do not install onto an existing root. Derive first-paint dark colors from
//! the *same* Bootstrap stylesheet, not a second hand-maintained palette.

#![forbid(unsafe_code)]

#[path = "../src/assets.rs"]
mod assets;
use std::fs;
use std::io::{self, Error};
use std::os::unix::fs::PermissionsExt;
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
    fs::create_dir(output)?;
    fs::set_permissions(output, fs::Permissions::from_mode(0o700))?;
    let cgi = output.join("www/cgi-bin");
    let assets = output.join("www/luci-static/rs");
    fs::create_dir_all(&cgi)?;
    fs::create_dir_all(&assets)?;
    fs::write(assets.join("auto.css"), colors)?;
    fs::write(assets.join("luci.js"), js)?;
    fs::write(assets.join("luci_bg.wasm"), wasm)?;
    fs::write(cgi.join("luci"), elf)?;
    fs::set_permissions(cgi.join("luci"), fs::Permissions::from_mode(0o755))?;
    let helpers = output.join("usr/libexec");
    fs::create_dir_all(&helpers)?;
    for name in ["syslog-wrapper", "package-manager-call", "luci-peeraddr"] {
        fs::hard_link(cgi.join("luci"), helpers.join(name))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
