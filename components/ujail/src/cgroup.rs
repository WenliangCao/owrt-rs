//! Cgroup v2 only. Each jail gets an exclusive leaf. The supervisor never
//! moves itself or reuses another service's leaf, limits or device program.
use crate::{
    Result, bad,
    policy::{Object, component, int, pairs, string},
};
use owrt_platform::procd::jail::devices::{self, Class, Rule};
use owrt_ubus::json::Json;
use rustix::fs::{self, AtFlags, Mode, OFlags as O};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;

type Values = BTreeMap<String, Vec<String>>;

fn single(values: &mut Values, k: &str, v: String) -> Result<()> {
    if v.is_empty()
        || v.len() >= 4096
        || v.contains(['\n', '\0'])
        || values.insert(k.into(), vec![v]).is_some()
    {
        return Err(bad(format!(
            "invalid or overlapping controller setting {k}"
        )));
    }
    Ok(())
}
fn limit(n: i64) -> Result<String> {
    match n {
        -1 => Ok("max".into()),
        0.. => Ok(n.to_string()),
        _ => Err(bad("negative resource bound")),
    }
}
fn cpu(v: &Json, values: &mut Values) -> Result<()> {
    let v = Object::new(v, &["shares", "quota", "period", "cpus", "mems"])?;
    if let Some(shares) = v.number::<u64>("shares")? {
        if !(2..=262_144).contains(&shares) {
            return Err(bad("cpu.shares range"));
        }
        single(
            values,
            "cpu.weight",
            (1 + (shares - 2) * 9999 / 262142).to_string(),
        )?;
    }
    let quota = v.number::<i64>("quota")?;
    let period = v.number::<u64>("period")?;
    if quota.is_some() || period.is_some() {
        let mut value = limit(quota.unwrap_or(-1))?;
        if let Some(p) = period {
            if !(1000..=1_000_000).contains(&p) {
                return Err(bad("cpu.period range"));
            }
            value.push_str(&format!(" {p}"));
        }
        single(values, "cpu.max", value)?;
    }
    for k in ["cpus", "mems"] {
        if let Some(s) = v.opt(k)? {
            single(values, &format!("cpuset.{k}"), s.into())?;
        }
    }
    Ok(())
}
fn memory(v: &Json, values: &mut Values) -> Result<()> {
    let v = Object::new(v, &["limit", "reservation", "swap"])?;
    let memory = v.number::<i64>("limit")?;
    if let Some(max) = memory {
        single(values, "memory.max", limit(max)?)?;
    }
    if let Some(low) = v.number::<i64>("reservation")? {
        single(values, "memory.low", limit(low)?)?;
    }
    if let Some(combined) = v.number::<i64>("swap")? {
        let swap = match (memory, combined) {
            (_, -1) => -1,
            (Some(m), n) if m >= 0 && n >= m => n - m,
            _ => return Err(bad("swap requires finite memory limit <= combined limit")),
        };
        single(values, "memory.swap.max", limit(swap)?)?;
    }
    Ok(())
}
fn block(v: &Json, values: &mut Values) -> Result<()> {
    let v = Object::new(
        v,
        &[
            "weight",
            "weightDevice",
            "throttleReadBpsDevice",
            "throttleWriteBpsDevice",
            "throttleReadIOPSDevice",
            "throttleWriteIOPSDevice",
        ],
    )?;
    let dev = |o: Object<'_>| -> Result<(u32, u32)> {
        Ok((int(o.need("major")?)?, int(o.need("minor")?)?))
    };
    let weight = |n: u32| -> Result<u32> {
        if !(1..=10_000).contains(&n) {
            return Err(bad("weight range"));
        }
        Ok(n)
    };
    let mut weights = Vec::new();
    if let Some(n) = v.number("weight")? {
        weights.push(format!("default {}", weight(n)?));
    }
    let mut seen = BTreeSet::new();
    for x in v.list("weightDevice")? {
        let item = Object::new(x, &["major", "minor", "weight"])?;
        let (a, b) = dev(item)?;
        if !seen.insert((a, b)) {
            return Err(bad("duplicate device weight"));
        }
        let n = weight(int(item.need("weight")?)?)?;
        weights.push(format!("{a}:{b} {n}"));
    }
    if !weights.is_empty() {
        values.insert("io.bfq.weight".into(), weights);
    }
    let mut rows = BTreeMap::<(u32, u32), String>::new();
    for (field, key) in [
        ("throttleReadBpsDevice", "rbps"),
        ("throttleWriteBpsDevice", "wbps"),
        ("throttleReadIOPSDevice", "riops"),
        ("throttleWriteIOPSDevice", "wiops"),
    ] {
        seen.clear();
        for x in v.list(field)? {
            let item = Object::new(x, &["major", "minor", "rate"])?;
            let (a, b) = dev(item)?;
            if !seen.insert((a, b)) {
                return Err(bad("duplicate device throttle"));
            }
            let rate: u64 = int(item.need("rate")?)?;
            let row = rows.entry((a, b)).or_insert_with(|| format!("{a}:{b}"));
            row.push_str(&format!(" {key}={rate}"));
        }
    }
    if !rows.is_empty() {
        values.insert("io.max".into(), rows.into_values().collect());
    }
    Ok(())
}

#[derive(Default)]
struct Devices {
    rules: Vec<Rule>,
    default: bool,
}
impl Devices {
    fn parse(rows: &[Json]) -> Result<Self> {
        if rows.len() > 240 {
            return Err(bad("device rule limit"));
        }
        let mut rules = Vec::new();
        let mut default = true;
        for row in rows {
            let d = Object::new(row, &["allow", "type", "major", "minor", "access"])?;
            d.need("allow")?;
            let allow = d.yes("allow")?;
            let class = match d.opt("type")?.unwrap_or("a") {
                "a" => None,
                "c" => Some(Class::Character),
                "b" => Some(Class::Block),
                _ => return Err(bad("unknown cgroup device class")),
            };
            let mut access = 0;
            let text = d.opt("access")?.unwrap_or("rwm");
            if text.len() > 3 {
                return Err(bad("device access mask too long"));
            }
            for c in text.bytes() {
                access |= match c {
                    b'm' => 1,
                    b'r' => 2,
                    b'w' => 4,
                    _ => return Err(bad("bad device access")),
                };
            }
            if access == 0 {
                return Err(bad("empty device access"));
            }
            // The upstream parser uses an unsigned all-ones sentinel, also
            // produced by JSON -1. Do not silently truncate other numbers.
            let number = |name, end| -> Result<Option<u32>> {
                match d.number::<i64>(name)? {
                    None | Some(-1 | 0xffff_ffff) => Ok(None),
                    Some(n) if (0..end).contains(&n) => Ok(Some(n as u32)),
                    _ => Err(bad("device match number out of range")),
                }
            };
            let major = number("major", 1 << 12)?;
            let minor = number("minor", 1 << 20)?;
            if class.is_none() {
                if major.is_some() || minor.is_some() || access != 7 {
                    return Err(bad("ambiguous device reset"));
                }
                rules.clear();
                default = allow;
            } else {
                rules.push(Rule {
                    class,
                    major,
                    minor,
                    allow,
                    access,
                });
            }
        }
        rules.reverse();
        // OpenWrt's mandatory device defaults follow, never precede, specific
        // administrator rules. An explicit matching denial therefore wins.
        if !default {
            rules.push(Rule {
                class: None,
                major: None,
                minor: None,
                allow: true,
                access: 1,
            });
            for (major, minor) in [
                (1, 3),
                (1, 5),
                (1, 7),
                (1, 8),
                (1, 9),
                (5, 0),
                (5, 1),
                (5, 2),
                (10, 200),
                (136, -1),
            ] {
                rules.push(Rule {
                    class: Some(Class::Character),
                    major: Some(major),
                    minor: u32::try_from(minor).ok(),
                    allow: true,
                    access: 7,
                });
            }
        }
        Ok(Self { rules, default })
    }
}

pub struct Plan {
    names: Vec<String>,
    values: Values,
    devices: Option<Devices>,
}
impl Plan {
    pub fn parse(name: &str, linux: Object<'_>) -> Result<Self> {
        let path = linux.opt("cgroupsPath")?.unwrap_or(name);
        let mut names = if path.starts_with('/') {
            Vec::new()
        } else {
            vec!["containers".into(), name.into()]
        };
        for n in path.trim_start_matches('/').split('/') {
            names.push(component(n)?.into());
        }
        if names.len() > 32 {
            return Err(bad("cgroup depth"));
        }
        let mut values = Values::new();
        let mut devices = None;
        if let Some(v) = linux.get("resources") {
            let r = Object::new(
                v,
                &["cpu", "memory", "pids", "devices", "blockIO", "unified"],
            )?;
            if let Some(cpu_spec) = r.get("cpu") {
                cpu(cpu_spec, &mut values)?;
            }
            if let Some(memory_spec) = r.get("memory") {
                memory(memory_spec, &mut values)?;
            }
            if let Some(io) = r.get("blockIO") {
                block(io, &mut values)?;
            }
            if let Some(pids) = r.get("pids") {
                let p = Object::new(pids, &["limit"])?;
                single(&mut values, "pids.max", limit(int(p.need("limit")?)?)?)?;
            }
            if r.get("devices").is_some() {
                devices = Some(Devices::parse(r.list("devices")?)?);
            }
            if let Some(unified) = r.get("unified") {
                for (key, value) in pairs(unified)? {
                    let key = component(key)?;
                    let (controller, _) = key
                        .split_once('.')
                        .ok_or_else(|| bad("invalid cgroup key"))?;
                    if !matches!(
                        controller,
                        "cpu" | "cpuset" | "memory" | "pids" | "io" | "hugetlb" | "rdma" | "misc"
                    ) || key.ends_with(".reclaim")
                        || key.ends_with(".pressure")
                    {
                        return Err(bad(format!("unsupported cgroup controller {key}")));
                    }
                    single(&mut values, key, string(value)?.into())?;
                }
            }
        }
        Ok(Self {
            names,
            values,
            devices,
        })
    }

    pub fn apply(self, pid: i32) -> Result<Group> {
        let mut parent = File::open("/sys/fs/cgroup")?;
        if fs::fstatfs(&parent)?.f_type != 0x63677270 {
            return Err(bad("cgroup v2 required"));
        }
        let mut group = Group {
            created: Vec::new(),
            leaf: None,
        };
        let controllers = self
            .values
            .keys()
            .filter_map(|s| s.split_once('.').map(|(c, _)| c))
            .collect::<BTreeSet<_>>();
        for (i, name) in self.names.iter().enumerate() {
            if !controllers.is_empty() {
                let mut enabled = String::new();
                open(&parent, "cgroup.subtree_control", O::RDONLY)?
                    .take(4096)
                    .read_to_string(&mut enabled)?;
                let add = controllers
                    .iter()
                    .filter(|c| !enabled.split_ascii_whitespace().any(|e| e == **c))
                    .map(|c| format!("+{c}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                if !add.is_empty() {
                    write(&parent, "cgroup.subtree_control", &add)?;
                }
            }
            let created = match fs::mkdirat(&parent, name.as_str(), Mode::from_bits_retain(0o700)) {
                Ok(()) => true,
                Err(rustix::io::Errno::EXIST) if i + 1 < self.names.len() => false,
                Err(e) => return Err(e.into()),
            };
            let child = open(&parent, name, O::DIRECTORY | O::RDONLY)?;
            if created {
                group
                    .created
                    .push((parent, name.clone(), child.metadata()?.ino()));
            }
            parent = child;
        }
        for (key, values) in self.values {
            for setting in values {
                write(&parent, &key, &setting)?;
            }
        }
        if let Some(rules) = self.devices {
            devices::install(parent.as_fd(), &rules.rules, rules.default)?;
        }
        write(&parent, "cgroup.procs", &pid.to_string())?;
        group.leaf = Some(parent);
        Ok(group)
    }
}
fn open(dir: &File, name: &str, flags: O) -> Result<File> {
    Ok(fs::openat(dir, name, flags | O::CLOEXEC | O::NOFOLLOW, Mode::empty())?.into())
}
fn write(dir: &File, name: &str, value: &str) -> Result<()> {
    let n = open(dir, name, O::WRONLY)?.write(value.as_bytes())?;
    if n != value.len() {
        return Err(io::ErrorKind::WriteZero.into());
    }
    Ok(())
}
pub struct Group {
    created: Vec<(File, String, u64)>,
    leaf: Option<File>,
}
impl Drop for Group {
    fn drop(&mut self) {
        if let Some(leaf) = self.leaf.take()
            && let Err(e) = write(&leaf, "cgroup.kill", "1")
            && e.kind() != io::ErrorKind::NotFound
        {
            eprintln!("jail: cgroup cleanup: {e}");
        }
        while let Some((parent, name, inode)) = self.created.pop() {
            if let Ok(stat) = fs::statat(&parent, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
                && stat.st_ino == inode
                && let Err(e) = fs::unlinkat(&parent, name.as_str(), AtFlags::REMOVEDIR)
            {
                eprintln!("jail: retained cgroup {name}: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    fn plan(s: &str) -> Result<Plan> {
        let v = parse(s).unwrap();
        Plan::parse("test", Object::new(&v, &["resources", "cgroupsPath"])?)
    }
    #[test]
    fn v2_correct_units_and_order() {
        let p = plan(
            r#"{"resources":{"cpu":{"shares":262144,"quota":50000,"period":100000},
         "memory":{"limit":8192,"swap":12288},"pids":{"limit":7},
         "blockIO":{"throttleReadBpsDevice":[{"major":1,"minor":4,"rate":7}],
                    "throttleWriteIOPSDevice":[{"major":1,"minor":4,"rate":8}]}}}"#,
        )
        .unwrap();
        assert_eq!(p.values["cpu.weight"], ["10000"]);
        assert_eq!(p.values["cpu.max"], ["50000 100000"]);
        assert_eq!(p.values["memory.swap.max"], ["4096"]);
        assert_eq!(p.values["io.max"], ["1:4 rbps=7 wiops=8"]);
        assert_eq!(p.names, ["containers", "test", "test"]);
        for k in ["-1", "4294967295"] {
            let rule = format!(r#"{{"allow":false,"type":"c","major":1,"minor":{k}}}"#);
            let d = Devices::parse(&[parse(&rule).unwrap()]).unwrap();
            assert_eq!(d.rules[0].minor, None);
            assert_eq!(d.rules[0].major, Some(1));
        }
    }
    #[test]
    fn no_controller_confusion() {
        for s in [
            r#"{"cgroupsPath":"/../host"}"#,
            r#"{"resources":{"memory":{"limit":7,"swap":6}}}"#,
            r#"{"resources":{"unified":{"cgroup.procs":"1"}}}"#,
            r#"{"resources":{"cpu":{"shares":1}}}"#,
            r#"{"resources":{"pids":{"limit":9},"unified":{"pids.max":"max"}}}"#,
            r#"{"resources":{"devices":[{"allow":true,"type":"a","major":9}]}}"#,
            r#"{"resources":{"devices":[{"allow":false,"type":"c","major":4096}]}}"#,
            r#"{"resources":{"devices":[{"allow":true,"type":"b","minor":1048576}]}}"#,
            r#"{"resources":{"devices":[{"allow":false,"type":"c","access":"rwmm"}]}}"#,
        ] {
            assert!(plan(s).is_err(), "{s}");
        }
    }
}
