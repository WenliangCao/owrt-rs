//! pppd's external lifecycle callbacks. Publish to netifd first, then
//! run configured package hooks. The IPv6 callback may attach DHCPv6 last.
use crate::wire::raw_request;
use owrt_ubus::BlobBuf;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Up,
    Up6,
    Down,
}

impl Event {
    pub fn from_applet(name: &OsStr) -> Option<Self> {
        match name.as_encoded_bytes() {
            b"ppp-up" => Some(Self::Up),
            b"ppp6-up" => Some(Self::Up6),
            b"ppp-down" => Some(Self::Down),
            _ => None,
        }
    }

    fn hook_dir(self) -> &'static str {
        match self {
            Self::Up | Self::Up6 => "/etc/ppp/ip-up.d",
            Self::Down => "/etc/ppp/ip-down.d",
        }
    }
}

fn object(out: &mut BlobBuf, key: &str, values: &[(&str, &str)]) {
    let a = out.msg_open_array(key);
    let entry = out.msg_open_table("");
    for (name, value) in values {
        out.msg_string(name, value);
    }
    out.msg_close(entry);
    out.msg_close(a);
}

fn update(event: Event, interface: &str, get: impl Fn(&str) -> String) -> BlobBuf {
    let mut out = BlobBuf::new();
    let up = event != Event::Down;
    out.msg_u32("action", 0);
    let name = get("IFNAME");
    if !name.is_empty() && name != "*" {
        out.msg_string("ifname", &name);
    }
    out.msg_bool("link-up", up);
    if up {
        out.msg_bool("address-external", true);
    }
    out.msg_bool("keep", up);
    if !interface.is_empty() {
        match event {
            Event::Up => {
                let local = get("IPLOCAL");
                let remote = get("IPREMOTE");
                if !local.is_empty() {
                    let peer = if remote.is_empty() {
                        "2.2.2.2"
                    } else {
                        &remote
                    };
                    object(
                        &mut out,
                        "ipaddr",
                        &[("ipaddr", &local), ("mask", "32"), ("ptp", peer)],
                    );
                }
                if !remote.is_empty() {
                    object(
                        &mut out,
                        "routes",
                        &[
                            ("target", "0.0.0.0"),
                            ("netmask", "0"),
                            ("gateway", &remote),
                        ],
                    );
                }
                let first = get("DNS1");
                let second = get("DNS2");
                if !first.is_empty() || !second.is_empty() {
                    let dns = out.msg_open_array("dns");
                    if !first.is_empty() {
                        out.msg_string("", &first);
                    }
                    if !second.is_empty() && first != second {
                        out.msg_string("", &second);
                    }
                    out.msg_close(dns);
                }
            }
            Event::Up6 => {
                let local = get("LLLOCAL");
                if !local.is_empty() {
                    object(&mut out, "ip6addr", &[("ipaddr", &local), ("mask", "128")]);
                }
            }
            Event::Down => {}
        }
    }
    out.msg_string("interface", interface);
    out
}

fn dynamic(interface: &str, zone: &str, get: impl Fn(&str) -> String) -> BlobBuf {
    let mut out = BlobBuf::new();
    out.msg_string("name", &format!("{interface}_6"))
        .msg_string("ifname", &format!("@{interface}"))
        .msg_string("proto", "dhcpv6");
    if !zone.is_empty() {
        out.msg_string("zone", zone);
    }
    if !get("EXTENDPREFIX").is_empty() {
        out.msg_string("extendprefix", "1");
    }
    for (env, name) in [("IP6TABLE", "ip6table"), ("REQPREFIX", "reqprefix")] {
        let v = get(env);
        if !v.is_empty() {
            out.msg_string(name, &v);
        }
    }
    let peerdns = get("PEERDNS");
    if !peerdns.is_empty() {
        out.msg_bool("peerdns", peerdns.parse::<i32>().is_ok_and(|v| v != 0));
    }
    for (env, when, name, value) in [
        ("NOSOURCEFILTER", "1", "sourcefilter", false),
        ("DELEGATE", "0", "delegate", false),
    ] {
        if get(env) == when {
            out.msg_bool(name, value);
        }
    }
    if !get("NORELEASE").is_empty() {
        out.msg_bool("norelease", true);
    }
    out
}

fn call(object: &str, method: &str, data: &BlobBuf) -> io::Result<u8> {
    let reply = match raw_request(object, method, data) {
        Ok(reply) => reply,
        Err(error) => {
            if let Some(code) = owrt_ubus::conn::error_status(&error) {
                eprintln!("ppp event: {error}");
                return Ok(u8::try_from(code).unwrap_or(1));
            }
            return Err(error);
        }
    };
    let data = reply.fields_view();
    if !data.is_empty() {
        let json = owrt_ubus::convert::fields_to_json(&data)
            .map_err(|_| io::Error::other("invalid netifd response"))?;
        let mut out = io::stdout().lock();
        out.write_all(&json.to_bytes())?;
        writeln!(out)?;
    }
    if reply.status != 0 {
        eprintln!(
            "ppp event: {object}.{method} returned status {}",
            reply.status
        );
    }
    Ok(u8::try_from(reply.status).unwrap_or(1))
}

fn run_hook(
    path: &Path,
    args: &[OsString],
    mut status: impl FnMut(&mut Command) -> io::Result<u8>,
) -> io::Result<u8> {
    status(Command::new(path).args(args)).or_else(|error| {
        if error.raw_os_error() != Some(rustix::io::Errno::NOEXEC.raw_os_error()) {
            return Err(error);
        }
        // BusyBox ash accepts executable text without a shebang. Only retry
        // a rejected exec, never an exit status from a child that already ran.
        status(Command::new("/bin/sh").arg(path).args(args))
    })
}

fn run_hooks(dir: &Path, args: &[OsString]) -> io::Result<u8> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(1);
        }
        Err(e) => return Err(e),
    };
    let mut names = entries
        .map(|e| e.map(|e| e.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    names.retain(|name| !name.as_encoded_bytes().starts_with(b"."));
    names.sort_unstable();
    let mut result = 1;
    for name in names {
        let path = dir.join(name);
        result = if path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        {
            match run_hook(&path, args, crate::boot::status) {
                Ok(code) => code,
                Err(error) => {
                    eprintln!("ppp hook: {error}");
                    if error.kind() == io::ErrorKind::NotFound {
                        127
                    } else {
                        126
                    }
                }
            }
        } else {
            1
        };
    }
    Ok(result)
}

pub fn run(event: Event, argv: impl Iterator<Item = OsString>) -> io::Result<u8> {
    let args: Vec<_> = argv.collect();
    let interface = args.get(5).and_then(|v| v.to_str()).unwrap_or_default();
    let get = |key: &str| std::env::var(key).unwrap_or_default();
    if let Err(error) = call(
        "network.interface",
        "notify_proto",
        &update(event, interface, get),
    ) {
        eprintln!("ppp event: {error}");
    }
    let hooks = run_hooks(Path::new(event.hook_dir()), &args);
    if event != Event::Up6 {
        return hooks;
    }
    if let Err(error) = hooks {
        eprintln!("ppp hook: {error}");
    }
    if get("AUTOIPV6").is_empty() {
        return Ok(0);
    }
    let zone = Command::new("fw3")
        .args(["-q", "network", interface])
        .stderr(Stdio::null())
        .output()
        .ok()
        .and_then(|r| String::from_utf8(r.stdout).ok())
        .unwrap_or_default();
    call(
        "network",
        "add_dynamic",
        &dynamic(interface, zone.trim_end_matches('\n'), get),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::{convert::fields_to_json, json::parse};

    fn assert_packet(got: BlobBuf, want: &str) {
        let actual = fields_to_json(got.payload()).unwrap();
        let wanted = parse(want).unwrap();
        assert_eq!(actual, wanted);
    }

    #[test]
    fn only_a_rejected_exec_uses_the_package_hook_shell() {
        let path = Path::new("/etc/ppp/ip-up.d/01 plain");
        let args = ["ppp dev", ""].map(OsString::from);
        for emulate_enoexec in [false, true] {
            let mut observed = Vec::new();
            let status = run_hook(path, &args, |command| {
                observed.push(command.get_program().to_owned());
                let found: Vec<_> = command.get_args().collect();
                if observed.len() == 1 {
                    assert_eq!(found, [args[0].as_os_str(), args[1].as_os_str()]);
                    if emulate_enoexec {
                        return Err(io::Error::from_raw_os_error(
                            rustix::io::Errno::NOEXEC.raw_os_error(),
                        ));
                    }
                    return Ok(8);
                }
                assert_eq!(
                    found,
                    [path.as_os_str(), args[0].as_os_str(), args[1].as_os_str()]
                );
                Ok(23)
            })
            .unwrap();
            assert_eq!(observed.len(), if emulate_enoexec { 2 } else { 1 });
            assert_eq!(status, if emulate_enoexec { 23 } else { 8 });
        }
    }

    #[test]
    fn v4_addresses_routes_dns_and_sentinels_match_original() {
        let full = |k: &str| {
            match k {
                "IFNAME" => "ppp0",
                "IPLOCAL" => "192.0.2.12",
                "IPREMOTE" => "192.0.2.1",
                "DNS1" | "DNS2" => "192.0.2.53",
                _ => "",
            }
            .to_owned()
        };
        assert_packet(
            update(Event::Up, "demo", full),
            r#"{"action":0,"ifname":"ppp0","link-up":true,"address-external":true,"keep":true,"ipaddr":[{"ipaddr":"192.0.2.12","mask":"32","ptp":"192.0.2.1"}],"routes":[{"target":"0.0.0.0","netmask":"0","gateway":"192.0.2.1"}],"dns":["192.0.2.53"],"interface":"demo"}"#,
        );
        assert_packet(
            update(Event::Down, "demo", full),
            r#"{"action":0,"ifname":"ppp0","link-up":false,"keep":false,"interface":"demo"}"#,
        );
        assert_packet(
            update(Event::Up, "", |k| {
                if k == "IFNAME" { "*".into() } else { full(k) }
            }),
            r#"{"action":0,"link-up":true,"address-external":true,"keep":true,"interface":""}"#,
        );
        assert_packet(
            update(Event::Up, "demo", |k| {
                if k == "IPREMOTE" {
                    String::new()
                } else {
                    full(k)
                }
            }),
            r#"{"action":0,"ifname":"ppp0","link-up":true,"address-external":true,"keep":true,"ipaddr":[{"ipaddr":"192.0.2.12","mask":"32","ptp":"2.2.2.2"}],"dns":["192.0.2.53"],"interface":"demo"}"#,
        );
    }

    #[test]
    fn v6_notify_and_optional_delegation_use_the_original_field_types() {
        let get = |k: &str| {
            match k {
                "IFNAME" => "ppp0",
                "LLLOCAL" => "fe80::a",
                "EXTENDPREFIX" | "NOSOURCEFILTER" | "NORELEASE" => "1",
                "IP6TABLE" => "100",
                "REQPREFIX" => "56",
                "PEERDNS" | "DELEGATE" => "0",
                _ => "",
            }
            .to_owned()
        };
        assert_packet(
            update(Event::Up6, "demo", get),
            r#"{"action":0,"ifname":"ppp0","link-up":true,"address-external":true,"keep":true,"ip6addr":[{"ipaddr":"fe80::a","mask":"128"}],"interface":"demo"}"#,
        );
        assert_packet(
            dynamic("demo", "guest-zone", get),
            r#"{"name":"demo_6","ifname":"@demo","proto":"dhcpv6","zone":"guest-zone","extendprefix":"1","ip6table":"100","reqprefix":"56","peerdns":false,"sourcefilter":false,"delegate":false,"norelease":true}"#,
        );
    }
}
