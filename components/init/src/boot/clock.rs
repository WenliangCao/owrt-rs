//! S00 has no reliable network time yet. Load the UTC RTC first, then
//! advance (never intentionally rewind) to the newest regular file in /etc.

use super::status;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const RTC: &str = "/dev/rtc0";
const HWCLOCK: &str = "/sbin/hwclock";

fn transfer(direction: &str) -> io::Result<u8> {
    if !Path::new(RTC).exists() || !Path::new(HWCLOCK).exists() {
        return Ok(1);
    }
    status(Command::new(HWCLOCK).args([direction, "-u", "-f", RTC]))
}

pub(super) fn load() -> io::Result<u8> {
    transfer("-s")
}

pub(super) fn save() -> io::Result<u8> {
    let result = transfer("-w")?;
    if result != 0 {
        return Ok(result);
    }
    let date = Command::new("/bin/date").output()?;
    let text = String::from_utf8_lossy(&date.stdout);
    status(
        Command::new("/usr/bin/logger")
            .args(["-t", "sysfixtime"])
            .arg(format!("saved '{}' to {RTC}", text.trim_end_matches('\n'))),
    )
}

fn newest(root: &Path) -> io::Result<Option<i64>> {
    let mut pending = vec![root.to_path_buf()];
    let mut latest = None;
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let meta = match entry.metadata() {
                Ok(meta) => meta,
                // A transient file can disappear between listing and stat.
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            if meta.is_dir() {
                pending.push(entry.path());
            } else if meta.is_file() {
                latest = latest.max(Some(meta.mtime()));
            }
        }
    }
    Ok(latest)
}

pub(super) fn boot() -> io::Result<u8> {
    // The file floor is still needed on a machine without an RTC.
    let _ = load();
    let Some(floor) = newest(Path::new("/etc"))? else {
        return Ok(0);
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    if floor <= 0 || floor as u64 <= now.as_secs() {
        return Ok(0);
    }
    let result = status(Command::new("/bin/date").arg("-s").arg(format!("@{floor}")))?;
    if result != 0 {
        // Do not persist an uncorrected clock or report a successful save.
        return Ok(result);
    }
    save()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::time::Duration;
    #[test]
    fn floor_uses_whole_names_but_not_links_or_directory_timestamps() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("owrt-clock-{}", std::process::id()));
        fs::create_dir(&root)?;
        fs::create_dir(root.join("etc"))?;
        assert_eq!(newest(&root.join("etc"))?, None);
        for (p, t) in [("etc/a", 5), ("etc/with space", 7), ("other", 9)] {
            let f = fs::File::create(root.join(p))?;
            f.set_modified(UNIX_EPOCH + Duration::from_secs(t))?;
        }
        symlink("../other", root.join("etc/link"))?;
        symlink(".", root.join("etc/cycle"))?;
        assert_eq!(newest(&root.join("etc"))?, Some(7));
        fs::remove_dir_all(root)
    }
}
