//! Read the legacy four-column state format, but match names literally.
//! A failed publication must not leave a truncated journal.
use super::{Led, name, read};
use rustix::fs::{Mode, OFlags, open};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Error, ErrorKind, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub sysfs: String,
    trigger: String,
    brightness: u32,
    color: Vec<u32>,
}

fn number(raw: &str) -> io::Result<u32> {
    raw.parse()
        .map_err(|_| Error::other("invalid LED state number"))
}

impl Snapshot {
    pub(super) fn parse(line: &str) -> io::Result<Self> {
        let mut columns = line.split_ascii_whitespace();
        let sysfs = name(columns.next().unwrap_or_default())?;
        let trigger = name(columns.next().unwrap_or_default())?;
        let brightness = number(columns.next().unwrap_or_default())?;
        let mut color = vec![];
        if let Some(values) = columns.next() {
            for value in values.split(':') {
                color.push(number(value)?);
            }
        }
        if columns.next().is_some() {
            return Err(Error::other("unexpected LED state column"));
        }
        Ok(Self {
            sysfs: sysfs.into(),
            trigger: trigger.into(),
            brightness,
            color,
        })
    }

    fn save(&self, out: &mut impl Write) -> io::Result<()> {
        write!(out, "{} {} {}", self.sysfs, self.trigger, self.brightness)?;
        for (i, value) in self.color.iter().enumerate() {
            let delimiter = if i == 0 { ' ' } else { ':' };
            write!(out, "{delimiter}{value}")?;
        }
        writeln!(out)
    }

    pub fn capture(led: &Led, sysfs: &str) -> io::Result<Self> {
        let active = read(&led.0.join("trigger"))?;
        let trigger = active
            .split_ascii_whitespace()
            .find_map(|v| v.strip_prefix('[')?.strip_suffix(']'))
            .ok_or_else(|| Error::other("LED has no active trigger"))?;
        let brightness = number(&read(&led.0.join("brightness"))?)?;
        let mut color = vec![];
        let path = led.0.join("multi_intensity");
        if path.try_exists()? {
            for v in read(&path)?.split_ascii_whitespace() {
                color.push(number(v)?);
            }
        }
        Ok(Self {
            sysfs: name(sysfs)?.into(),
            trigger: name(trigger)?.into(),
            brightness,
            color,
        })
    }

    pub fn restore(&self, root: &Path) -> io::Result<()> {
        let led = Led(root.join(&self.sysfs));
        led.optional("trigger", &self.trigger)?;
        led.optional("brightness", &self.brightness.to_string())?;
        if !self.color.is_empty() {
            let values: Vec<_> = self.color.iter().map(u32::to_string).collect();
            led.optional("multi_intensity", &values.join(" "))?;
        }
        Ok(())
    }
}

pub(super) fn load(path: &Path) -> io::Result<Vec<Snapshot>> {
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOFOLLOW;
    let mut file = match open(path, flags, Mode::empty()) {
        Ok(file) => File::from(file),
        Err(rustix::io::Errno::NOENT) => return Ok(vec![]),
        Err(e) => return Err(e.into()),
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != 0 || meta.mode() & 0o022 != 0 || meta.nlink() != 1 {
        return Err(Error::other("untrusted LED state file"));
    }
    let mut data = String::new();
    file.read_to_string(&mut data)?;
    data.lines().map(Snapshot::parse).collect()
}

pub(super) fn publish(path: &Path, saved: &[Snapshot]) -> io::Result<()> {
    if saved.is_empty() {
        return match fs::remove_file(path) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let tmp = path.with_extension(format!("new.{}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = saved
        .iter()
        .try_for_each(|row| row.save(&mut file))
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_round_trip_and_malformed_input() -> io::Result<()> {
        for line in ["blue:wan none 1", "wifi.1 netdev 255 0:128:255"] {
            let record = Snapshot::parse(line)?;
            let mut out = Vec::new();
            record.save(&mut out)?;
            assert_eq!(out, format!("{line}\n").as_bytes());
        }
        for line in [
            "../led timer 2",
            "x timer -1",
            "x timer 0 extra",
            "red none 0 1::3",
            "x none 0 1:0 tail",
        ] {
            assert!(Snapshot::parse(line).is_err());
        }
        Ok(())
    }
}
