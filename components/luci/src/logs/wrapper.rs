//! The syslog fallback is also an installed, independently ACL'd applet.
//! Select the first system section using the same UCI view as the CLI.
use owrt_uci::{Context, file, show::Show};
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

fn configured() -> Option<OsString> {
    let mut ctx = Context::new();
    if let Some(dir) = std::env::var("UCI_CONFIG_DIR")
        .ok()
        .filter(|d| !d.is_empty())
    {
        ctx.set_confdir(&dir);
    }
    let index = file::load(&mut ctx, "system").ok()?;
    let core = ctx.root[index].sections.iter().find(|s| s.ty == "system")?;
    let value = &core.options[core.find_option("log_file")?].value;
    let mut path = vec![];
    Show::new(true, b" ").value(&mut path, value, false);
    while path.last() == Some(&b'\n') {
        path.pop();
    }
    Some(OsString::from_vec(path))
}

fn regular(path: &Path) -> io::Result<Option<File>> {
    if !path.is_file() {
        return Ok(None);
    }
    // Do not block on a FIFO substituted between metadata and open.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("log file changed type"));
    }
    Ok(Some(file))
}

pub fn run() -> io::Result<()> {
    if let Some(path) = configured()
        && let Some(mut file) = regular(Path::new(&path))?
    {
        io::copy(&mut file, &mut io::stdout().lock())?;
        return Ok(());
    }
    let reader = if Path::new("/sbin/logread").is_file() {
        "/sbin/logread"
    } else {
        "/usr/sbin/logread"
    };
    Err(Command::new(reader).args(["-e", "^"]).exec())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directories_and_character_devices_are_not_log_files() {
        assert!(regular(Path::new("/")).unwrap().is_none());
        assert!(regular(Path::new("/dev/null")).unwrap().is_none());
    }
}
