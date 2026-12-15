//! Project the return path; asymmetric ingress is not observable here.
//! Keep the four legacy JSON fields. Checked apply and disconnect only
//! need the names, and must distinguish an unknown path from a disjoint one.
mod route;

use crate::{
    bus::{Bus, Call, object, string},
    config,
};
use owrt_ubus::json::Json;
use owrt_uci::{OptionValue, Package};
use std::{
    collections::BTreeSet,
    env,
    ffi::OsString,
    io::{self, Write},
    net::{IpAddr, ToSocketAddrs},
    process::ExitCode,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub const ENTRY: &str = "/usr/libexec/luci-peeraddr";
const LIMIT: usize = 64;
type Names = BTreeSet<String>;

#[derive(Default)]
struct Path {
    devices: Names,
    interfaces: Names,
    complete: bool,
}

fn interfaces(dump: &Json, device: &str) -> Names {
    dump.get("interface")
        .and_then(Json::as_array)
        .unwrap_or_default()
        .iter()
        .filter(|row| {
            ["device", "l3_device"]
                .iter()
                .any(|key| row.get(key).and_then(Json::as_str) == Some(device))
        })
        .filter_map(|row| {
            row.get("interface")?
                .as_str()
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        })
        .collect()
}

fn peers(pkg: &Package, names: &Names) -> Option<Names> {
    let mut hosts = Names::new();
    for section in pkg
        .sections
        .iter()
        .filter(|s| s.ty == "interface" && names.contains(&s.name))
    {
        let Some(index) = section.find_option("peeraddr") else {
            continue;
        };
        let values = match &section.options[index].value {
            OptionValue::Str(value) => std::slice::from_ref(value),
            OptionValue::List(values) => values.as_slice(),
        };
        for value in values {
            for host in std::str::from_utf8(value).ok()?.split_ascii_whitespace() {
                if host.len() > 254 {
                    return None;
                }
                hosts.insert(host.to_owned());
                if hosts.len() > LIMIT {
                    return None;
                }
            }
        }
    }
    Some(hosts)
}

fn resolve(hosts: Names) -> Option<BTreeSet<IpAddr>> {
    // Numeric tunnel endpoints require neither a resolver nor a worker.
    let mut addresses = BTreeSet::new();
    let mut names = Vec::new();
    for host in hosts {
        if let Ok(ip) = host.parse::<IpAddr>() {
            addresses.insert(ip);
        } else if host
            .strip_suffix('.')
            .unwrap_or(&host)
            .split('.')
            .all(|label| {
                (1..=63).contains(&label.len())
                    && label
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
            })
        {
            names.push(host);
        } else {
            return None;
        }
    }
    if names.is_empty() {
        return Some(addresses);
    }
    // One deadline for the entire resolution, not per record. A timed-out
    // resolver cannot outlive this single-request applet process.
    let (send, recv) = mpsc::sync_channel(1);
    thread::Builder::new()
        .spawn(move || {
            for name in names {
                let Ok(addrs) = (name.as_str(), 0).to_socket_addrs() else {
                    return;
                };
                let mut found = false;
                for addr in addrs {
                    found = true;
                    addresses.insert(addr.ip());
                    if addresses.len() > LIMIT {
                        return;
                    }
                }
                if !found {
                    return;
                }
            }
            let _ = send.send(addresses);
        })
        .ok()?;
    recv.recv_timeout(Duration::from_secs(1)).ok()
}

impl Path {
    fn trace(
        remote: IpAddr,
        local: Option<IpAddr>,
        dump: &Json,
        network: Option<&Package>,
        mut route: impl FnMut(IpAddr, Option<IpAddr>) -> Option<String>,
    ) -> Self {
        let Some(device) = route(remote, local) else {
            return Self::default();
        };
        let names = interfaces(dump, &device);
        let mut path = Self {
            devices: BTreeSet::from([device]),
            interfaces: names,
            complete: false,
        };
        if path.interfaces.is_empty() {
            return path;
        }
        // Follow configured tunnel peers of the original ingress once.
        // An underlay's own peers are not another layer of recursion.
        let Some(cfg) = network else { return path };
        let Some(endpoints) = peers(cfg, &path.interfaces).and_then(resolve) else {
            return path;
        };
        path.complete = local.is_some();
        let started = Instant::now();
        for endpoint in endpoints {
            if started.elapsed() >= Duration::from_secs(1) {
                path.complete = false;
                break;
            }
            let Some(next) = route(endpoint, None) else {
                path.complete = false;
                continue;
            };
            if path.devices.insert(next.clone()) {
                let names = interfaces(dump, &next);
                path.complete &= !names.is_empty();
                path.interfaces.extend(names);
            }
        }
        // A dynamic interface can be carried by a configured parent which
        // is absent from this dump row. Don't infer disjointness from its
        // runtime name, even when the device matched a route.
        path.complete &= path.interfaces.iter().all(|name| {
            cfg.find_section(name)
                .is_some_and(|idx| cfg.sections[idx].ty == "interface")
        });
        path
    }
    fn read(remote: &str, local: &str) -> Option<Self> {
        let remote = remote.parse().ok()?;
        let local = if local.is_empty() {
            None
        } else {
            Some(local.parse().ok()?)
        };
        let mut routes = route::Routes::open().ok()?;
        let dump = Bus::connect()
            .ok()
            .and_then(|mut bus| bus.call("network.interface", "dump", object([])).ok())
            .unwrap_or(Json::Null);
        Some(Self::trace(
            remote,
            local,
            &dump,
            config::load("network").as_ref(),
            |dst, src| routes.device(dst, src),
        ))
    }
    fn reply(self, remote: String, local: String, guard: bool) -> Json {
        let array = |names: Names| Json::Array(names.into_iter().map(string).collect());
        if guard {
            if self.complete {
                array(self.interfaces)
            } else {
                Json::Null
            }
        } else {
            object([
                ("remote_addr", string(remote)),
                ("server_addr", string(local)),
                ("inbound_devices", array(self.devices)),
                ("inbound_interfaces", array(self.interfaces)),
            ])
        }
    }
}

pub fn run(mut args: impl Iterator<Item = OsString>) -> io::Result<ExitCode> {
    let guard = match args.next() {
        Some(arg) if arg == "--guard" && args.next().is_none() => true,
        None => false,
        _ => return Ok(ExitCode::FAILURE),
    };
    let remote = env::var("REMOTE_ADDR").unwrap_or_default();
    let local = env::var("SERVER_ADDR").unwrap_or_default();
    let path = Path::read(&remote, &local).unwrap_or_default();
    let mut out = path.reply(remote, local, guard).to_bytes();
    out.push(b'\n');
    io::stdout().lock().write_all(&out)?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests;
