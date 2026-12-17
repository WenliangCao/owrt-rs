//! S11. Kernel defaults precede distribution fragments, which in turn
//! precede the local configuration. The existing sysctl applet owns its
//! configuration language, including dotted interface names and -e.

use super::status;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(PartialEq, Eq, Debug)]
enum Memory {
    Small,
    Medium,
    Large,
}

impl Memory {
    fn read(text: &str) -> Self {
        let total = text.lines().find_map(|line| {
            line.strip_prefix("MemTotal:")?
                .split_ascii_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        });
        match total.unwrap_or(0) {
            ..=32768 => Self::Small,
            32769..=65536 => Self::Medium,
            _ => Self::Large,
        }
    }

    fn minimum(&self) -> &'static [u8] {
        match self {
            Self::Small => b"1024",
            Self::Medium => b"8192",
            Self::Large => b"16384",
        }
    }
}

fn write(path: &Path, bytes: &[u8]) {
    // Optional sysctls can be absent or go away during enumeration. Do not
    // create them. A missing optional key cannot suppress later fragments.
    if let Err(e) = OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .and_then(|mut handle| handle.write_all(bytes))
    {
        eprintln!("{}: {e}", path.display());
    }
}

fn sorted(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    let mut paths = vec![];
    for entry in entries {
        let entry = entry?;
        if !entry.file_name().as_bytes().starts_with(b".") {
            paths.push(entry.path());
        }
    }
    paths.sort_unstable();
    Ok(paths)
}

fn defaults(sys: &Path, memory: Memory) -> io::Result<()> {
    write(&sys.join("vm/min_free_kbytes"), memory.minimum());
    if memory == Memory::Small {
        for stem in [
            "ipv4/ipfrag",
            "ipv6/ip6frag",
            "netfilter/nf_conntrack_frag6",
        ] {
            write(&sys.join(format!("net/{stem}_low_thresh")), b"393216");
            write(&sys.join(format!("net/{stem}_high_thresh")), b"524288");
        }
    }
    let conf = sys.join("net/ipv6/conf");
    if conf.is_dir() {
        // Set inheritance before enumerating the interfaces. The subsequent
        // glob includes default a second time on the original system.
        write(&conf.join("default/accept_ra"), b"0\n");
        for iface in sorted(&conf)? {
            let path = iface.join("accept_ra");
            if path.exists() {
                write(&path, b"0\n");
            }
        }
    }
    Ok(())
}

fn apply_file(path: &Path) -> io::Result<u8> {
    if !path.is_file() {
        return Ok(1);
    }
    status(
        Command::new("/sbin/sysctl")
            .args(["-e", "-p"])
            .arg(path)
            .stdout(Stdio::null()),
    )
}

pub(super) fn apply() -> io::Result<u8> {
    let memory = Memory::read(&fs::read_to_string("/proc/meminfo")?);
    defaults(Path::new("/proc/sys"), memory)?;
    for path in sorted(Path::new("/etc/sysctl.d"))? {
        if path.extension().is_some_and(|ext| ext == "conf") {
            apply_file(&path)?;
        }
    }
    // The original returns the result of this final test/load, even when
    // all earlier files succeeded but the local file did not exist.
    apply_file(Path::new("/etc/sysctl.conf"))
}

// Select the interface component literally, leaving sysctl grammar and
// device-specific key translation with the installed BusyBox applet.
fn interface_lines(data: &[u8], name: &[u8]) -> Vec<u8> {
    let mut matched = Vec::new();
    if name.is_empty() || name.contains(&b'/') || name.iter().any(u8::is_ascii_whitespace) {
        return matched;
    }
    let mut needle = Vec::with_capacity(name.len() + 2);
    needle.push(b'.');
    needle.extend_from_slice(name);
    needle.push(b'.');
    for line in data.split_inclusive(|c| *c == b'\n') {
        let start = line.trim_ascii_start();
        let Some(key) = start.strip_prefix(b"net.") else {
            continue;
        };
        let key = key
            .split(|c| *c == b'=')
            .next()
            .unwrap_or_default()
            .trim_ascii_end();
        if key.windows(needle.len()).any(|part| part == needle) {
            matched.extend_from_slice(line);
            if !line.ends_with(b"\n") {
                matched.push(b'\n');
            }
        }
    }
    matched
}

fn apply_interface_file(lines: &[u8]) -> io::Result<u8> {
    let mut sysctl = Command::new("/sbin/sysctl")
        .args(["-e", "-p", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let Some(output) = sysctl.stdout.take() else {
        let _ = sysctl.wait();
        return Err(io::Error::other("missing sysctl stdout"));
    };
    let logger = Command::new("/usr/bin/logger")
        .args(["-t", "sysctl"])
        .stdin(output)
        .spawn();
    if let Some(mut input) = sysctl.stdin.take() {
        let _ = input.write_all(lines);
    }
    // The original pipeline uses logger's status, not sysctl's.
    let _ = sysctl.wait();
    let result = logger?.wait()?;
    Ok(result.code().unwrap_or(1) as u8)
}

pub(crate) fn apply_interface() -> io::Result<u8> {
    if std::env::var_os("ACTION").as_deref() != Some(std::ffi::OsStr::new("add")) {
        return Ok(1);
    }
    let name = std::env::var_os("DEVICENAME").unwrap_or_default();
    if name.is_empty() {
        return Ok(0);
    }
    let mut files = sorted(Path::new("/etc/sysctl.d"))?;
    files.retain(|entry| entry.extension().is_some_and(|ext| ext == "conf"));
    files.push(PathBuf::from("/etc/sysctl.conf"));
    let mut result = 0;
    for path in files.into_iter().filter(|path| path.is_file()) {
        result = apply_interface_file(&interface_lines(&fs::read(path)?, name.as_bytes()))?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_only_the_literal_device_in_kernel_keys() {
        let input = b"  net.ipv6.conf.eth0.3.accept_ra=0\nnet.ipv6.conf.eth0x3.accept_ra=1\nvm.example=net.x.eth0.3.value\nnet.ipv4.conf.all.foo=net.x.eth0.3.value";
        assert_eq!(
            interface_lines(input, b"eth0.3"),
            b"  net.ipv6.conf.eth0.3.accept_ra=0\n"
        );
        assert!(interface_lines(input, b"").is_empty());
    }

    #[test]
    fn strict_memory_thresholds() {
        for (total, expected) in [
            (32768, Memory::Small),
            (32769, Memory::Medium),
            (65536, Memory::Medium),
            (65537, Memory::Large),
        ] {
            let info = format!("MemFree: 1024 kB\nMemTotal:   {total} kB\n");
            assert_eq!(Memory::read(&info), expected);
        }
    }

    #[test]
    fn defaults_and_order_without_host_sysctls() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("owrt-sysctl-{}", std::process::id()));
        fs::create_dir(&root)?;
        let conf = root.join("net/ipv6/conf");
        for sub in ["vm", "net/ipv4", "net/netfilter"] {
            fs::create_dir_all(root.join(sub))?;
        }
        for sub in ["wan.2", "default", "all", ".ignored"] {
            fs::create_dir_all(conf.join(sub))?;
            fs::write(conf.join(sub).join("accept_ra"), "2")?;
        }
        for attr in [
            "vm/min_free_kbytes",
            "net/ipv4/ipfrag_high_thresh",
            "net/ipv6/ip6frag_low_thresh",
        ] {
            fs::write(root.join(attr), "0")?;
        }
        assert_eq!(
            sorted(&conf)?,
            ["all", "default", "wan.2"].map(|s| conf.join(s))
        );
        defaults(&root, Memory::Medium)?;
        assert_eq!(fs::read(root.join("vm/min_free_kbytes"))?, b"8192");
        assert_eq!(fs::read(root.join("net/ipv4/ipfrag_high_thresh"))?, b"0");
        defaults(&root, Memory::Small)?;
        assert_eq!(fs::read(root.join("vm/min_free_kbytes"))?, b"1024");
        assert_eq!(
            fs::read(root.join("net/ipv4/ipfrag_high_thresh"))?,
            b"524288"
        );
        assert_eq!(
            fs::read(root.join("net/ipv6/ip6frag_low_thresh"))?,
            b"393216"
        );
        assert!(!root.join("net/ipv4/ipfrag_low_thresh").exists());
        assert_eq!(fs::read(conf.join("wan.2/accept_ra"))?, b"0\n");
        assert_eq!(fs::read(conf.join(".ignored/accept_ra"))?, b"2");
        fs::remove_dir_all(root)
    }
}
