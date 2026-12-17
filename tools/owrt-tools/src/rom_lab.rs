//! Run native entry-point differentials inside a pinned, diskless ARM guest.
//! Neither mount the ROM nor run a supplied ELF on the host.

use crate::util::{self, bail, ensure, Error, Result, TempDir};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const KERNEL: &str = "2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0";
const STOCK: &str = "3e3586d8e75fe01e399edddeb1cff094b22f6d2786146c348b8b2f7167cf48d0";
const RELEASE: &str = "5399f7292722455ad03fd9f278c1e0a1f361fcca009dc500515c88eeb2d56982";

// newc, uid/gid/mtime=0. No extraction, no following ROM symlinks, no
// privileged operations. Refuse an unexpected archive before booting it.
#[derive(Default)]
struct Ram {
    data: Vec<u8>,
    inode: u32,
}

impl Ram {
    fn append(&mut self, data: &[u8]) {
        self.data.extend_from_slice(data);
        self.data.resize(self.data.len().next_multiple_of(4), 0);
    }

    fn entry(&mut self, name: &str, mode: u32, contents: &[u8], device: (u32, u32)) -> Result<()> {
        ensure!(
            self.data.len() + contents.len() < 64 << 20 && self.inode < 8192,
            "oversize trial"
        );
        self.inode += 1;
        self.data.extend_from_slice(b"070701");
        let fields = [
            self.inode,
            mode,
            0,
            0,
            1,
            0,
            contents.len() as u32,
            0,
            0,
            device.0,
            device.1,
            name.len() as u32 + 1,
            0,
        ];
        for field in fields {
            write!(self.data, "{field:08x}")?;
        }
        self.data.extend_from_slice(name.as_bytes());
        self.append(&[0]);
        self.append(contents);
        Ok(())
    }

    fn visit(&mut self, root: &Path, prefix: &str, depth: usize) -> Result<()> {
        ensure!(depth < 32, "unexpected ROM depth");
        let mut files = fs::read_dir(root.join(prefix))?.collect::<std::io::Result<Vec<_>>>()?;
        files.sort_by_key(fs::DirEntry::file_name);
        for file in files {
            let name = file
                .file_name()
                .into_string()
                .map_err(|_| Error::new("invalid ROM filename"))?;
            let path = format!("{prefix}{name}");
            let mode = file.file_type()?;
            match path.as_str() {
                "dev" | "lib/firmware" | "lib/modules" | "etc/dropbear" | "root" | "rom"
                | "mnt" | "overlay" | "etc/shadow" => continue,
                _ if mode.is_symlink() => {
                    let target = fs::read_link(file.path())?;
                    self.entry(
                        &path,
                        0o120777,
                        target.as_os_str().as_encoded_bytes(),
                        (0, 0),
                    )?;
                }
                _ if mode.is_dir() => {
                    self.entry(&path, 0o040755, &[], (0, 0))?;
                    self.visit(root, &format!("{path}/"), depth + 1)?;
                }
                _ if mode.is_file() => {
                    let meta = file.metadata()?;
                    ensure!(meta.len() < 32 << 20, "unexpected ROM file size");
                    let permissions = meta.permissions().mode() & 0o777;
                    self.entry(
                        &path,
                        0o100000 | permissions,
                        &fs::read(file.path())?,
                        (0, 0),
                    )?;
                }
                _ => bail!("unexpected ROM file type"),
            }
        }
        Ok(())
    }

    fn image(root: &Path, init: &[u8], candidate: &[u8]) -> Result<Vec<u8>> {
        ensure!(
            root.is_dir()
                && !root.is_symlink()
                && root.join("etc/openwrt_release").is_file()
                && root.join("bin/ipcalc.sh").is_file(),
            "expected extracted, read-only public ROM"
        );
        let mut ram = Self::default();
        ram.visit(root, "", 0)?;
        let digest = util::sha256_bytes(&ram.data);
        let arm = match digest.as_str() {
            STOCK => "stock-25.12.6",
            RELEASE => "v0.4.1",
            _ => bail!("ROM content or mode drift: {digest}"),
        };
        println!("ROM {arm} projection {digest}");
        ram.entry("dev", 0o040755, &[], (0, 0))?;
        for (name, device) in [
            ("console", (5, 1)),
            ("null", (1, 3)),
            ("urandom", (1, 9)),
            ("random", (1, 8)),
            ("zero", (1, 5)),
            ("kmsg", (1, 11)),
        ] {
            ram.entry(&format!("dev/{name}"), 0o020600, &[], device)?;
        }
        ram.entry("etc/shadow", 0o100600, b"root:*:0:0:99999:7:::\n", (0, 0))?;
        ram.entry("etc/disposable-integration", 0o100400, b"ram\n", (0, 0))?;
        ram.entry("init", 0o100755, init, (0, 0))?;
        ram.entry("usr/libexec/system-rs", 0o100755, candidate, (0, 0))?;
        ram.entry("TRAILER!!!", 0, &[], (0, 0))?;
        Ok(ram.data)
    }
}

fn build() -> Result<(Vec<u8>, Vec<u8>)> {
    let output = Command::new("sh")
        .args([
            "tools/cargo.sh",
            "build",
            "--locked",
            "--release",
            "--target",
            "aarch64-unknown-linux-musl",
            "--manifest-path",
            "components/system/Cargo.toml",
            "--bin",
            "system-rs",
            "--example",
            "rom",
            "--message-format=json-render-diagnostics",
        ])
        .stderr(std::process::Stdio::inherit())
        .output()?;
    ensure!(output.status.success(), "ARM candidate build failed");
    let mut init = None;
    let mut candidate = None;
    for line in output
        .stdout
        .split(|&v| v == b'\n')
        .filter(|v| !v.is_empty())
    {
        let record: Value = serde_json::from_slice(line)?;
        if record["reason"] != "compiler-artifact" {
            continue;
        }
        let Some(path) = record["executable"].as_str() else {
            continue;
        };
        let slot = match record["target"]["name"].as_str() {
            Some("rom") => &mut init,
            Some("system-rs") => &mut candidate,
            _ => continue,
        };
        let bytes = fs::read(path)?;
        ensure!(
            slot.is_none()
                && bytes.starts_with(b"\x7fELF\x02\x01")
                && bytes.get(18..20) == Some(&[183, 0]),
            "unexpected ARM executable"
        );
        println!(
            "{} {} bytes {}",
            record["target"]["name"],
            bytes.len(),
            util::sha256_bytes(&bytes)
        );
        *slot = Some(bytes);
    }
    init.zip(candidate)
        .ok_or_else(|| Error::new("missing ARM artifacts"))
}

// A matched filesystem comparison, not a release image. Never follow the
// absolute links in an extracted ROM into the CI host.
fn footprint(root: &Path, candidate: &[u8]) -> Result<()> {
    let dir = TempDir::try_new("rom-size")?;
    util::set_mode(dir.path(), 0o700)?;
    let tree = dir.path().join("tree");
    ensure!(
        Command::new("cp")
            .args(["-a", "--"])
            .arg(root)
            .arg(&tree)
            .status()?
            .success(),
        "copy ROM"
    );
    let squash = |name: &str| -> Result<(u64, String)> {
        let path = dir.path().join(name);
        let status = Command::new("mksquashfs")
            .arg(&tree)
            .arg(&path)
            .args([
                "-comp",
                "xz",
                "-b",
                "262144",
                "-processors",
                "1",
                "-noappend",
                "-no-xattrs",
                "-all-root",
                "-mkfs-time",
                "1",
                "-all-time",
                "1",
                "-nopad",
                "-quiet",
                "-no-progress",
            ])
            .env_remove("SOURCE_DATE_EPOCH")
            .status()?;
        ensure!(status.success(), "mksquashfs failed");
        Ok((fs::metadata(&path)?.len(), util::sha256_file(&path)?))
    };
    let baseline = squash("A")?;
    ensure!(baseline == squash("AA")?, "non-reproducible baseline");
    let trial_root = tree.canonicalize()?;
    let target = |name: &str| -> Result<std::path::PathBuf> {
        let dest = trial_root.join(name);
        let parent = dest.parent().ok_or_else(|| Error::new("no parent"))?;
        ensure!(
            parent.canonicalize()? == parent,
            "unexpected parent symlink"
        );
        Ok(dest)
    };
    let exe = target("usr/libexec/system-rs")?;
    fs::File::create_new(&exe)?.write_all(candidate)?;
    util::set_mode(&exe, 0o755)?;
    let retained = squash("retained")?;
    for name in [
        "bin/ipcalc.sh",
        "lib/netifd/dhcp-get-server.sh",
        "sbin/ifup",
        "sbin/ifdown",
        "sbin/ifstatus",
        "sbin/devstatus",
    ] {
        let new = dir.path().join("new-link");
        std::os::unix::fs::symlink("/usr/libexec/system-rs", &new)?;
        fs::rename(new, target(name)?)?;
    }
    let trial = squash("B")?;
    ensure!(trial == squash("BB")?, "non-reproducible candidate");
    println!(
        "squashfs bytes: baseline={} retained={} replaced={}",
        baseline.0, retained.0, trial.0
    );
    Ok(())
}

pub fn main(args: &[String]) -> Result<i32> {
    let size = args.first().is_some_and(|s| s == "--size");
    let args = &args[usize::from(size)..];
    let Some((kernel, roots)) = args.split_first().filter(|(_, r)| !r.is_empty()) else {
        bail!("usage: rom-lab [--size] KERNEL PUBLIC_ROOT...");
    };
    let kernel = fs::read(kernel)?;
    ensure!(
        util::sha256_bytes(&kernel) == KERNEL,
        "unexpected ARM test kernel"
    );
    let (init, candidate) = build()?;
    let tmp = TempDir::try_new("rom-lab")?;
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700))?;
    let image = tmp.path().join("ram.cpio");
    let boot = tmp.path().join("kernel");
    fs::write(&boot, kernel)?;
    for root in roots {
        fs::write(&image, Ram::image(Path::new(root), &init, &candidate)?)?;
        if size {
            footprint(Path::new(root), &candidate)?;
        }
        let mut argv = util::strings([
            "qemu-system-aarch64",
            "-machine",
            "virt",
            "-cpu",
            "cortex-a53",
            "-smp",
            "2",
            "-m",
            "256",
            "-accel",
            "tcg,tb-size=16",
            "-nodefaults",
            "-display",
            "none",
            "-monitor",
            "none",
            "-serial",
            "stdio",
            "-nic",
            "none",
            "-no-reboot",
            "-append",
            "console=ttyAMA0 rdinit=/init quiet panic=1 owrt_trial=1",
        ]);
        argv.extend([
            "-kernel".into(),
            util::display(&boot),
            "-initrd".into(),
            util::display(&image),
        ]);
        let result = util::run_timeout(&argv, None, Duration::from_secs(240))?;
        let log = result.text();
        for row in log.lines().filter(|s| s.starts_with("trial: ")) {
            println!("{row}");
        }
        ensure!(
            result.code == 0 && log.lines().filter(|s| *s == "trial: PASS").count() == 1,
            "incomplete trial; QEMU exit {}: {}",
            result.code,
            String::from_utf8_lossy(&result.stderr)
        );
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn newc_alignment_devices_and_drift() {
        let mut image = Ram::default();
        image.entry("dev/null", 0o020600, &[], (1, 3)).unwrap();
        assert_eq!(image.data.len(), 120);
        assert_eq!(&image.data[78..110], b"00000001000000030000000900000000");
        assert_eq!(&image.data[110..], b"dev/null\0\0");
        let tmp = TempDir::new("rom-negative");
        assert!(Ram::image(tmp.path(), &[], &[]).is_err());
    }
}
