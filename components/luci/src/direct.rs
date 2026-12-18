//! A closed set of cgi-io operations. Never accept an executable, path,
//! unchecked command suffix or session ID from a form. Exec rather than spawn so
//! uhttpd still owns the timeout and a single streaming response.
use crate::{
    cgi::{Response, Status},
    session::Session,
};
use std::borrow::Cow;
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::process::Command;

pub const WRAPPER: &str = "/usr/libexec/syslog-wrapper";
#[derive(Clone, Copy)]
pub enum Stack {
    V4,
    V6,
}
#[derive(Clone, Copy)]
pub enum Save {
    Standard,
    Legacy,
}
#[derive(Clone, Copy)]
pub enum Table {
    Filter,
    Nat,
    Mangle,
    Raw,
}
impl Table {
    fn name(self) -> &'static str {
        match self {
            Self::Filter => "filter",
            Self::Nat => "nat",
            Self::Mangle => "mangle",
            Self::Raw => "raw",
        }
    }
}
#[derive(Clone, Copy)]
pub enum Operation {
    Peer,
    SystemLog,
    KernelLog,
    Ruleset,
    Save(Stack, Save),
    List(Stack, Table),
    Restart,
}
impl Stack {
    pub fn program(self) -> &'static str {
        match self {
            Self::V4 => "/usr/sbin/iptables",
            Self::V6 => "/usr/sbin/ip6tables",
        }
    }

    pub fn legacy_path(self) -> &'static str {
        match self {
            Self::V4 => "/usr/sbin/iptables-legacy-save",
            Self::V6 => "/usr/sbin/ip6tables-legacy-save",
        }
    }
}
impl Operation {
    fn encoded(self) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            Self::Peer => PEER,
            Self::Restart => "/etc/init.d/firewall%20restart",
            Self::List(stack, table) => {
                return Cow::Owned(format!(
                    "{}%20--line-numbers%20-w%20-nvxL%20-t%20{}",
                    stack.program(),
                    table.name()
                ));
            }
            Self::SystemLog => WRAPPER,
            Self::KernelLog => "/bin/dmesg%20-r",
            Self::Ruleset => "/usr/sbin/nft%20--terse%20--json%20list%20ruleset",
            Self::Save(family, Save::Legacy) => family.legacy_path(),
            Self::Save(Stack::V4, Save::Standard) => "/usr/sbin/iptables-save",
            Self::Save(Stack::V6, Save::Standard) => "/usr/sbin/ip6tables-save",
        })
    }
    pub fn stream(self, session: &Session) -> Result<Response, Status> {
        exec(session, &self.encoded(), false)
    }
}

pub fn package(session: &Session, cmd: crate::software::Invocation) -> Result<Response, Status> {
    exec(session, &cmd.encoded(), false)
}

pub fn diagnostic(
    session: &Session,
    cmd: crate::diagnostics::Diagnostic,
) -> Result<Response, Status> {
    exec(session, cmd.encoded(), true)
}

const PEER: &str = "/usr/libexec/luci-peeraddr%20--guard";

fn exec(session: &Session, command: &str, stderr: bool) -> Result<Response, Status> {
    // One bounded record smaller than PIPE_BUF. The session never appears
    // in argv, browser markup, a filesystem object, or the environment.
    let form = format!(
        "sessionid={}&command={command}&stderr={}",
        session.id,
        u8::from(stderr)
    );
    stream(Entry::Exec(command), form)
}

pub fn backup(session: &Session) -> Result<Response, Status> {
    stream(Entry::Backup, format!("sessionid={}", session.id))
}

// The id is selected from the current MTD inventory. Never take the
// download path or Content-Disposition header from a form.
pub fn block(session: &Session, id: u32, name: &str) -> Result<Response, Status> {
    if name.len() > 255
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return Err(Status::Bad);
    }
    stream(
        Entry::Download,
        format!(
            "sessionid={}&path=/dev/mtdblock{id}&filename={name}",
            session.id
        ),
    )
}

enum Entry<'a> {
    Exec(&'a str),
    Backup,
    Download,
}

fn stream(target: Entry<'_>, form: String) -> Result<Response, Status> {
    let entry = match target {
        Entry::Exec(_) => "cgi-exec",
        Entry::Backup => "cgi-backup",
        Entry::Download => "cgi-download",
    };
    let (reader, mut writer) = io::pipe().map_err(|_| Status::Unavailable)?;
    writer
        .write_all(form.as_bytes())
        .map_err(|_| Status::Unavailable)?;
    drop(writer);
    let mut cgi = Command::new(format!("/www/cgi-bin/{entry}"));
    cgi.env_clear();
    if let Entry::Exec(PEER) = target {
        // Only trusted CGI transport addresses. No cookies, headers or form
        // values are inherited. Keep the cgi-io and file ACLs authoritative.
        for key in ["REMOTE_ADDR", "SERVER_ADDR"] {
            if let Ok(value) = std::env::var(key)
                && value.parse::<std::net::IpAddr>().is_ok()
            {
                cgi.env(key, value);
            }
        }
    }
    let _ = cgi
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("SCRIPT_NAME", format!("/cgi-bin/{entry}"))
        .env("REQUEST_METHOD", "POST")
        .env("CONTENT_TYPE", "application/x-www-form-urlencoded")
        .env("CONTENT_LENGTH", form.len().to_string())
        .stdin(reader)
        .exec();
    Err(Status::Unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_do_not_use_form_values_as_argv() {
        for (source, cmd) in [
            (
                Operation::List(Stack::V4, Table::Filter),
                "/usr/sbin/iptables --line-numbers -w -nvxL -t filter",
            ),
            (
                Operation::List(Stack::V6, Table::Raw),
                "/usr/sbin/ip6tables --line-numbers -w -nvxL -t raw",
            ),
            (Operation::Peer, "/usr/libexec/luci-peeraddr --guard"),
            (Operation::Restart, "/etc/init.d/firewall restart"),
            (Operation::SystemLog, "/usr/libexec/syslog-wrapper"),
            (Operation::KernelLog, "/bin/dmesg -r"),
            (
                Operation::Ruleset,
                "/usr/sbin/nft --terse --json list ruleset",
            ),
            (
                Operation::Save(Stack::V4, Save::Standard),
                "/usr/sbin/iptables-save",
            ),
            (
                Operation::Save(Stack::V6, Save::Standard),
                "/usr/sbin/ip6tables-save",
            ),
            (
                Operation::Save(Stack::V4, Save::Legacy),
                "/usr/sbin/iptables-legacy-save",
            ),
            (
                Operation::Save(Stack::V6, Save::Legacy),
                "/usr/sbin/ip6tables-legacy-save",
            ),
        ] {
            assert_eq!(source.encoded(), cmd.replace(' ', "%20"));
        }
    }
}
