//! CPU placement is decided once from a topology snapshot. The planner
//! has no syscalls. A separate executor applies or prints the same actions.

mod affinity;
mod linux;
mod rank;

use crate::config::{get, load};
use std::io::{self, Error};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Disabled,
    Spread,
    All,
}

impl Mode {
    fn parse(value: &str) -> Self {
        match value {
            "0" => Self::Disabled,
            "2" => Self::All,
            _ => Self::Spread,
        }
    }
}

struct Options {
    mode: Mode,
    flows: u32,
    dry: bool,
    debug: u8,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            mode: Mode::Spread,
            flows: 0,
            dry: false,
            debug: 0,
        }
    }
}

pub fn reload() -> io::Result<()> {
    let sections = load("network")?;
    let globals = sections.iter().find(|s| s.ty == "globals");
    let mode = Mode::parse(get(globals, "packet_steering", ""));
    let flows = get(globals, "steering_flows", "")
        .parse()
        .unwrap_or_default();
    linux::run(Options {
        mode,
        flows,
        ..Options::default()
    })
}

pub fn applet(mut args: impl Iterator<Item = String>) -> io::Result<()> {
    let mut options = Options::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-d" => options.debug = options.debug.saturating_add(1),
            "-n" => options.dry = true,
            "0" => options.mode = Mode::Disabled,
            "2" if options.mode != Mode::Disabled => options.mode = Mode::All,
            "-l" => {
                options.flows = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or_else(|| Error::other("expected an unsigned flow count"))?
            }
            _ => {}
        }
    }
    linux::run(options)
}

struct Cpu {
    id: u8,
    core: i32,
}

struct Task {
    pid: i32,
    name: String,
    rx: bool,
}

struct Queue {
    name: String,
    masks: bool,
    flows: bool,
}

struct Net {
    name: String,
    queues: Vec<Queue>,
}

#[derive(Default)]
struct Group {
    path: String,
    driver: Option<String>,
    net: Vec<Net>,
    phys: Vec<String>,
    tasks: Vec<Task>,
}

impl Group {
    fn queues(&self) -> impl Iterator<Item = &str> {
        self.net
            .first()
            .into_iter()
            .flat_map(|d| d.queues.iter())
            .filter(|q| q.masks)
            .map(|q| q.name.as_str())
    }

    fn accepts(&self, name: &str, target: &str) -> bool {
        (self.driver.as_deref() == Some("mtk_soc_eth") && name.contains("napi/mtk_eth-"))
            || self.net.iter().any(|d| d.name == target)
            || self.phys.iter().any(|phy| phy == target)
    }
}

/// Return a device or phy name and whether this is a numbered RX
/// thread. NAPI queue zero can be a task without being an RX worker.
fn target(name: &str) -> Option<(&str, bool)> {
    if let Some((dev, number)) = name
        .split_once("napi/")
        .and_then(|(_, part)| part.split_once('-'))
    {
        let n = number.bytes().take_while(u8::is_ascii_digit).count();
        if n > 0 {
            return Some((dev, number[..n].bytes().any(|b| b != b'0')));
        }
        if dev == "mtk_eth" {
            return Some(("", false));
        }
    }
    let (_, phy) = name.split_once("mt76-tx ")?;
    let digits = phy
        .strip_prefix("phy")?
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    (digits > 0).then(|| (&phy[..3 + digits], false))
}

enum Placement<'a> {
    Task(&'a Task, u64),
    Queues(&'a Net, Option<&'a str>, u64),
}

struct Plan<'a> {
    cpus: &'a [Cpu],
    mode: Mode,
    all: u64,
    loads: Vec<u32>,
    // Indexed by physical device, not netdev. Used again for the
    // Ethernet bias pass and the -dd diagnostics.
    napi: Vec<Option<usize>>,
    ops: Vec<Placement<'a>>,
}

// Units of 1/16 represent every term exactly, including .75 × .75.
const NAPI: u32 = 16;
const RX: u32 = 12;
const ETHERNET_BIAS: u32 = 32;

impl<'a> Plan<'a> {
    fn new(cpus: &'a [Cpu], devices: &'a [Group], mode: Mode) -> Self {
        let mut plan = Plan {
            cpus,
            mode,
            all: cpus.iter().fold(0, |mask, c| mask | (1u64 << c.id)),
            loads: vec![0; cpus.len()],
            napi: vec![None; devices.len()],
            ops: vec![],
        };
        if cpus.len() < 2 {
            return plan;
        }
        for (index, device) in devices
            .iter()
            .enumerate()
            .filter(|(_, d)| d.phys.is_empty())
        {
            plan.assign(index, device);
        }
        for index in 0..devices.len() {
            if let Some(cpu) = plan.napi[index] {
                plan.charge(cpu, ETHERNET_BIAS);
            }
        }
        for (index, device) in devices
            .iter()
            .enumerate()
            .filter(|(_, d)| !d.phys.is_empty())
        {
            plan.assign(index, device);
        }
        plan
    }

    fn charge(&mut self, chosen: usize, weight: u32) {
        for (i, cpu) in self.cpus.iter().enumerate() {
            if self.cpus[chosen].core == cpu.core {
                self.loads[i] += if i == chosen { weight } else { weight * 3 / 4 };
            }
        }
    }

    fn next(&mut self, weight: u32, avoid: Option<usize>) -> usize {
        if self.mode == Mode::Disabled {
            return 0;
        }
        let order = rank::rank(&self.loads);
        let idx = order[usize::from(avoid == Some(order[0]))];
        self.charge(idx, weight);
        idx
    }

    fn mask(&self, cpu: Option<usize>) -> u64 {
        cpu.map_or(self.all, |idx| 1u64 << self.cpus[idx].id)
    }

    fn task(&mut self, task: &'a Task, cpu: usize) {
        let mask = if self.mode == Mode::Disabled {
            self.all
        } else {
            self.mask(Some(cpu))
        };
        self.ops.push(Placement::Task(task, mask));
    }

    fn queues(&mut self, dev: &'a Group, queue: Option<&'a str>, cpu: Option<usize>) {
        let mask = if self.mode == Mode::Disabled {
            0
        } else {
            self.mask(cpu)
        };
        for net in &dev.net {
            self.ops.push(Placement::Queues(net, queue, mask));
        }
    }

    fn assign(&mut self, index: usize, dev: &'a Group) {
        let rx: Vec<_> = dev.tasks.iter().filter(|t| t.rx).collect();
        let queues: Vec<_> = dev.queues().collect();
        if queues.len() > 1 && rx.len() > 1 {
            let count = queues.len().max(rx.len());
            let full = count >= self.cpus.len();
            for i in 0..count {
                let mut selected = None;
                if let Some(task) = rx.get(i) {
                    let cpu = if full {
                        i % self.cpus.len()
                    } else {
                        self.next(NAPI, None)
                    };
                    self.task(task, cpu);
                    selected = Some(cpu);
                }
                if let Some(q) = queues.get(i) {
                    // Dense multi-queue rotation takes precedence over
                    // the all-CPU option on the reference.
                    let rps = if full {
                        Some((i + 1) % self.cpus.len())
                    } else if self.mode == Mode::All {
                        None
                    } else {
                        Some(self.next(NAPI, selected))
                    };
                    self.queues(dev, Some(q), rps);
                }
            }
            return;
        }
        if !dev.tasks.is_empty() {
            let cpu = self.next(NAPI, None);
            self.napi[index] = Some(cpu);
            for task in &dev.tasks {
                self.task(task, cpu);
            }
        }
        let selected = self.napi[index];
        let rps = (self.mode != Mode::All).then(|| self.next(RX, selected));
        self.queues(dev, None, rps);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rx_classification_matches_thread_names_not_interfaces_alone() {
        for (name, result) in [
            ("napi/eth0-0", Some(("eth0", false))),
            ("napi/eth0-01", Some(("eth0", true))),
            ("napi/eth0--", None),
            ("napi/phy1-ap0-1", None),
            ("mt76-tx phy1", Some(("phy1", false))),
            ("mt76-tx phy", None),
            ("ktimer/0", None),
        ] {
            assert_eq!(target(name), result);
        }
    }
}
