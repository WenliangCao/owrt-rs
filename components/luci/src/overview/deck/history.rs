//! One procd instance keeps a 14-minute window and daily totals in RAM.
//! Only per-WAN rates and the total leave the sampler. /var/run is tmpfs.
use super::{Json, Network, field, num, object, octets, string, traffic};
use crate::bus::Bus;
use std::collections::{BTreeMap, VecDeque};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::process::ExitCode;
use std::time::{Duration, Instant};

pub(crate) const ENTRY: &str = "/usr/libexec/luci-wan-history";
const FILE: &str = "/var/run/luci-wan-history.json";
const NEXT: &str = "/var/run/luci-wan-history.new";
const INTERVAL_MS: i64 = 2000;
const WINDOW_MS: i64 = 840_000;
const DAY_MS: i64 = 86_400_000;
const MAX_GAP: i64 = 2 * INTERVAL_MS;

#[derive(Debug, PartialEq, Eq)]
struct Source {
    device: String,
    mac: bool,
}

impl Source {
    fn discover() -> Option<Self> {
        let net = Network::for_history(&mut Bus::connect().ok()?)?;
        let mut hw = octets::Counters::open().ok();
        let macs: BTreeMap<_, _> = net
            .physical_names()
            .filter_map(|name| Some((name, hw.as_mut()?.read(name)?)))
            .collect();
        let selected = traffic::collect(&net, &macs);
        let [counter] = selected.counters.as_slice() else {
            return None;
        };
        if selected.scope != traffic::Scope::Wan {
            return None;
        }
        Some(Self {
            device: counter.device.clone(),
            mac: macs.contains_key(counter.device.as_str()),
        })
    }

    fn read(&self) -> Option<Sample> {
        let (rx, tx) = if self.mac {
            octets::Counters::open().ok()?.read(&self.device)?
        } else {
            // /proc/net/dev and getNetworkDevices both report link stats64.
            let devices = fs::read_to_string("/proc/net/dev").ok()?;
            let stats = devices.lines().find_map(|line| {
                let (name, stats) = line.rsplit_once(':')?;
                (name.trim() == self.device).then_some(stats)
            })?;
            let mut fields = stats.split_ascii_whitespace();
            (fields.next()?.parse().ok()?, fields.nth(7)?.parse().ok()?)
        };
        Some(Sample {
            at: super::kernel::uptime_ms()?,
            rx,
            tx,
        })
    }
}

#[derive(Clone, Copy)]
struct Sample {
    at: i64,
    rx: i64,
    tx: i64,
}

#[derive(Default)]
struct Minute {
    start: i64,
    ms: i64,
    bytes: i64,
}

#[derive(Default)]
struct History {
    previous: Option<Sample>,
    rates: VecDeque<Sample>,
    minutes: VecDeque<Minute>,
}

impl History {
    fn record(&mut self, sample: Sample) {
        let Some(old) = self.previous.replace(sample) else {
            return;
        };
        let ms = sample.at - old.at;
        if !(INTERVAL_MS / 2..=MAX_GAP).contains(&ms) || sample.rx < old.rx || sample.tx < old.tx {
            return;
        }
        let rx = sample.rx - old.rx;
        let tx = sample.tx - old.tx;
        let rate = |bytes: i64| (bytes as f64 * 8000. / ms as f64).round() as i64;
        self.rates.push_back(Sample {
            at: sample.at,
            rx: rate(rx),
            tx: rate(tx),
        });
        while self
            .rates
            .front()
            .is_some_and(|p| p.at < sample.at - WINDOW_MS)
        {
            self.rates.pop_front();
        }
        if self
            .minutes
            .back()
            .is_none_or(|m| old.at - m.start >= 60_000)
        {
            self.minutes.push_back(Minute {
                start: old.at,
                ..Minute::default()
            });
        }
        if let Some(m) = self.minutes.back_mut() {
            m.bytes = m.bytes.saturating_add(rx).saturating_add(tx);
            m.ms += ms;
        }
        while self
            .minutes
            .front()
            .is_some_and(|m| m.start < sample.at - DAY_MS)
        {
            self.minutes.pop_front();
        }
    }

    fn snapshot(&self, source: &Source) -> Option<Json> {
        let last = self.rates.back()?;
        let bytes = self
            .minutes
            .iter()
            .fold(0_i64, |n, m| n.saturating_add(m.bytes));
        let covered = self.minutes.iter().map(|m| m.ms).sum();
        let points = self
            .rates
            .iter()
            .map(|p| Json::Array(vec![Json::Int(p.at), Json::Int(p.rx), Json::Int(p.tx)]))
            .collect();
        Some(object([
            ("device", string(&source.device)),
            ("source", string(if source.mac { "mac" } else { "stack" })),
            ("at", Json::Int(last.at)),
            ("bytes", Json::Int(bytes)),
            ("covered", Json::Int(covered)),
            ("points", Json::Array(points)),
        ]))
    }
}

fn publish(value: &Json) -> io::Result<()> {
    let mut file = File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(NEXT)?;
    file.write_all(&value.to_bytes())?;
    fs::rename(NEXT, FILE)
}

pub(crate) fn run() -> io::Result<ExitCode> {
    // CGI edit locks are held on the shared executable, so use a separate lock.
    let owner = File::options()
        .create(true)
        .append(true)
        .mode(0o600)
        .open("/var/run/luci-wan-history.lock")?;
    owner.try_lock().map_err(io::Error::from)?;
    let _ = fs::remove_file(NEXT);
    let mut source = None;
    let mut available = false;
    let mut history = History::default();
    let mut check = Instant::now();
    let period = Duration::from_millis(INTERVAL_MS as u64);
    let mut next = check;
    loop {
        if Instant::now() >= check {
            let current = Source::discover();
            available = current.is_some();
            if !available {
                // Keep the earlier window through a reconnect. Do not
                // measure across the time without a default route.
                history.previous = None;
            } else if current != source {
                history = History::default();
                source = current;
            }
            check = Instant::now()
                + if available {
                    Duration::from_secs(30)
                } else {
                    period
                };
        }
        if let Some(link) = source.as_ref().filter(|_| available) {
            if let Some(sample) = link.read() {
                history.record(sample);
                if let Some(value) = history.snapshot(link) {
                    publish(&value)?;
                }
            } else {
                history.previous = None;
                check = Instant::now();
            }
        }
        next += period;
        if next <= Instant::now() {
            next = Instant::now() + period;
        }
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
}

/// Require this session's device counters, including the same source.
pub(super) fn read(devices: &Json, at: i64, complete: bool) -> Option<Json> {
    let mut bytes = Vec::new();
    File::open(FILE)
        .ok()?
        .take(65536)
        .read_to_end(&mut bytes)
        .ok()?;
    let value = owrt_ubus::json::parse_bytes(&bytes).ok()?;
    project(value, devices, at, complete)
}

fn project(mut value: Json, devices: &Json, at: i64, complete: bool) -> Option<Json> {
    let age = at.checked_sub(num(&value, "at")?)?;
    let row = devices.get(field(&value, "device"))?.as_array()?;
    if !(0..=MAX_GAP).contains(&age)
        || row.get(9)?.as_str()? != field(&value, "source")
        || !matches!(row.first()?, Json::Int(_) | Json::Float(_))
        || !matches!(row.get(1)?, Json::Int(_) | Json::Float(_))
    {
        return None;
    }
    if !complete {
        let Json::Object(fields) = &mut value else {
            return None;
        };
        let (_, Json::Array(points)) = fields.iter_mut().find(|(k, _)| k == "points")? else {
            return None;
        };
        points.drain(..points.len().saturating_sub(6));
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link() -> Source {
        Source {
            device: "wan".into(),
            mac: true,
        }
    }

    #[test]
    fn first_paint_carries_a_full_window_and_polls_only_its_tail() {
        let mut history = History::default();
        for i in 0..=43_230 {
            history.record(Sample {
                at: i * 2000,
                rx: i * 250,
                tx: i * 25,
            });
        }
        let snapshot = history.snapshot(&link()).unwrap();
        assert!(snapshot.to_bytes().len() < 65_536);
        assert_eq!(num(&snapshot, "covered"), Some(DAY_MS));
        assert_eq!(num(&snapshot, "bytes"), Some(43_200 * 275));
        let now = num(&snapshot, "at").unwrap();
        let devices = object([("wan", super::super::device(&Json::Null, Some((1, 1))))]);
        assert!(project(snapshot.clone(), &Json::Null, now, true).is_none());
        assert!(project(snapshot.clone(), &devices, now + MAX_GAP + 1, true).is_none());
        for (full, n) in [(true, 421), (false, 6)] {
            let reply = project(snapshot.clone(), &devices, now, full).unwrap();
            let points = super::super::rows(&reply, "points");
            assert_eq!(points.len(), n);
            assert_eq!(
                points.last().unwrap().to_compact(),
                format!("[{now},1000,100]")
            );
        }
    }

    #[test]
    fn neither_a_reset_nor_a_gap_contributes_to_the_total() {
        let mut history = History::default();
        for (at, n) in [(0, 10), (2000, 20), (4000, 5), (12000, 5000), (14000, 5010)] {
            history.record(Sample { at, rx: n, tx: n });
        }
        let snapshot = history.snapshot(&link()).unwrap();
        assert_eq!(num(&snapshot, "bytes"), Some(40));
        assert_eq!(num(&snapshot, "covered"), Some(4000));
        assert_eq!(history.rates.len(), 2);
    }
}
