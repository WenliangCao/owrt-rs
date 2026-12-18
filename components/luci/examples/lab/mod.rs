//! CGI client restricted to the disposable, no-NIC integration fixture.
use std::fs;
use std::io::{self, Error, Write};
use std::process::{Command, Stdio};

const FORM: &str = "application/x-www-form-urlencoded";

pub fn check(value: bool, what: &'static str) -> io::Result<()> {
    if value {
        Ok(())
    } else {
        Err(Error::other(what))
    }
}

pub fn require() -> io::Result<()> {
    check(
        std::env::args_os().len() == 1
            && fs::read("/etc/disposable-integration")? == b"ram\n"
            && fs::read_to_string("/proc/cmdline")?
                .split_ascii_whitespace()
                .any(|v| v == "owrt_trial=1")
            && fs::read_to_string("/proc/sys/kernel/hostname")?.trim() == "Atlas"
            && fs::read("/tmp/dhcp.leases")? == include_bytes!("../status-lab/dhcp.leases")
            && fs::read("/etc/board.json")? == include_bytes!("../status-lab/board.json")
            && fs::read("/etc/config/dhcp")?.ends_with(include_bytes!("../status-lab/dhcp.append")),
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

pub struct Reply {
    pub status: u16,
    headers: String,
    pub body: String,
}
pub struct Client {
    cookie: String,
    pub token: String,
}

impl Client {
    pub fn request(&self, path: &str, query: &str, body: &str) -> io::Result<Reply> {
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

    pub fn authenticate(user: &str) -> io::Result<Self> {
        let mut client = Self {
            cookie: String::new(),
            token: String::new(),
        };
        let auth = client.request("/", "", &format!("luci_username={user}&luci_password="))?;
        check(auth.status == 302, "fixture login")?;
        let cookie = auth
            .headers
            .lines()
            .find_map(|line| line.strip_prefix("set-cookie: "))
            .and_then(|line| line.split_once(';'))
            .ok_or_else(|| Error::other("no cookie"))?
            .0;
        client.cookie = cookie.into();
        Ok(client)
    }

    pub fn accept_token(&mut self, home: &Reply) -> io::Result<()> {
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
        self.token = token.into();
        Ok(())
    }
}
