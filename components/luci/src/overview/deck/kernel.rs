//! Kernel counters which no ubus method reports: per-core time, sensors, the
//! connection table and the bridge forwarding table. Absent files are simply
//! absent keys, so the browser can say so instead of showing a zero.

use super::Json;
use crate::bus::string;
use std::fs;

fn text(path: impl AsRef<std::path::Path>) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_owned())
}

fn number(path: impl AsRef<std::path::Path>) -> Option<i64> {
    text(path)?.parse().ok()
}

/// `[busy, total]` jiffies of every core, from /proc/stat.
fn cores(stat: &str) -> Json {
    Json::Array(
        stat.lines()
            .filter(|line| {
                line.strip_prefix("cpu")
                    .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
            })
            .map(|line| {
                // user nice system idle iowait irq softirq steal
                let ticks: Vec<i64> = line
                    .split_ascii_whitespace()
                    .skip(1)
                    .take(8)
                    .filter_map(|n| n.parse().ok())
                    .collect();
                let total: i64 = ticks.iter().sum();
                let idle: i64 = ticks.iter().skip(3).take(2).sum();
                Json::Array(vec![Json::Int(total - idle), Json::Int(total)])
            })
            .collect(),
    )
}

/// hwmon reports microwatts. Accept a board input, never a CPU, radio or
/// individual supply rail. A rated limit is not a power reading.
fn input_power(dir: &std::path::Path) -> Option<i64> {
    for file in fs::read_dir(dir).ok()?.flatten() {
        let file = file.file_name();
        let Some(channel) = file.to_str().and_then(|f| f.strip_suffix("_label")) else {
            continue;
        };
        if !channel
            .strip_prefix("power")
            .is_some_and(|n| n.parse::<u32>().is_ok())
        {
            continue;
        }
        let Some(label) = text(dir.join(&file)) else {
            continue;
        };
        if matches!(
            label.to_ascii_lowercase().as_str(),
            "system" | "system power" | "board" | "total" | "dc in" | "dc input"
        ) {
            return number(dir.join(format!("{channel}_input")))
                .or_else(|| number(dir.join(format!("{channel}_average"))))
                .filter(|n| *n >= 0);
        }
    }
    None
}

/// Sensor names map to thousandths of a degree Celsius.
fn sensors() -> (Json, Option<i64>) {
    let mut out: Vec<(String, Json)> = Vec::new();
    let mut power = None;
    for entry in fs::read_dir("/sys/class/hwmon")
        .into_iter()
        .flatten()
        .flatten()
    {
        let dir = entry.path();
        if power.is_none() {
            power = input_power(&dir);
        }
        if let (Some(name), Some(value)) = (text(dir.join("name")), number(dir.join("temp1_input")))
        {
            out.push((name, Json::Int(value)));
        }
    }
    if !out.iter().any(|(name, _)| name == "cpu_thermal")
        && text("/sys/class/thermal/thermal_zone0/type")
            .is_some_and(|t| matches!(t.as_str(), "cpu-thermal" | "cpu_thermal"))
        && let Some(value) = number("/sys/class/thermal/thermal_zone0/temp")
    {
        out.push(("cpu_thermal".into(), Json::Int(value)));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    (Json::Object(out), power)
}

pub(super) fn read() -> Vec<(String, Json)> {
    let mut out = Vec::new();
    if let Some(stat) = text("/proc/stat") {
        out.push(("cores".to_owned(), cores(&stat)));
    }
    let (temperatures, power) = sensors();
    out.push(("sensors".into(), temperatures));
    if let Some(value) = power {
        out.push(("power_uw".into(), Json::Int(value)));
    }
    // Hundredths of a second, so two snapshots give an exact interval.
    if let Some(at) =
        text("/proc/uptime").and_then(|s| s.split_ascii_whitespace().next()?.parse::<f64>().ok())
    {
        out.push(("at".into(), Json::Int((at * 1000.) as i64)));
    }
    let path = "/proc/sys/net/netfilter/nf_conntrack_";
    if let (Some(count), Some(max)) = (number(format!("{path}count")), number(format!("{path}max")))
    {
        out.push((
            "conntrack".into(),
            Json::Array(vec![Json::Int(count), Json::Int(max)]),
        ));
    }
    out
}

/// Entries are `struct __fdb_entry`: address, port, local, age, port high byte.
fn entries(table: &[u8]) -> impl Iterator<Item = (String, u16)> + '_ {
    table
        .as_chunks::<16>()
        .0
        .iter()
        .filter(|entry| entry[7] == 0)
        .map(|entry| {
            let mac = entry[..6]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<Vec<_>>()
                .join(":");
            (mac, u16::from(entry[6]) | u16::from(entry[12]) << 8)
        })
}

/// Which bridge port each neighbour was last seen on. This is the attachment
/// itself, unlike a lease, and is how a wired client gets its port.
pub(super) fn forwarding() -> Json {
    let mut out = Vec::new();
    for net in fs::read_dir("/sys/class/net")
        .into_iter()
        .flatten()
        .flatten()
    {
        let dir = net.path();
        let Ok(table) = fs::read(dir.join("brforward")) else {
            continue;
        };
        let ports: Vec<(u16, String)> = fs::read_dir(dir.join("brif"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|port| {
                let id = text(port.path().join("port_no"))?;
                Some((
                    u16::from_str_radix(id.trim_start_matches("0x"), 16).ok()?,
                    port.file_name().into_string().ok()?,
                ))
            })
            .collect();
        for (mac, id) in entries(&table) {
            if let Some((_, name)) = ports.iter().find(|(n, _)| *n == id) {
                out.push((mac, string(name)));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup_by(|a, b| a.0 == b.0);
    Json::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_and_iowait_are_not_busy_time_and_guest_time_is_not_counted_twice() {
        let stat = "cpu  9 9 9 9 9 9 9 9 9 9\ncpu0 10 1 20 100 5 2 3 0 7 7\ncpu1 0 0 0 50 0 0 0 0 0 0\nintr 5\n";
        assert_eq!(cores(stat).to_compact(), "[[36,141],[0,50]]");
    }

    #[test]
    fn only_learned_addresses_are_clients() {
        let mut table = vec![0u8; 32];
        table[..8].copy_from_slice(&[2, 0, 0, 0, 0, 1, 5, 0]);
        table[12] = 1;
        table[16..24].copy_from_slice(&[2, 0, 0, 0, 0, 2, 1, 1]);
        assert_eq!(
            entries(&table).collect::<Vec<_>>(),
            [("02:00:00:00:00:01".to_owned(), 261)]
        );
    }
}
