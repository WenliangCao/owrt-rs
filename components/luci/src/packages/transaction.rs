//! The helper's process status and the package command's status are
//! different contracts. A completed command, even a failing one, yields
//! one JSON object. Neither command output is a shell argument.
use owrt_ubus::json::Json;
use rustix::fs::{self, Mode, OFlags};
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::os::unix::{fs::MetadataExt, process::ExitStatusExt};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

const LOCK: &str = "/tmp/ipkg.lock";
const PRIVATE: Mode = Mode::RUSR.union(Mode::WUSR);
const LOG_LIMIT: u64 = 1024 * 1024;

pub(super) fn acquire(wait: bool) -> io::Result<File> {
    // Keep the inode: unlink-after-unlock lets a third caller lock a
    // different file while a waiter still holds the original one.
    // This is the single-threaded applet. Deliberately leave this fd
    // inheritable so loss of the CGI parent cannot unlock a live manager.
    let file = File::from(fs::open(
        LOCK,
        OFlags::CREATE | OFlags::WRONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW,
        PRIVATE,
    )?);
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != 0 || meta.nlink() != 1 || meta.mode() & 0o022 != 0 {
        return Err(io::Error::other("invalid package lock"));
    }
    if wait {
        file.lock()?;
    } else {
        file.try_lock()?;
    }
    let current = std::fs::symlink_metadata(LOCK)?;
    if (current.dev(), current.ino()) != (meta.dev(), meta.ino()) {
        return Err(io::Error::other("package lock replaced"));
    }
    Ok(file)
}

fn scratch() -> io::Result<File> {
    Ok(File::from(fs::open(
        "/tmp",
        OFlags::TMPFILE | OFlags::RDWR | OFlags::CLOEXEC,
        PRIVATE,
    )?))
}

fn read_output(mut file: File) -> io::Result<Vec<u8>> {
    file.rewind()?;
    capture(file, LOG_LIMIT)
}

fn capture(input: impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    input.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        data.truncate(limit as usize);
        data.extend_from_slice(b"\n[output truncated]");
    } else {
        while data.last() == Some(&b'\n') {
            data.pop();
        }
    }
    Ok(data)
}

fn describe(cmd: &Command) -> Vec<u8> {
    let name = Path::new(cmd.get_program())
        .file_name()
        .unwrap_or(cmd.get_program());
    let mut line = name.as_encoded_bytes().to_vec();
    let mut positional = 0;
    for arg in cmd.get_args() {
        let word = arg.as_encoded_bytes();
        if !word.starts_with(b"-") {
            positional += 1;
        }
        line.push(b' ');
        line.extend_from_slice(word);
    }
    // pkmcmd contains a separator even if the argument list is empty.
    if positional == 1 {
        line.push(b' ');
    }
    line
}

// The bus codec also carries arbitrary byte strings, but the caller is
// JSON.parse. A bad package diagnostic or a split multi-byte sequence at
// the log boundary must not hide a completed operation's status.
fn display(bytes: Vec<u8>) -> Json {
    Json::Str(
        String::from_utf8(bytes)
            .unwrap_or_else(|bad| String::from_utf8_lossy(bad.as_bytes()).into_owned()),
    )
}

fn reply(
    code: i32,
    command: Option<Vec<u8>>,
    output: Vec<u8>,
    error: Vec<u8>,
) -> io::Result<ExitCode> {
    let mut fields = vec![("code".into(), Json::Int(code.into()))];
    for (key, value) in [
        ("pkmcmd", command.unwrap_or_default()),
        ("stdout", output),
        ("stderr", error),
    ] {
        if !value.is_empty() {
            fields.push((key.into(), display(value)));
        }
    }
    let mut writer = io::stdout().lock();
    writer.write_all(&Json::Object(fields).to_bytes())?;
    writer.write_all(b"\n")?;
    Ok(ExitCode::SUCCESS)
}

pub(super) fn run(
    mut cmd: Command,
    reviewed: Option<(crate::staging::Slot, &str)>,
) -> io::Result<ExitCode> {
    let Ok(lock) = acquire(true) else {
        return reply(255, None, Vec::new(), b"Failed to acquire lock".to_vec());
    };
    // The CGI consumed the ticket before cgi-exec. Check again after
    // any wait and exclude other native uploads until the manager exits.
    if let Some((slot, sha)) = reviewed
        && !slot.uploaded(sha)
    {
        return reply(255, None, Vec::new(), b"Reviewed upload changed".to_vec());
    }
    // Separate anonymous files preserve independent channels even when
    // a package script fills one of them before writing the other.
    let (out, err) = (scratch()?, scratch()?);
    let child = cmd
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(err.try_clone()?)
        .spawn();
    let message = Some(describe(&cmd));
    let status = match child {
        Ok(mut child) => child.wait()?,
        Err(error) => {
            return reply(
                if error.kind() == io::ErrorKind::NotFound {
                    127
                } else {
                    126
                },
                message,
                Vec::new(),
                error.to_string().into_bytes(),
            );
        }
    };
    // The private output files no longer need a shared lock while the
    // CGI consumer drains a potentially large reply.
    drop(lock);
    let mut stderr = read_output(err)?;
    let code = if let Some(signal) = status.signal() {
        if !stderr.is_empty() {
            stderr.push(b'\n');
        }
        let label = match signal {
            15 => "Terminated".to_owned(),
            9 => "Killed".to_owned(),
            _ => format!("Signal {signal}"),
        };
        stderr.extend_from_slice(label.as_bytes());
        128 + signal
    } else {
        status.code().unwrap_or(255)
    };
    reply(code, message, read_output(out)?, stderr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_boundaries_keep_whitespace_and_stay_json_text() {
        assert_eq!(capture(&b" \r\n\n"[..], 4).unwrap(), b" \r");
        let text = capture("A€\n".as_bytes(), 3).unwrap();
        assert_eq!(display(text).as_str(), Some("A�\n[output truncated]"));
        assert_eq!(display(vec![0xff, b'x']).as_str(), Some("�x"));
    }

    #[test]
    fn report_is_display_text_not_a_round_trip_argv() {
        let mut cmd = Command::new("/usr/bin/apk");
        cmd.arg("update");
        assert_eq!(describe(&cmd), b"apk update ");
        cmd.args(["one two", "three"]);
        assert_eq!(describe(&cmd), b"apk update one two three");
    }
}
