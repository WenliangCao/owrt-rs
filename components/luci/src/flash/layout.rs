//! The size hint follows the original view, not the total raw device
//! capacity. It is advisory and never substitutes for platform validation.
use super::{Call, Session, Status, read, string};
use owrt_ubus::status;

#[derive(Debug, Default)]
pub(super) struct Layout {
    pub reset: bool,
    pub platform: bool,
    pub blocks: Vec<(u32, String)>,
    pub bytes: u64,
}

fn fallback(partitions: &str) -> Option<u64> {
    partitions.lines().find_map(|line| {
        let mut cols = line.split_ascii_whitespace();
        let (major, minor, size, name) = (cols.next()?, cols.next()?, cols.next()?, cols.next()?);
        if cols.next().is_some()
            || name.bytes().any(|x| x.is_ascii_digit())
            || ![major, minor, size]
                .iter()
                .all(|col| col.bytes().all(|x| x.is_ascii_digit()))
        {
            return None;
        }
        let kib = size.parse::<u64>().ok()?;
        (kib > 2048).then(|| kib.checked_mul(1024)).flatten()
    })
}
fn mtd(line: &str) -> Option<(u32, &str, Option<u64>)> {
    let (id, rest) = line.strip_prefix("mtd")?.split_once(": ")?;
    if !id.bytes().all(|x| x.is_ascii_digit()) {
        return None;
    }
    let (sizes, name) = rest.strip_suffix('"')?.split_once(" \"")?;
    if name.is_empty() || sizes.is_empty() {
        return None;
    }
    let size = sizes.split_once(' ').and_then(|(len, erase)| {
        if erase.is_empty()
            || ![len, erase].iter().all(|s| {
                s.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            })
        {
            return None;
        }
        u64::from_str_radix(len, 16).ok()
    });
    Some((id.parse().ok()?, name, size))
}
impl Layout {
    fn parse(table: &str, partitions: &str, mounts: &str, platform: bool) -> Self {
        let mut blocks = Vec::new();
        let (mut whole, mut kernel, mut root) = (0_u64, 0_u64, 0_u64);
        for (id, name, size) in table.lines().filter_map(mtd) {
            blocks.push((id, name.to_owned()));
            match (name, size) {
                ("linux" | "firmware", Some(n)) => whole = whole.max(n),
                ("kernel" | "kernel0", Some(n)) => kernel = n,
                ("rootfs" | "rootfs0" | "ubi" | "ubi0", Some(n)) => root = n,
                _ => {}
            }
        }
        let bytes = if whole != 0 {
            whole
        } else if kernel != 0 && root > kernel {
            root.checked_add(kernel).unwrap_or_default()
        } else {
            fallback(partitions).unwrap_or_default()
        };
        Self {
            blocks,
            bytes,
            platform,
            reset: table.contains("\"rootfs_data\"") || mounts.contains("overlayfs:/overlay / "),
        }
    }
    pub fn read(bus: &mut impl Call, s: &Session) -> Result<Self, Status> {
        let platform = match s.invoke(
            bus,
            "file",
            "stat",
            [("path", string("/lib/upgrade/platform.sh"))],
        ) {
            Ok(v) => v.get("type").and_then(|x| x.as_str()) == Some("file"),
            Err(status::NOT_FOUND) => false,
            Err(code) => return Err(Status::Ubus(code)),
        };
        Ok(Self::parse(
            &read(bus, s, "/proc/mtd")?,
            &read(bus, s, "/proc/partitions")?,
            &read(bus, s, "/proc/mounts")?,
            platform,
        ))
    }
    pub fn filename(&self, id: u32, host: &str) -> Result<String, Status> {
        let mut names = self.blocks.iter().filter(|x| x.0 == id);
        let (_, label) = names.next().ok_or(Status::Bad)?;
        if names.next().is_some() {
            return Err(Status::Bad);
        }
        let mut normalized = String::new();
        for c in label.chars() {
            if c.is_ascii_alphanumeric() {
                normalized.push(c)
            } else if !normalized.ends_with('-') {
                normalized.push('-')
            }
        }
        Ok(format!("{}.mtd{id}.{normalized}.bin", host.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn use_whole_then_asymmetric_parts_then_first_whole_device() {
        let disk = "8 1 8192 sda1\n8 3 2048 sr\n8 4 2049 sda\n9 1 12000 sdb";
        let table =
            "mtd1: 0120 1000 \"kernel\"\nmtd3: 0230 1000 \"ubi0\"\nmtd4: 1000 1000 \"rootfs_data\"";
        let a = Layout::parse(table, disk, "", false);
        assert!(a.reset);
        assert_eq!(a.bytes, 0x350);
        assert_eq!(
            Layout::parse(&table.replace("0230", "0110"), disk, "", false).bytes,
            2049 * 1024
        );
        let whole = format!("{table}\nmtd5: 0231 1000 \"firmware\"\nmtd6: 0150 1000 \"linux\"");
        assert_eq!(Layout::parse(&whole, disk, "", false).bytes, 0x231);
        assert_eq!(Layout::parse("", "0 1 99999 mmcblk0", "", false).bytes, 0);
        assert!(Layout::parse("", "", "overlayfs:/overlay / overlay", true).reset);
    }
    #[test]
    fn download_uses_one_current_row_and_normalizes_the_label() {
        let mut a = Layout::parse("mtd3: 123 001 \"Boot & kernel\"", "", "", false);
        assert_eq!(
            a.filename(3, "Atlas\n").unwrap(),
            "Atlas.mtd3.Boot-kernel.bin"
        );
        assert!(a.filename(2, "Atlas").is_err());
        a.blocks.push((3, "alias".to_owned()));
        assert!(a.filename(3, "Atlas").is_err());
    }
}
