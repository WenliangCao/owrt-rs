//! Interactive service dispatcher. Shell bodies installed by independent
//! packages remain executable; the dispatcher never sources them.
use crate::wire::{request, service_args};
use owrt_ubus::json::Json;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

const INIT: &str = "/etc/init.d";

fn running(reply: &Json, name: &str) -> bool {
    let Some(Json::Object(instances)) = reply.get(name).and_then(|v| v.get("instances")) else {
        return false;
    };
    let mut states = instances
        .iter()
        .filter_map(|(_, instance)| instance.get("running"))
        .peekable();
    states.peek().is_some() && states.all(|x| matches!(x, Json::Bool(true)))
}

pub fn run(mut args: impl Iterator<Item = OsString>) -> io::Result<u8> {
    let name = args.next().unwrap_or_default();
    if !name.is_empty() {
        let path = Path::new(&name);
        if path.file_name() == Some(name.as_os_str()) {
            let path = Path::new(INIT).join(path);
            if path.is_file() {
                let err = Command::new(path).args(args).exec();
                return Ok(if err.kind() == io::ErrorKind::NotFound {
                    127
                } else {
                    126
                });
            }
        }
        println!("Service \"{}\" not found:", name.to_string_lossy());
        return Ok(1);
    }
    let mut entries = fs::read_dir(INIT)?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<Result<Vec<_>, _>>()?;
    entries.retain(|n| !n.as_encoded_bytes().starts_with(b"."));
    entries.sort_unstable();
    let mut out = io::stdout().lock();
    writeln!(out, "Usage: service <service> [command]")?;
    for name in entries {
        let path = Path::new(INIT).join(&name);
        let mut boot = Command::new(&path)
            .arg("enabled")
            .stderr(Stdio::inherit())
            .output()
            .map_or_else(
                |_| "disabled".to_owned(),
                |result| {
                    let state = if result.status.success() {
                        "enabled"
                    } else {
                        "disabled"
                    };
                    format!("{}{state}", String::from_utf8_lossy(&result.stdout))
                },
            );
        while boot.ends_with('\n') {
            boot.pop();
        }
        let status = name.to_str().is_some_and(|name| {
            let mut query = service_args(name, None);
            query.msg_bool("verbose", true);
            request("service", "list", &query).is_ok_and(|reply| running(&reply, name))
        });
        let status = if status { "running" } else { "stopped" };
        writeln!(out, "{:<30}\t{boot:>10}\t{status:>10}", path.display())?;
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;

    #[test]
    fn listing_requires_at_least_one_running_instance_and_no_stopped_instances() {
        for (instances, expected) in [
            ("{}", false),
            (r#"{"a":{"running":true},"b":{"running":true}}"#, true),
            (r#"{"a":{"running":true},"b":{"running":false}}"#, false),
            (r#"{"a":{},"b":{"running":true}}"#, true),
            (r#"{"a":{"running":false}}"#, false),
        ] {
            let reply = parse(&format!(r#"{{"demo":{{"instances":{instances}}}}}"#)).unwrap();
            assert_eq!(running(&reply, "demo"), expected);
            assert!(!running(&reply, "other"));
        }
    }
}
