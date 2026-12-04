use crate::state::ForceOverride;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

pub trait NetControl {
    fn tunnel_is_up(&self) -> bool;
    fn ensure_tunnel_up(&self) -> io::Result<()>;
    fn is_warp_active(&self) -> io::Result<bool>;
    fn activate_warp(&self) -> io::Result<()>;
    fn deactivate_warp(&self) -> io::Result<()>;
    fn cleanup(&self) -> io::Result<()>;
    fn wg_latest_handshakes(&self) -> io::Result<String>;
}

#[derive(Debug, Clone)]
pub struct LinuxNetControl {
    pub dev: String,
    pub table: u32,
    pub priority: u32,
    pub lan_iface: String,
    pub wg_conf: PathBuf,
    pub addr_file: PathBuf,
}

impl LinuxNetControl {
    pub fn new(
        dev: String,
        table: u32,
        priority: u32,
        lan_iface: String,
        wg_conf: PathBuf,
        addr_file: PathBuf,
    ) -> Self {
        Self {
            dev,
            table,
            priority,
            lan_iface,
            wg_conf,
            addr_file,
        }
    }

    fn run<I, S>(&self, program: &str, args: I) -> io::Result<()>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let args = args
            .into_iter()
            .map(|arg| arg.as_ref().to_os_string())
            .collect::<Vec<_>>();
        let output = Command::new(program).args(&args).output()?;
        if output.status.success() {
            Ok(())
        } else {
            let rendered = args
                .iter()
                .map(|arg| arg.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ");
            Err(io::Error::other(format!(
                "{program} {rendered} failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )))
        }
    }
}

impl NetControl for LinuxNetControl {
    fn tunnel_is_up(&self) -> bool {
        let Ok(flags) =
            fs::read_to_string(Path::new("/sys/class/net").join(&self.dev).join("flags"))
        else {
            return false;
        };
        let flags = flags.trim();
        let value = flags.strip_prefix("0x").map_or_else(
            || flags.parse::<u32>().ok(),
            |hex| u32::from_str_radix(hex, 16).ok(),
        );
        value.is_some_and(|flags| flags & 0x1 != 0)
    }

    fn ensure_tunnel_up(&self) -> io::Result<()> {
        if self.tunnel_is_up() {
            return Ok(());
        }
        self.run("ip", ["link", "add", &self.dev, "type", "wireguard"])?;
        let configured = (|| {
            self.run(
                "wg",
                [
                    OsStr::new("setconf"),
                    OsStr::new(&self.dev),
                    self.wg_conf.as_os_str(),
                ],
            )?;
            let address = fs::read_to_string(&self.addr_file)?;
            self.run(
                "ip",
                ["-4", "addr", "add", address.trim(), "dev", &self.dev],
            )?;
            self.run("ip", ["link", "set", &self.dev, "mtu", "1280", "up"])?;
            let table = self.table.to_string();
            self.run(
                "ip",
                [
                    "-4", "route", "replace", "default", "dev", &self.dev, "table", &table,
                ],
            )
        })();
        if configured.is_err() {
            let _ = self.run("ip", ["link", "del", &self.dev]);
        }
        configured
    }

    fn is_warp_active(&self) -> io::Result<bool> {
        let priority = self.priority.to_string();
        let output = Command::new("ip")
            .args(["-4", "rule", "show", "pref", &priority])
            .output()?;
        if !output.status.success() {
            return Err(io::Error::other(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        let needle = format!("lookup {}", self.table);
        Ok(String::from_utf8_lossy(&output.stdout).contains(&needle))
    }

    fn activate_warp(&self) -> io::Result<()> {
        if self.is_warp_active()? {
            return Ok(());
        }
        let priority = self.priority.to_string();
        let table = self.table.to_string();
        self.run(
            "ip",
            [
                "-4",
                "rule",
                "add",
                "iif",
                &self.lan_iface,
                "lookup",
                &table,
                "pref",
                &priority,
            ],
        )
    }

    fn deactivate_warp(&self) -> io::Result<()> {
        if !self.is_warp_active()? {
            return Ok(());
        }
        let priority = self.priority.to_string();
        self.run("ip", ["-4", "rule", "del", "pref", &priority])
    }

    fn cleanup(&self) -> io::Result<()> {
        let priority = self.priority.to_string();
        let _ = Command::new("ip")
            .args(["-4", "rule", "del", "pref", &priority])
            .output();
        let _ = Command::new("ip").args(["link", "del", &self.dev]).output();
        Ok(())
    }

    fn wg_latest_handshakes(&self) -> io::Result<String> {
        let output = Command::new("wg")
            .args(["show", &self.dev, "latest-handshakes"])
            .output()?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(io::Error::other(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ))
        }
    }
}

pub fn read_force_file(path: &Path) -> ForceOverride {
    match fs::read_to_string(path) {
        Ok(text) if text.trim() == "on" => ForceOverride::ForceOn,
        Ok(text) if text.trim() == "off" => ForceOverride::ForceOff,
        _ => ForceOverride::Auto,
    }
}
