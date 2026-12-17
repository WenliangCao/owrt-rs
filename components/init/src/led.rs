//! One-shot LED service. There is no managed process and no service.set:
//! the observable state is the ordered sysfs writes and restoration file.

pub(crate) mod command;
mod dt;
mod state;
#[cfg(test)]
mod tests;
mod trigger;

use crate::config::{get, load};
use crate::{Operation, Unit, help};
use owrt_uci::Section;
use rustix::fs::{Mode, OFlags, open};
use state::Snapshot;
use std::fs::{self, File};
use std::io::{self, Error, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

struct Led(PathBuf);

fn name(v: &str) -> io::Result<&str> {
    if matches!(v, "" | "." | "..")
        || v.bytes()
            .any(|b| b.is_ascii_whitespace() || matches!(b, b'/' | 0))
    {
        return Err(Error::other("invalid LED name"));
    }
    Ok(v)
}

fn read(path: &Path) -> io::Result<String> {
    Ok(fs::read_to_string(path)?.trim_end_matches('\n').into())
}

impl Led {
    fn write(&self, attr: &str, value: &str) -> io::Result<()> {
        if value.contains(['\r', '\n', '\0']) {
            return Err(Error::other("invalid LED attribute value"));
        }
        let flags = OFlags::WRONLY | OFlags::TRUNC | OFlags::CLOEXEC | OFlags::NOFOLLOW;
        let mut file = File::from(open(self.0.join(attr), flags, Mode::empty())?);
        file.write_all(format!("{value}\n").as_bytes())
    }

    fn optional(&self, attr: &str, value: &str) -> io::Result<()> {
        if self.0.join(attr).try_exists()? {
            self.write(attr, value)?;
        }
        Ok(())
    }
}

fn for_all(root: &Path, blink: bool) -> io::Result<()> {
    let mut entries = fs::read_dir(root)?
        .map(|entry| entry.map(|v| v.path()))
        .collect::<io::Result<Vec<_>>>()?;
    entries.sort_unstable();
    let mut failure = None;
    for entry in entries {
        let led = Led(entry);
        if let Err(e) = led.write("brightness", "0") {
            failure.get_or_insert(e);
        }
        if blink && let Err(e) = led.write("trigger", "timer") {
            failure.get_or_insert(e);
        }
    }
    failure.map_or(Ok(()), Err)
}

fn apply(
    root: &Path,
    state: &Path,
    sections: &[Section],
    which: Option<&str>,
    mut saved: Vec<Snapshot>,
) -> io::Result<()> {
    let wanted = |s: &str| which.is_none_or(|w| w == s);
    for snapshot in saved.iter().filter(|r| wanted(&r.sysfs)) {
        snapshot.restore(root)?;
    }
    saved.retain(|r| !wanted(&r.sysfs));
    state::publish(state, &saved)?;
    let mut failure = None;
    for s in sections.iter().filter(|s| s.ty == "led") {
        let id = get(Some(s), "sysfs", "");
        if id.is_empty() || !wanted(id) {
            continue;
        }
        let led = Led(root.join(name(id)?));
        if !led.0.join("brightness").try_exists()? {
            continue;
        }
        // Preserve duplicate assignments in section order. The next one may
        // select another trigger on the very same physical LED.
        match Snapshot::capture(&led, id) {
            Ok(row) => saved.push(row),
            Err(e) => {
                failure.get_or_insert(e);
                continue;
            }
        }
        state::publish(state, &saved)?;
        if let Err(e) = led.configure(s, id) {
            failure.get_or_insert(e);
        }
    }
    failure.map_or(Ok(()), Err)
}

fn start(root: &Path, which: Option<&str>) -> io::Result<()> {
    let sections = load("system")?;
    let system = sections.iter().rfind(|s| s.ty == "system");
    if get(system, "leds_off", "") == "1" {
        return for_all(root, false);
    }
    for s in sections.iter().filter(|s| s.ty == "led") {
        let trigger = name(get(Some(s), "trigger", "none"))?;
        let plugin = Path::new("/usr/libexec/led-trigger").join(trigger);
        if plugin.try_exists()? {
            return Err(Error::other(
                "external LED trigger requires its own provider",
            ));
        }
    }
    let directory = fs::metadata("/var/run")?;
    if !directory.is_dir() || directory.uid() != 0 || directory.mode() & 0o022 != 0 {
        return Err(Error::other("untrusted LED state directory"));
    }
    let state = Path::new("/var/run/led.state");
    let saved = state::load(state)?;
    apply(root, state, &sections, which, saved)
}

pub fn run(script: &str, action: &str, which: Option<&str>) -> io::Result<u8> {
    let root = Path::new("/sys/class/leds");
    match action {
        "start" | "restart" | "boot" => start(root, which)?,
        "reload" => start(root, None)?,
        "stop" | "shutdown" | "depends" => {}
        "turnon" => {
            for_all(root, false)?;
            dt::done(Path::new("/proc/device-tree"), root)?;
            start(root, None)?;
        }
        "turnoff" => for_all(root, false)?,
        "blink" => for_all(root, true)?,
        _ => help(script, Unit::Once(Operation::Led)),
    }
    Ok(0)
}
