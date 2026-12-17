//! Read-only CGI probes for a disposable status-lab guest. Never display
//! the host's logs, session values or raw HTTP errors on the console.
#![forbid(unsafe_code)]
mod lab;
use lab::{Client, check};
use owrt_ubus::json;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;

const SYSLOG: &str = "/admin/status/logs/syslog";
const DMESG: &str = "/admin/status/logs/dmesg";
const FILE: &str = "fixture: line with <x> and ampersand &\n";

fn authorized(user: &str) -> io::Result<()> {
    let mut client = Client::authenticate(user)?;
    let view = client.request("/admin/status/logs", "", "")?;
    check(
        view.status == 200
            && view.body.contains("tabmenu-item-syslog  active")
            && view.body.contains("data-source=\"ring\""),
        "alias did not reach the authorized view",
    )?;
    client.accept_token(&view)?;
    let post = |route, source: &str| {
        client.request(
            route,
            "",
            &format!("source={source}&token={}", client.token),
        )
    };
    check(
        client.request(SYSLOG, "", "source=ring&token=bad")?.status == 403,
        "unexpected token acceptance",
    )?;
    for (path, kind) in [
        (SYSLOG, "kernel"),
        (DMESG, "ring"),
        (SYSLOG, "ring&lines=1.5"),
    ] {
        check(post(path, kind)?.status == 400, "invalid source accepted")?;
    }
    let ring = post(SYSLOG, "ring&lines=2")?;
    let data = json::parse_unique(ring.body.as_bytes())
        .map_err(|_| io::Error::other("invalid ring reply"))?;
    check(
        ring.status == 200
            && data.as_array().is_some_and(|entries| {
                entries.len() == 2
                    && entries.iter().all(|entry| {
                        entry.as_array().is_some_and(|row| {
                            row.len() == 2
                                && matches!(row[0], json::Json::Int(_))
                                && row[1].as_str().is_some()
                        })
                    })
            }),
        "unexpected ring data",
    )?;
    let file = post(SYSLOG, "file")?;
    check(
        file.status == 200 && file.body == FILE,
        "log fallback did not preserve bytes",
    )?;
    let kernel = post(DMESG, "kernel")?;
    check(
        kernel.status == 200 && kernel.body.contains("Linux version"),
        "missing kernel log",
    )?;
    Ok(())
}

fn main() -> io::Result<()> {
    lab::require()?;
    let cgi = fs::metadata("/native/luci-rs")?;
    let applet = fs::metadata("/usr/libexec/syslog-wrapper")?;
    check(
        (cgi.dev(), cgi.ino()) == (applet.dev(), applet.ino())
            && fs::read("/tmp/view.log")? == FILE.as_bytes(),
        "wrong candidate or log fixture",
    )?;
    authorized("root")?;
    authorized("reader")?;
    let viewer = Client::authenticate("viewer")?;
    for path in ["/admin/status/logs", SYSLOG, DMESG] {
        check(
            viewer.request(path, "", "")?.status == 403,
            "log view visible to unprivileged account",
        )?;
    }
    println!(
        "logs: root and reader passed ring/file/kernel and four negative controls each; three unprivileged routes denied"
    );
    Ok(())
}
