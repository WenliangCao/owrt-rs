//! The established cgi-io gate has two independent checks: cgi-io.exec
//! and file.exec (full command, then executable). Keep it authoritative.
//! No incoming path, argument or session id goes into an exec form.
use super::{FACILITIES, LEVELS, Log};
use crate::bus::{Call, string};
use crate::cgi::{Request, Response, Status};
use crate::session::Session;
use owrt_ubus::json::Json;
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::process::Command;

pub(super) const WRAPPER: &str = "/usr/libexec/syslog-wrapper";
const KERNEL: &str = "/bin/dmesg%20-r";

fn stream(session: &Session, log: Log) -> Result<Response, Status> {
    let command = match log {
        Log::Kernel => KERNEL,
        Log::System => WRAPPER,
    };
    // One fixed record smaller than PIPE_BUF. The session never appears
    // in argv, browser markup, a filesystem object, or the environment.
    let form = format!("sessionid={}&command={command}&stderr=0", session.id);
    let (reader, mut writer) = io::pipe().map_err(|_| Status::Unavailable)?;
    writer
        .write_all(form.as_bytes())
        .map_err(|_| Status::Unavailable)?;
    drop(writer);
    let _ = Command::new("/www/cgi-bin/cgi-exec")
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("SCRIPT_NAME", "/cgi-bin/cgi-exec")
        .env("REQUEST_METHOD", "POST")
        .env("CONTENT_TYPE", "application/x-www-form-urlencoded")
        .env("CONTENT_LENGTH", form.len().to_string())
        .stdin(reader)
        .exec();
    Err(Status::Unavailable)
}

// Ship only timestamp and display text. Even log messages containing HTML
// are JSON strings here and become a textarea value in the browser.
fn project(entry: &Json) -> Option<Json> {
    let (Json::Int(priority), Json::Int(time)) = (entry.get("priority")?, entry.get("time")?)
    else {
        return None;
    };
    let priority = usize::try_from(*priority).ok()?;
    let facility = FACILITIES.get(priority / 8)?.0;
    let level = LEVELS[priority % 8].0;

    let msg = entry.get("msg")?.as_str()?;
    Some(Json::Array(vec![
        Json::Int(*time),
        string(format!("{facility}.{level}: {msg}")),
    ]))
}

impl Log {
    pub fn read(
        self,
        bus: &mut impl Call,
        session: &Session,
        req: &Request,
    ) -> Result<Response, Status> {
        if req.posted("token") != Some(&session.token) {
            return Err(Status::Forbidden);
        }
        match (self, req.posted("source")) {
            (Log::System, Some("ring")) => {
                let lines = req
                    .posted("lines")
                    .map(|v| v.parse::<i32>().map_err(|_| Status::Bad))
                    .transpose()?;
                let values = match lines {
                    Some(n) => session.invoke(
                        bus,
                        "log",
                        "read",
                        [
                            ("lines", Json::Int(i64::from(n))),
                            ("stream", Json::Bool(false)),
                            ("oneshot", Json::Bool(true)),
                        ],
                    ),
                    None => session.invoke(
                        bus,
                        "log",
                        "read",
                        [("stream", Json::Bool(false)), ("oneshot", Json::Bool(true))],
                    ),
                }
                .map_err(Status::Ubus)?;
                let entries = values
                    .get("log")
                    .and_then(Json::as_array)
                    .ok_or(Status::Unavailable)?;
                let data = entries
                    .iter()
                    .map(project)
                    .collect::<Option<Vec<_>>>()
                    .ok_or(Status::Unavailable)?;
                Ok(Response::json(Json::Array(data).to_bytes()))
            }
            (Log::System, Some("file")) => {
                let stat = session
                    .invoke(bus, "file", "stat", [("path", string(WRAPPER))])
                    .map_err(Status::Ubus)?;
                if stat.get("path").and_then(Json::as_str) != Some(WRAPPER) {
                    return Err(Status::Unavailable);
                }
                stream(session, self)
            }
            (Log::Kernel, Some("kernel")) => stream(session, self),
            _ => Err(Status::Bad),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::object;
    #[test]
    fn log_names_and_bounds_match_the_shipped_filters() {
        let one = |priority| {
            project(&object([
                ("time", Json::Int(1234567890000)),
                ("priority", Json::Int(priority)),
                ("msg", string("<notice>&")),
            ]))
        };
        for (n, prefix) in [
            (0, "kern.emerg"),
            (29, "daemon.notice"),
            (120, "cron.emerg"),
            (191, "local7.debug"),
        ] {
            assert_eq!(
                one(n),
                Some(Json::Array(vec![
                    Json::Int(1234567890000),
                    string(format!("{prefix}: <notice>&"))
                ]))
            );
        }
        assert!(one(-1).is_none() && one(192).is_none());
        assert!(project(&Json::Null).is_none());
    }
}
