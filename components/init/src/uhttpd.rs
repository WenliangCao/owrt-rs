//! Build uhttpd's service.set directly from typed UCI sections. This is the
//! launcher, not the web server: request isolation stays with the daemon.

mod files;
mod tls;
mod triggers;

use crate::config::{enabled, get, load, respawn};
use crate::wire::{Registration, strings};
use owrt_uci::{OptionValue, Section};
use std::io;
use std::path::Path;

fn list<'a>(s: &'a Section, key: &str) -> impl Iterator<Item = &'a str> {
    let values = match s.find_option(key).map(|i| &s.options[i].value) {
        Some(OptionValue::List(items)) => items.as_slice(),
        _ => &[],
    };
    // config::load already rejected non-text and embedded NULs.
    values.iter().filter_map(|v| std::str::from_utf8(v).ok())
}

fn words<'a>(s: &'a Section, key: &str) -> impl Iterator<Item = &'a str> {
    std::iter::once(get(Some(s), key, ""))
        .chain(list(s, key))
        .flat_map(|v| v.split([' ', '\t', '\n']))
        .filter(|word| !word.is_empty())
}

fn arg<'a>(argv: &mut Vec<&'a str>, flag: &'a str, value: &'a str) {
    if !value.is_empty() {
        argv.extend([flag, value]);
    }
}

fn prefixes<'a>(s: &'a Section, argv: &mut Vec<&'a str>) {
    fn install<'v>(
        argv: &mut Vec<&'v str>,
        flags: [&'static str; 2],
        prefix: &'v str,
        handler: &'v str,
    ) {
        if !prefix.is_empty() && prefix != handler && Path::new(handler).is_file() {
            argv.extend([flags[0], prefix, flags[1], handler]);
        }
    }
    if Path::new("/usr/lib/uhttpd_lua.so").is_file() {
        let items = list(s, "lua_prefix");
        for (prefix, handler) in items.filter_map(|item| item.split_once('=')) {
            install(argv, ["-l", "-L"], prefix, handler);
        }
        install(
            argv,
            ["-l", "-L"],
            get(Some(s), "lua_prefix", ""),
            get(Some(s), "lua_handler", ""),
        );
    }
    if Path::new("/usr/lib/uhttpd_ubus.so").is_file() {
        arg(argv, "-u", get(Some(s), "ubus_prefix", ""));
        arg(argv, "-U", get(Some(s), "ubus_socket", ""));
        if enabled(s, "ubus_cors", false) {
            argv.push("-X");
        }
    }
    if Path::new("/usr/lib/uhttpd_ucode.so").is_file() {
        for (prefix, handler) in list(s, "ucode_prefix").filter_map(|item| item.split_once('=')) {
            install(argv, ["-o", "-O"], prefix, handler);
        }
    }
}

fn instance(
    reg: &mut Registration,
    s: &Section,
    sections: &[Section],
    system: &[Section],
) -> io::Result<files::Auth> {
    let hostname = get(
        system.iter().find(|s| s.ty == "system"),
        "hostname",
        "OpenWrt",
    );
    let mut argv = vec!["/usr/sbin/uhttpd", "-f"];
    let auth = files::Auth::plan(s, sections)?;
    if let Some(path) = auth.generated() {
        argv.extend(["-c", path]);
    }
    for (key, flag, default) in [
        ("home", "-h", ""),
        ("realm", "-r", hostname),
        ("config", "-c", ""),
        ("cgi_prefix", "-x", ""),
    ] {
        arg(&mut argv, flag, get(Some(s), key, default));
    }
    prefixes(s, &mut argv);
    for (key, flag, default) in [
        ("script_timeout", "-t", ""),
        ("network_timeout", "-T", ""),
        ("http_keepalive", "-k", ""),
        ("tcp_keepalive", "-A", ""),
        ("error_page", "-E", ""),
        ("max_requests", "-n", "3"),
        ("max_requests_per_source", "-W", ""),
        ("max_connections", "-N", ""),
    ] {
        arg(&mut argv, flag, get(Some(s), key, default));
    }
    for (key, flag) in [
        ("no_ubusauth", "-a"),
        ("no_symlinks", "-S"),
        ("no_dirlists", "-D"),
        ("rfc1918_filter", "-R"),
    ] {
        if enabled(s, key, false) {
            argv.push(flag);
        }
    }
    for (key, flag) in [
        ("alias", "-y"),
        ("listen_http", "-p"),
        ("interpreter", "-i"),
        ("index_page", "-I"),
    ] {
        for value in words(s, key) {
            argv.extend([flag, value]);
        }
    }
    let files = tls::options(s, sections, &mut argv)?;
    for file in words(s, "json_script") {
        if Path::new(file)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
        {
            argv.extend(["-H", file]);
        }
    }
    reg.ordered_instance(
        "",
        &argv,
        |b| {
            respawn(b, system);
            b.msg_bool("stderr", true);
        },
        |b| {
            // procd compares file digests, not the contents of a -c
            // argument. Credential-only changes must reach the daemon.
            let mut watched = Vec::new();
            if let Some(files) = files {
                watched.extend(files);
            }
            watched.extend(auth.generated());
            if !watched.is_empty() {
                strings(b, "file", &watched);
            }
        },
    )?;
    Ok(auth)
}

pub fn register(reg: &mut Registration) -> io::Result<()> {
    let sections = load("uhttpd")?;
    let system = load("system")?;
    define(reg, &sections, &system)
}

pub(super) fn define(
    reg: &mut Registration,
    sections: &[Section],
    system: &[Section],
) -> io::Result<()> {
    triggers::register(reg, sections)?;
    let mut plans = Vec::new();
    for s in sections
        .iter()
        .filter(|s| s.ty == "uhttpd" && enabled(s, "enabled", true))
    {
        plans.push((instance(reg, s, sections, system)?, s));
    }
    for (auth, site) in plans {
        auth.commit(site, sections)?;
    }
    Ok(())
}
