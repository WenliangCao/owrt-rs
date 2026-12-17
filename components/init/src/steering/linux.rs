//! One sysfs/procfs inventory and the Linux effects of a placement plan.
//! Missing files during hotplug are not recreated. Never interpret a task
//! name, netdev, queue or UCI option as command text.

use super::{Cpu, Group, Net, Options, Placement, Plan, Queue, Task, target};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Error, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

const NET: &str = "/sys/class/net";
const CPUS: &str = "/sys/bus/cpu/devices";

fn entries(path: impl AsRef<Path>) -> io::Result<Vec<String>> {
    let dir = match fs::read_dir(path) {
        Ok(it) => it,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    let mut names = vec![];
    for file in dir {
        let name = file?.file_name();
        if !name.as_encoded_bytes().starts_with(b".") {
            names.push(
                name.into_string()
                    .map_err(|_| Error::other("non-UTF8 system name"))?,
            );
        }
    }
    names.sort_unstable();
    Ok(names)
}

fn cpus() -> io::Result<Vec<Cpu>> {
    let mut cpus = vec![];
    for name in entries(CPUS)? {
        let Some(id) = name
            .strip_prefix("cpu")
            .and_then(|v| v.parse::<usize>().ok())
        else {
            continue;
        };
        if id >= u64::BITS as usize || cpus.len() >= 64 {
            return Err(Error::other("CPU outside steering mask"));
        }
        let core = fs::read_to_string(format!("{CPUS}/{name}/topology/core_id"))?
            .trim()
            .parse()
            .map_err(|_| Error::other("invalid CPU core id"))?;
        cpus.push(Cpu { id: id as u8, core });
    }
    Ok(cpus)
}

fn groups() -> io::Result<Vec<Group>> {
    let mut devices = Vec::<Group>::new();
    for name in entries(NET)? {
        let path = Path::new(NET).join(&name);
        let Ok(device) = path.join("device").canonicalize() else {
            continue;
        };
        if entries(&path)?.iter().any(|e| e.starts_with("lower_")) {
            continue;
        }
        let physical = device
            .to_str()
            .ok_or_else(|| Error::other("invalid device path"))?;
        let idx = if let Some(i) = devices.iter().position(|d| d.path == physical) {
            i
        } else {
            let driver = fs::read_link(device.join("driver"))
                .ok()
                .and_then(|p| p.file_name()?.to_str().map(str::to_owned));
            devices.push(Group {
                path: physical.into(),
                driver,
                ..Group::default()
            });
            devices.len() - 1
        };
        let group = &mut devices[idx];
        if let Ok(index) = fs::read_to_string(path.join("phy80211/index")) {
            let phy = format!("phy{}", index.trim());
            if !group.phys.contains(&phy) {
                group.phys.push(phy);
            }
        }
        let mut queues = vec![];
        for name in entries(path.join("queues"))? {
            if !name.starts_with("rx-") {
                continue;
            }
            let dir = path.join("queues").join(&name);
            queues.push(Queue {
                name,
                masks: dir.join("rps_cpus").is_file(),
                flows: dir.join("rps_flow_cnt").is_file(),
            });
        }
        group.net.push(Net { name, queues });
    }
    Ok(devices)
}

// ENOENT on the magic executable link is the original kernel-thread
// filter. Check the name again immediately before any affinity change.
fn name(pid: i32) -> Option<String> {
    let path = format!("/proc/{pid}");
    if !fs::read_link(format!("{path}/exe")).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
        return None;
    }
    let file = File::open(format!("{path}/status")).ok()?;
    let head = BufReader::new(file).lines().next()?.ok()?;
    Some(head.strip_prefix("Name:")?.trim().to_owned())
}

fn tasks(devices: &mut [Group]) -> io::Result<()> {
    for entry in entries("/proc")? {
        let Some(pid) = entry.parse::<i32>().ok().filter(|n| *n > 0) else {
            continue;
        };
        let Some(name) = name(pid) else { continue };
        let Some((id, rx)) = target(&name) else {
            continue;
        };
        if let Some(group) = devices.iter_mut().find(|g| g.accepts(&name, id)) {
            group.tasks.push(Task { pid, name, rx });
        }
    }
    Ok(())
}

fn set(task: &Task, mask: u64, options: &Options) -> io::Result<()> {
    if name(task.pid).as_ref() != Some(&task.name) {
        return Ok(());
    }
    if options.debug > 0 || options.dry {
        let list = (0..64)
            .filter(|i| mask & (1u64 << i) != 0)
            .map(|i| i.to_string())
            .collect::<Vec<_>>();
        eprintln!("taskset -p -c {} {}", list.join(","), task.name);
    }
    if !options.dry
        && let Err(e) = super::affinity::bind(task.pid, mask)
        && e.raw_os_error() != Some(rustix::io::Errno::SRCH.raw_os_error())
    {
        return Err(e);
    }
    Ok(())
}

fn write(net: &Net, q: &Queue, file: &str, val: &str, options: &Options) -> io::Result<()> {
    let path = format!("{NET}/{}/queues/{}/{file}", net.name, q.name);
    if options.debug > 0 || options.dry {
        eprintln!("echo {val} > {path}");
    }
    if !options.dry {
        let mut fd = match OpenOptions::new()
            .write(true)
            .truncate(true)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(path)
        {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        fd.write_all(val.as_bytes())?;
    }
    Ok(())
}

fn apply(plan: &Plan<'_>, options: &Options) -> io::Result<()> {
    let mut first = None;
    let mut note = |outcome: io::Result<()>| {
        if let Err(e) = outcome {
            first.get_or_insert(e);
        }
    };
    let flows = options.flows.to_string();
    for op in &plan.ops {
        match op {
            Placement::Task(task, mask) => note(set(task, *mask, options)),
            Placement::Queues(net, which, mask) => {
                let queues = net
                    .queues
                    .iter()
                    .filter(|q| which.is_none_or(|n| n == q.name));
                let bits = if *mask <= u32::MAX.into() {
                    format!("{mask:x}")
                } else {
                    format!("{:x},{:08x}", mask >> 32, *mask as u32)
                };
                for q in queues.clone().filter(|q| q.masks) {
                    note(write(net, q, "rps_cpus", &bits, options));
                }
                for q in queues.filter(|q| q.flows) {
                    note(write(net, q, "rps_flow_cnt", &flows, options));
                }
            }
        }
    }
    first.map_or(Ok(()), Err)
}

fn diagnostics(plan: &Plan<'_>, devices: &[Group]) {
    use owrt_ubus::json::Json::{Array, Int, Null, Object, Str};
    let devices = Object(
        devices
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let mut data = vec![
                    ("path".into(), Str(g.path.clone())),
                    ("driver".into(), g.driver.clone().map_or(Null, Str)),
                    (
                        "netdev".into(),
                        Array(g.net.iter().map(|n| Str(n.name.clone())).collect()),
                    ),
                    (
                        "phy".into(),
                        Array(g.phys.iter().cloned().map(Str).collect()),
                    ),
                    (
                        "tasks".into(),
                        Array(g.tasks.iter().map(|t| Str(t.pid.to_string())).collect()),
                    ),
                    (
                        "rx_tasks".into(),
                        Array(
                            g.tasks
                                .iter()
                                .filter(|t| t.rx)
                                .map(|t| Str(t.pid.to_string()))
                                .collect(),
                        ),
                    ),
                    (
                        "rx_queues".into(),
                        Array(g.queues().map(|q| Str(q.into())).collect()),
                    ),
                ];
                if let Some(n) = plan.napi[i] {
                    data.push(("napi_cpu".into(), Int(plan.cpus[n].id.into())));
                }
                (g.path.clone(), Object(data))
            })
            .collect(),
    );
    // Compact ubus serialization elides the decimal point on 0.0.
    // These are numeric fields only; preserve the reference's float
    // kind as well as the exact value for debug consumers.
    let cpus = plan
        .cpus
        .iter()
        .zip(&plan.loads)
        .map(|(cpu, load)| {
            format!(
                r#"{{"id":{},"core":{},"load":{:?}}}"#,
                cpu.id,
                cpu.core,
                f64::from(*load) / 16.0
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    eprintln!(
        "devices: {}\ncpus: [{cpus}]",
        String::from_utf8_lossy(&devices.to_bytes())
    );
}

pub(super) fn run(options: Options) -> io::Result<()> {
    let cpus = cpus()?;
    if cpus.len() < 2 {
        return Ok(());
    }
    let mut devices = groups()?;
    tasks(&mut devices)?;
    let plan = Plan::new(&cpus, &devices, options.mode);
    let result = apply(&plan, &options);
    if options.debug >= 2 {
        diagnostics(&plan, &devices);
    }
    result
}
