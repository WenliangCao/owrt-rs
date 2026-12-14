//! One source for each namespace. Entering a namespace is not creating one.
use crate::{
    Result, bad,
    policy::{Object, absolute},
};
use rustix::thread::LinkNameSpaceType as Link;
use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Kind {
    User,
    Mount,
    Ipc,
    Uts,
    Net,
    Cgroup,
    Pid,
    Time,
}

impl Kind {
    fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "net" | "network" => Self::Net,
            "ipc" => Self::Ipc,
            "uts" => Self::Uts,
            "pid" => Self::Pid,
            "mnt" | "mount" => Self::Mount,
            "user" => Self::User,
            "cgroup" => Self::Cgroup,
            "time" => Self::Time,
            _ => return Err(bad(format!("unknown namespace: {name}"))),
        })
    }
    pub fn node(self) -> &'static str {
        match self {
            Self::Net => "net",
            Self::Ipc => "ipc",
            Self::Uts => "uts",
            Self::Pid => "pid",
            Self::Mount => "mnt",
            Self::User => "user",
            Self::Cgroup => "cgroup",
            Self::Time => "time",
        }
    }
    fn link(self) -> Link {
        match self {
            Self::Net => Link::Network,
            Self::Ipc => Link::InterProcessCommunication,
            Self::Uts => Link::HostNameAndNISDomainName,
            Self::Pid => Link::ProcessID,
            Self::Mount => Link::Mount,
            Self::User => Link::User,
            Self::Cgroup => Link::ControlGroup,
            Self::Time => Link::Time,
        }
    }
}

#[derive(Debug)]
enum Origin {
    Fresh,
    Join(PathBuf),
}
#[derive(Default, Debug)]
pub struct Namespaces(BTreeMap<Kind, Origin>);
impl Namespaces {
    fn add(&mut self, kind: Kind, origin: Origin) -> Result<()> {
        if self.0.insert(kind, origin).is_some() {
            return Err(bad(format!("conflicting {:?} namespace", kind)));
        }
        Ok(())
    }
    pub fn create(&mut self, kind: Kind) -> Result<()> {
        if self.new_ns(kind) {
            Ok(())
        } else {
            self.add(kind, Origin::Fresh)
        }
    }
    pub fn join(&mut self, spec: &str) -> Result<()> {
        let (pid, list) = spec
            .split_once(':')
            .ok_or_else(|| bad("expected PID:namespace,..."))?;
        let pid = pid
            .parse::<i32>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| bad("invalid namespace PID"))?;
        for name in list.split(',') {
            let kind = Kind::parse(name)?;
            self.add(
                kind,
                Origin::Join(format!("/proc/{pid}/ns/{}", kind.node()).into()),
            )?;
        }
        Ok(())
    }
    pub fn oci(&mut self, v: &owrt_ubus::json::Json) -> Result<()> {
        let ns = Object::new(v, &["type", "path"])?;
        let kind = Kind::parse(ns.text("type")?)?;
        let source = match ns.opt("path")? {
            None | Some("") => Origin::Fresh,
            Some(p) => Origin::Join(absolute(Path::new(p))?),
        };
        self.add(kind, source)
    }
    pub fn new_ns(&self, kind: Kind) -> bool {
        matches!(self.0.get(&kind), Some(Origin::Fresh))
    }
    pub fn contains(&self, kind: Kind) -> bool {
        self.0.contains_key(&kind)
    }
    pub fn empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn slim_defaults(&mut self) -> Result<()> {
        if self.0.values().any(|v| matches!(v, Origin::Fresh)) {
            for k in [Kind::Ipc, Kind::Pid] {
                if !self.contains(k) {
                    self.create(k)?;
                }
            }
        }
        Ok(())
    }
    pub fn pin(&self) -> Result<(u32, Vec<(Link, File)>)> {
        let mut flags = 0;
        let mut join = Vec::new();
        for (k, o) in &self.0 {
            match o {
                Origin::Fresh => flags |= k.link() as u32,
                Origin::Join(p) => {
                    // setns also checks the namespace type. Never stall startup
                    // opening a non-namespace device/FIFO from configuration.
                    use rustix::fs::{Mode, OFlags, open};
                    let fd = open(
                        p,
                        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY,
                        Mode::empty(),
                    )?;
                    join.push((k.link(), fd.into()));
                }
            }
        }
        Ok((flags, join))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aliases_cannot_duplicate_or_cancel_policy() {
        for (a, b) in [("network", "net"), ("mount", "mnt"), ("pid", "pid")] {
            let mut n = Namespaces::default();
            n.join(&format!("1:{a}")).unwrap();
            assert!(n.join(&format!("1:{b}")).is_err());
        }
        let mut n = Namespaces::default();
        n.create(Kind::Mount).unwrap();
        n.slim_defaults().unwrap();
        assert!(n.new_ns(Kind::Ipc) && n.new_ns(Kind::Pid));
        assert!(n.join("1:pid").is_err());
    }
}
