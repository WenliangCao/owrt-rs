//! BusyBox udhcpc's standalone default callback. netifd selects a different
//! script explicitly. Keep the existing ip/route tools and local user hook.
use std::ffi::OsString;
use std::io;
use std::net::Ipv4Addr;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

const ENTRY: &str = "/usr/share/udhcpc/default.script";
const USER: &str = "/etc/udhcpc.user";
const IP: &str = "/sbin/ip";
const ROUTE: &str = "/sbin/route";
const CLASSLESS_LIMIT: usize = 128;

fn interface(value: &str) -> Option<&str> {
    (!value.is_empty()
        && value.len() <= 15
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|c| c.is_ascii_graphic() && c != b'/' && c != b':'))
    .then_some(value)
}

fn gateway(value: &str) -> Option<Ipv4Addr> {
    value
        .parse()
        .ok()
        .filter(|ip: &Ipv4Addr| !ip.is_unspecified() && !ip.is_broadcast())
}

#[derive(Debug, PartialEq, Eq)]
struct StaticRoute {
    target: Ipv4Addr,
    width: u8,
    via: Ipv4Addr,
}

fn classless(value: &str) -> Vec<StaticRoute> {
    let mut parts = value.split_ascii_whitespace();
    (0..CLASSLESS_LIMIT)
        .map_while(|_| Some((parts.next()?, parts.next()?)))
        .filter_map(|(target, via)| {
            let (target, width) = target.split_once('/')?;
            let width = width.parse().ok().filter(|&n| n <= 32)?;
            Some(StaticRoute {
                target: target.parse().ok()?,
                width,
                via: via.parse().ok()?,
            })
        })
        .collect()
}

fn address(get: impl Fn(&str) -> String) -> Option<(String, String)> {
    let address: Ipv4Addr = get("ip").parse().ok()?;
    let mut mask = get("subnet");
    if mask.is_empty() {
        mask = "255.255.255.0".into();
    }
    if mask.parse::<Ipv4Addr>().is_err() && !mask.parse::<u8>().is_ok_and(|n| n <= 32) {
        return None;
    }
    let mut broadcast = get("broadcast");
    if broadcast.is_empty() {
        broadcast = "+".into();
    }
    if broadcast != "+" && broadcast.parse::<Ipv4Addr>().is_err() {
        return None;
    }
    Some((format!("{address}/{mask}"), broadcast))
}

/// Never remove another interface's default. Also avoid an avoidable
/// outage when no desired replacement is present after the add attempts.
fn obsolete_defaults(table: &str, device: &str, wanted: &[Ipv4Addr]) -> Vec<Ipv4Addr> {
    let defaults: Vec<_> = table
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let target = fields.next()?;
            let gateway = fields.next()?;
            let mask = fields.next()?;
            let flags = fields.next()?;
            let iface = fields.nth(3)?;
            (target == "0.0.0.0"
                && mask == "0.0.0.0"
                && flags.contains('U')
                && flags.contains('G')
                && iface == device)
                .then(|| gateway.parse::<Ipv4Addr>().ok())
                .flatten()
        })
        .collect();
    if !defaults.iter().any(|gw| wanted.contains(gw)) {
        return Vec::new();
    }
    defaults
        .into_iter()
        .filter(|gw| !wanted.contains(gw))
        .collect()
}

fn run_tool(path: &str, args: &[&str]) {
    if let Err(error) = Command::new(path).args(args).status() {
        eprintln!("udhcpc: {path}: {error}");
    }
}

fn configure(
    device: &str,
    get: impl Fn(&str) -> String,
    mut emit: impl FnMut(&str, &[&str]),
    read_routes: impl FnOnce() -> Option<String>,
) {
    if let Some((address, broadcast)) = address(&get) {
        println!("udhcpc: ip addr add {address} broadcast {broadcast} dev {device}");
        emit(
            IP,
            &[
                "addr",
                "add",
                &address,
                "broadcast",
                &broadcast,
                "dev",
                device,
            ],
        );
    }
    let routers: Vec<_> = get("router")
        .split_ascii_whitespace()
        .filter_map(gateway)
        .collect();
    if !routers.is_empty() {
        println!("udhcpc: setting default routers: {}", get("router"));
        for gateway in &routers {
            emit(
                ROUTE,
                &["add", "default", "gw", &gateway.to_string(), "dev", device],
            );
        }
        if let Some(table) = read_routes() {
            for gateway in obsolete_defaults(&table, device, &routers) {
                emit(
                    ROUTE,
                    &[
                        "del",
                        "-net",
                        "0.0.0.0",
                        "gw",
                        &gateway.to_string(),
                        "dev",
                        device,
                    ],
                );
            }
        }
    }
    for key in ["staticroutes", "msstaticroutes"] {
        for route in classless(&get(key)) {
            let kind = if route.width == 32 { "host" } else { "net" };
            let target = format!("{}/{}", route.target, route.width);
            println!("udhcpc: adding route for {kind} {target} via {}", route.via);
            emit(
                ROUTE,
                &[
                    "add",
                    if route.width == 32 { "-host" } else { "-net" },
                    &target,
                    "gw",
                    &route.via.to_string(),
                    "dev",
                    device,
                ],
            );
        }
    }
}

fn read_routes() -> Option<String> {
    let table = Command::new(ROUTE).arg("-n").output().ok()?;
    // A table emitted with an error is not authority to delete routes.
    table
        .status
        .success()
        .then(|| String::from_utf8_lossy(&table.stdout).into_owned())
}

pub fn run(args: impl Iterator<Item = OsString>) -> io::Result<u8> {
    let args: Vec<_> = args.collect();
    let Some(event) = args.first().filter(|event| !event.is_empty()) else {
        println!("Error: should be run by udhcpc");
        return Ok(1);
    };
    let get = |key: &str| std::env::var(key).unwrap_or_default();
    if let Some(device) = interface(&get("interface")) {
        match event.as_encoded_bytes() {
            b"deconfig" => run_tool(IP, &["-4", "addr", "flush", "dev", device]),
            b"renew" | b"bound" => configure(device, get, run_tool, read_routes),
            _ => {}
        }
    }
    if Path::new(USER).is_file() {
        return Err(Command::new("/bin/sh")
            .arg("-c")
            .arg("applied=; . /etc/udhcpc.user; exit 0")
            .arg(ENTRY)
            .args(args)
            .exec());
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captured_bound_order_and_failed_table_read_are_replayed_without_operations() {
        use std::cell::RefCell;
        let get = |key: &str| {
            match key {
                "ip" => "192.0.2.50",
                "router" => "192.0.2.1 192.0.2.2",
                "staticroutes" => "203.0.113.8/32 192.0.2.1 198.51.100.0/24 192.0.2.2 dangling",
                _ => "",
            }
            .to_owned()
        };
        for read_ok in [true, false] {
            let tape = RefCell::new(Vec::new());
            configure(
                "eth0",
                get,
                |path, args| tape.borrow_mut().push(format!("{path}|{}", args.join("|"))),
                || {
                    tape.borrow_mut().push("/sbin/route|-n".into());
                    read_ok.then(|| {
                        concat!(
                            "0.0.0.0 192.0.2.1 0.0.0.0 UG 0 0 0 eth0\n",
                            "0.0.0.0 192.0.2.99 0.0.0.0 UG 0 0 0 eth0\n",
                            "0.0.0.0 192.0.2.77 0.0.0.0 UG 0 0 0 eth1\n",
                        )
                        .to_owned()
                    })
                },
            );
            let mut expected = vec![
                "/sbin/ip|addr|add|192.0.2.50/255.255.255.0|broadcast|+|dev|eth0",
                "/sbin/route|add|default|gw|192.0.2.1|dev|eth0",
                "/sbin/route|add|default|gw|192.0.2.2|dev|eth0",
                "/sbin/route|-n",
            ];
            if read_ok {
                expected.push("/sbin/route|del|-net|0.0.0.0|gw|192.0.2.99|dev|eth0");
            }
            expected.extend([
                "/sbin/route|add|-host|203.0.113.8/32|gw|192.0.2.1|dev|eth0",
                "/sbin/route|add|-net|198.51.100.0/24|gw|192.0.2.2|dev|eth0",
            ]);
            assert_eq!(tape.into_inner(), expected);
        }
    }

    #[test]
    fn only_a_confirmed_replacement_allows_device_scoped_cleanup() {
        let routes = concat!(
            "0.0.0.0 192.0.2.1 0.0.0.0 UG 0 0 0 eth0\n",
            "0.0.0.0 192.0.2.99 0.0.0.0 UG 0 0 0 eth0\n",
            "0.0.0.0 192.0.2.77 0.0.0.0 UG 0 0 0 eth1\n",
            "0.0.0.0 192.0.2.55 255.255.255.0 U 0 0 0 eth0\n",
        );
        assert_eq!(
            obsolete_defaults(routes, "eth0", &[Ipv4Addr::new(192, 0, 2, 1)]),
            [Ipv4Addr::new(192, 0, 2, 99)]
        );
        assert!(obsolete_defaults(routes, "eth0", &[Ipv4Addr::new(192, 0, 2, 2)]).is_empty());
        assert!(obsolete_defaults(routes, "eth1", &[Ipv4Addr::new(192, 0, 2, 1)]).is_empty());
    }

    #[test]
    fn each_classless_list_is_bounded_and_address_defaults_are_retained() {
        let entries = "203.0.113.8/32 192.0.2.1 ".repeat(130);
        assert_eq!(classless(&entries).len(), 128);
        let routes = classless("203.0.113.8/32 192.0.2.1 198.51.100.0/24 192.0.2.2 dangling");
        assert_eq!(routes.iter().map(|r| r.width).collect::<Vec<_>>(), [32, 24]);
        assert_eq!(
            address(|k| if k == "ip" {
                "192.0.2.50".into()
            } else {
                String::new()
            }),
            Some(("192.0.2.50/255.255.255.0".into(), "+".into()))
        );
        assert_eq!(interface("wan.2"), Some("wan.2"));
        assert!(interface("bad/name").is_none());
        assert!(gateway("255.255.255.255").is_none());
    }
}
