//! Exercise the installed CGI contract and real rpcd session deltas in the
//! disposable ARM lab described in docs/reviews/luci-status. No command,
//! URL, credential or destination can be supplied on the command line.
//! This program only stages synthetic leases and reverts them, never commits.

#![forbid(unsafe_code)]

use std::fs;
use std::io::{self, Error, Write};
use std::process::{Command, Stdio};

const OVERVIEW: &str = "/admin/status/overview";
const FORM: &str = "application/x-www-form-urlencoded";
const V4: &str = "reservation=4:02:00:00:00:00:AA:192.0.2.30";
const V6: &str = "reservation=6:00010001233412340200000000dd%25:2001:db8::20";

fn check(value: bool, what: &'static str) -> io::Result<()> {
    if value {
        Ok(())
    } else {
        Err(Error::other(what))
    }
}

fn lab() -> io::Result<()> {
    check(
        std::env::args_os().len() == 1
            && fs::read("/etc/disposable-integration")? == b"ram\n"
            && fs::read_to_string("/proc/cmdline")?
                .split_ascii_whitespace()
                .any(|v| v == "owrt_trial=1")
            && fs::read_to_string("/proc/sys/kernel/hostname")?.trim() == "Atlas"
            && fs::read("/tmp/dhcp.leases")? == include_bytes!("status-lab/dhcp.leases")
            && fs::read("/etc/board.json")? == include_bytes!("status-lab/board.json")
            && fs::read("/etc/config/dhcp")?.ends_with(include_bytes!("status-lab/dhcp.append")),
        "not the synthetic RAM fixture",
    )?;
    for dev in fs::read_dir("/sys/class/net")? {
        check(
            matches!(dev?.file_name().to_str(), Some("lo" | "br-lan")),
            "unexpected network device",
        )?;
    }
    Ok(())
}

struct Reply {
    status: u16,
    headers: String,
    body: String,
}
struct Client {
    cookie: String,
    token: String,
}

impl Client {
    fn request(&self, path: &str, query: &str, body: &str) -> io::Result<Reply> {
        let mut child = Command::new("/native/luci-rs")
            .env_clear()
            .env("PATH", "/bin:/sbin:/usr/bin:/usr/sbin")
            .env("REMOTE_ADDR", "127.0.0.1")
            .env("SCRIPT_NAME", "/cgi-bin/luci")
            .env("PATH_INFO", path)
            .env(
                "REQUEST_METHOD",
                if body.is_empty() { "GET" } else { "POST" },
            )
            .env("HTTP_ACCEPT_LANGUAGE", "en")
            .env("HTTP_COOKIE", &self.cookie)
            .env("QUERY_STRING", query)
            .env(
                "CONTENT_TYPE",
                if body.starts_with('{') {
                    "application/json"
                } else {
                    FORM
                },
            )
            .env("CONTENT_LENGTH", body.len().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        child
            .stdin
            .take()
            .ok_or_else(|| Error::other("no input"))?
            .write_all(body.as_bytes())?;
        let out = child.wait_with_output()?;
        check(out.status.success(), "CGI failed")?;
        let text =
            std::str::from_utf8(&out.stdout).map_err(|_| Error::other("invalid CGI encoding"))?;
        let (headers, body) = text
            .split_once("\r\n\r\n")
            .ok_or_else(|| Error::other("missing CGI output"))?;
        let status = headers
            .strip_prefix("Status: ")
            .and_then(|s| s.split_whitespace().next())
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| Error::other("missing CGI status"))?;
        Ok(Reply {
            status,
            headers: headers.to_owned(),
            body: body.to_owned(),
        })
    }

    fn login() -> io::Result<Self> {
        let mut client = Self {
            cookie: String::new(),
            token: String::new(),
        };
        let auth = client.request("/", "", "luci_username=root&luci_password=")?;
        check(auth.status == 302, "fixture login")?;
        let cookie = auth
            .headers
            .lines()
            .find_map(|line| line.strip_prefix("set-cookie: "))
            .and_then(|line| line.split_once(';'))
            .ok_or_else(|| Error::other("no cookie"))?
            .0;
        client.cookie = cookie.into();
        let home = client.request(OVERVIEW, "", "")?;
        check(
            home.status == 200 && home.body.matches("data-reserve=").count() == 4,
            "expected four controls",
        )?;
        let token = home
            .body
            .split_once("data-token=\"")
            .and_then(|(_, tail)| tail.split_once('"'))
            .ok_or_else(|| Error::other("missing token"))?
            .0;
        check(
            token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit()),
            "unexpected form token",
        )?;
        client.token = token.into();
        Ok(client)
    }

    fn post(&self, claim: &str) -> io::Result<Reply> {
        self.request(OVERVIEW, "", &format!("{claim}&token={}", self.token))
    }

    fn changes(&self) -> io::Result<usize> {
        let reply=self.request("/admin/ubus","",r#"{"jsonrpc":"2.0","id":7,"method":"call","params":["00000000000000000000000000000000","uci","changes",{}]}"#)?;
        let doc = owrt_ubus::json::parse_unique(reply.body.as_bytes())
            .map_err(|_| Error::other("changes reply"))?;
        let list = doc
            .get("result")
            .and_then(|j| j.as_array())
            .and_then(|a| a.get(1))
            .and_then(|r| r.get("changes"))
            .ok_or_else(|| Error::other("changes unavailable"))?;
        match list {
            owrt_ubus::json::Json::Object(entries) if entries.is_empty() => Ok(0),
            owrt_ubus::json::Json::Object(entries)
                if entries.len() == 1 && entries[0].0 == "dhcp" =>
            {
                entries[0]
                    .1
                    .as_array()
                    .map(<[_]>::len)
                    .ok_or_else(|| Error::other("expected journal"))
            }
            _ => Err(Error::other("unexpected journal")),
        }
    }
}

fn main() -> io::Result<()> {
    lab()?;
    let unchanged = fs::read("/etc/config/dhcp")?;
    let c = Client::login()?;
    check(c.changes()? == 0, "dirty session")?;
    for (request, expected) in [
        (c.request(OVERVIEW, "", &format!("{V4}&token=bad"))?, 403),
        (c.request(OVERVIEW, &format!("token={}", c.token), V4)?, 403),
        (c.post(&format!("{V4}&token={}", c.token))?, 403),
        (c.post("reservation=4:02:00:00:00:00:BB:192.0.2.31")?, 400),
        (c.post("reservation=4:02:00:00:00:00:CC:192.0.2.30")?, 404),
    ] {
        check(request.status == expected, "negative control failed")?;
    }
    check(c.changes()? == 0, "unauthorized edit")?;
    let attempt = || c.post(&format!("{V4}&name=discard&ip=192.0.2.77"));
    let (first, second) = std::thread::scope(|scope| {
        let other = scope.spawn(attempt);
        let own = attempt();
        (
            own,
            other
                .join()
                .unwrap_or_else(|_| Err(Error::other("concurrent submit failed"))),
        )
    });
    let mut pair = [first?, second?];
    pair.sort_by_key(|r| r.status);
    check(
        pair[0].status == 200 && matches!(pair[1].status, 400 | 503),
        "duplicate submit was not rejected",
    )?;
    check(
        pair[0].body.contains("192.0.2.30")
            && !pair[0].body.contains("192.0.2.77")
            && pair[0].body.contains("02:00:00:00:00:aa"),
        "wrong server-side lease",
    )?;
    check(
        c.changes()? == 4 && c.post(V4)?.status == 400,
        "unexpected IPv4 delta",
    )?;
    let v6 = c.post(V6)?;
    check(
        v6.status == 200
            && v6.body.contains("00010001233412340200000000dd")
            && v6.body.contains("hostid=<strong>'20'</strong>"),
        "wrong IPv6 delta",
    )?;
    check(
        c.post(V6)?.status == 400 && c.changes()? == 9,
        "duplicate IPv6 delta",
    )?;
    check(Client::login()?.changes()? == 0, "session isolation")?;
    check(
        fs::read("/etc/config/dhcp")? == unchanged,
        "unexpected commit",
    )?;
    check(
        c.request("/admin/uci/revert", "", &format!("token={}", c.token))?
            .status
            == 200
            && c.changes()? == 0
            && fs::read("/etc/config/dhcp")? == unchanged,
        "revert did not restore baseline",
    )?;
    println!(
        "reservations: five negative controls, concurrent IPv4 POST ({}, {}), IPv6, journal 0/4/9/0, second session 0, disk unchanged",
        pair[0].status, pair[1].status
    );
    Ok(())
}
