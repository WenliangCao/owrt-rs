//! Netifd's PPP provider ABI. Netifd starts pppd and its independent callbacks;
//! this provider only registers protocols and submits typed notifications.
use crate::{dhcp_setup::scalar, ppp_setup, ppp_teardown, ppp_unnumbered, proto_notify, wire};
use owrt_ubus::{
    BlobBuf,
    json::{self, Json},
};
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::ffi::OsStrExt as _,
    path::Path,
    process::Command,
    time::Duration,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Protocol {
    Serial,
    Ethernet,
    Atm,
    Pptp,
}

impl Protocol {
    const ALL: [Self; 4] = [Self::Serial, Self::Ethernet, Self::Atm, Self::Pptp];

    fn name(self) -> &'static str {
        match self {
            Self::Serial => "ppp",
            Self::Ethernet => "pppoe",
            Self::Atm => "pppoa",
            Self::Pptp => "pptp",
        }
    }

    fn descriptor(self, ipv6: bool) -> Json {
        let ppp = [
            ("username", 3),
            ("password", 3),
            ("keepalive", 3),
            ("keepalive_adaptive", 7),
            ("demand", 5),
            ("pppd_options", 3),
            ("connect:file", 3),
            ("disconnect:file", 3),
            ("ipv6", 3),
            ("authfail", 7),
            ("mtu", 5),
            ("pppname", 3),
            ("unnumbered", 3),
            ("reqprefix", 3),
            ("persist", 7),
            ("maxfail", 5),
            ("holdoff", 5),
            ("sourcefilter", 7),
            ("delegate", 7),
            ("norelease", 7),
        ];
        let specific: &[(&str, i64)] = match self {
            Self::Serial => &[],
            Self::Ethernet => &[
                ("ac", 3),
                ("service", 3),
                ("ac_mac", 3),
                ("host_uniq", 3),
                ("padi_attempts", 5),
                ("padi_timeout", 5),
            ],
            Self::Atm => &[("atmdev", 5), ("vci", 5), ("vpi", 5), ("encaps", 3)],
            Self::Pptp => &[("server", 3), ("interface", 3)],
        };
        let config = (self == Self::Serial)
            .then_some(("device", 3))
            .into_iter()
            .chain(ppp)
            .chain(specific.iter().copied())
            .filter(|(field, _)| ipv6 || *field != "ipv6")
            .map(|(field, kind)| Json::Array(vec![Json::Str(field.into()), Json::Int(kind)]))
            .collect();
        let no_device = self != Self::Ethernet;
        let mut fields = vec![
            ("name".into(), Json::Str(self.name().into())),
            ("config".into(), Json::Array(config)),
        ];
        fields.extend(
            [
                ("no-device", no_device),
                ("no-device-config", false),
                ("no-proto-task", false),
                ("available", no_device),
                ("renew-handler", false),
                ("lasterror", true),
                ("teardown-on-l3-link-down", false),
            ]
            .map(|(name, value)| (name.into(), Json::Bool(value))),
        );
        Json::Object(fields)
    }

    fn modules(self) -> &'static [&'static str] {
        match self {
            Self::Serial => &[],
            Self::Ethernet => &["slhc", "ppp_generic", "pppox", "pppoe"],
            Self::Atm => &["slhc", "ppp_generic", "pppox", "pppoatm"],
            Self::Pptp => &[
                "slhc",
                "ppp_generic",
                "ppp_async",
                "ppp_mppe",
                "ip_gre",
                "gre",
                "pptp",
            ],
        }
    }

    fn wrapper(self, device: &[u8], config: &Json) -> Vec<Vec<u8>> {
        let get = |key| scalar(config.get(key));
        match self {
            Self::Serial => vec![get("device").into_owned()],
            Self::Ethernet => {
                let mut args = vec![b"plugin".to_vec(), b"pppoe.so".to_vec()];
                for (key, option) in [
                    ("ac", "rp_pppoe_ac"),
                    ("service", "rp_pppoe_service"),
                    ("ac_mac", "pppoe-mac"),
                    ("host_uniq", "host-uniq"),
                    ("padi_attempts", "pppoe-padi-attempts"),
                    ("padi_timeout", "pppoe-padi-timeout"),
                ] {
                    let value = get(key);
                    if !value.is_empty() {
                        args.push(option.as_bytes().to_vec());
                        if matches!(key, "padi_attempts" | "padi_timeout") {
                            args.extend(ppp_setup::words(&value).map(<[u8]>::to_vec));
                        } else {
                            args.push(value.into_owned());
                        }
                    }
                }
                args.push([b"nic-", device].concat());
                args
            }
            Self::Atm => {
                let atmdev = get("atmdev");
                let vpi = get("vpi");
                let vci = get("vci");
                let mut address = Vec::new();
                if !atmdev.is_empty() {
                    address.extend_from_slice(&atmdev);
                    address.push(b'.');
                }
                address.extend_from_slice(if vpi.is_empty() { b"8" } else { &vpi });
                address.push(b'.');
                address.extend_from_slice(if vci.is_empty() { b"35" } else { &vci });
                let mut args = vec![b"plugin".to_vec(), b"pppoatm.so".to_vec()];
                args.extend(ppp_setup::words(&address).map(<[u8]>::to_vec));
                args.push(
                    if matches!(get("encaps").as_ref(), b"1" | b"vc") {
                        b"vc-encaps".as_slice()
                    } else {
                        b"llc-encaps"
                    }
                    .to_vec(),
                );
                args
            }
            Self::Pptp => {
                let mut args = vec![
                    b"plugin".to_vec(),
                    b"pptp.so".to_vec(),
                    b"pptp_server".to_vec(),
                ];
                args.extend(ppp_setup::words(&get("server")).map(<[u8]>::to_vec));
                args.extend([b"file".to_vec(), b"/etc/ppp/options.pptp".to_vec()]);
                args
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plugin {
    Missing,
    Present,
    Ambiguous,
}

impl Plugin {
    fn status(self) -> u8 {
        match self {
            Self::Missing => 1,
            Self::Present => 0,
            Self::Ambiguous => 2,
        }
    }
}

struct Installed {
    pppd: bool,
    plugins: [Plugin; 3],
    ipv6: bool,
}

impl Installed {
    fn includes(&self, protocol: Protocol) -> bool {
        protocol == Protocol::Serial || self.plugins[protocol as usize - 1] == Plugin::Present
    }

    fn outer_status(&self, protocol: Option<Protocol>, inner: u8) -> u8 {
        let pptp = self.plugins[2];
        if pptp == Plugin::Present && protocol == Some(Protocol::Pptp) {
            inner
        } else {
            pptp.status()
        }
    }
}

trait Runtime {
    fn notify(&mut self, body: &BlobBuf) -> u8;
    fn load(&mut self, modules: &[&str]);
    fn resolve(&mut self, server: &[u8]) -> Vec<u8>;
    fn wait(&mut self, secs: u64);
    fn snapshot(&mut self) -> Option<Json>;
    fn inherited(&self, key: &str) -> OsString;
}

struct System;

impl Runtime for System {
    fn notify(&mut self, body: &BlobBuf) -> u8 {
        proto_notify::send("PPP", body)
    }

    fn load(&mut self, modules: &[&str]) {
        if let Err(error) = Command::new("/sbin/modprobe")
            .arg("-qa")
            .args(modules)
            .status()
        {
            eprintln!("PPP modprobe: {error}");
        }
    }

    fn resolve(&mut self, server: &[u8]) -> Vec<u8> {
        Command::new("resolveip")
            .args(["-t", "5"])
            .arg(OsStr::from_bytes(server))
            .stderr(std::process::Stdio::inherit())
            .output()
            .map_or_else(
                |error| {
                    eprintln!("PPP resolveip: {error}");
                    Vec::new()
                },
                |output| output.stdout,
            )
    }

    fn wait(&mut self, secs: u64) {
        std::thread::sleep(Duration::from_secs(secs));
    }

    fn snapshot(&mut self) -> Option<Json> {
        let cache = self.inherited("__NETWORK_CACHE");
        if !cache.is_empty() {
            return json::parse_bytes(cache.as_bytes()).ok();
        }
        match wire::request("network.interface", "dump", &BlobBuf::new()) {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    eprintln!("PPP network snapshot: {error}");
                }
                None
            }
        }
    }

    fn inherited(&self, key: &str) -> OsString {
        std::env::var_os(key).unwrap_or_default()
    }
}

fn action(interface: &[u8], number: u32, dependency: Option<(&[u8], &[u8])>) -> BlobBuf {
    let mut body = BlobBuf::new();
    body.msg_u32("action", number);
    if let Some((host, ifname)) = dependency {
        body.msg_string_bytes("host", host);
        if !ifname.is_empty() {
            body.msg_string_bytes("ifname", ifname);
        }
    }
    body.msg_string_bytes("interface", interface);
    body
}

enum SetupStatus {
    Returned(u8),
    ResolutionFailed,
}

fn setup(
    protocol: Protocol,
    interface: &[u8],
    device: &[u8],
    config: &Json,
    ipv6: bool,
    rt: &mut impl Runtime,
    mut out: impl io::Write,
) -> io::Result<SetupStatus> {
    let get = |key| scalar(config.get(key));
    if protocol == Protocol::Pptp {
        let server = get("server");
        let answer = if server.is_empty() {
            Vec::new()
        } else {
            rt.resolve(&server)
        };
        let binding = get("interface");
        let binding = ppp_setup::words(&binding).next().unwrap_or_default();
        let mut found = false;
        for host in ppp_setup::words(&answer) {
            found = true;
            rt.notify(&action(interface, 6, Some((host, binding))));
        }
        if !found {
            writeln!(out, "Could not resolve server address")?;
            rt.wait(5);
            rt.notify(&action(interface, 7, None));
            // Unlike returning from generic setup, this was an explicit exit.
            return Ok(SetupStatus::ResolutionFailed);
        }
    }
    if !protocol.modules().is_empty() {
        rt.load(protocol.modules());
    }
    if protocol == Protocol::Pptp {
        rt.wait(1);
    }

    let unnumbered = get("unnumbered");
    let local_ip = if unnumbered.is_empty() {
        String::new()
    } else {
        rt.notify(&action(interface, 6, Some((b"", &unnumbered))));
        let Some(address) = rt
            .snapshot()
            .and_then(|value| ppp_unnumbered::select(&value, &unnumbered))
        else {
            return Ok(SetupStatus::Returned(
                rt.notify(&action(interface, 4, None)),
            ));
        };
        address.to_string()
    };
    let mtu = if protocol == Protocol::Ethernet {
        let mtu = get("mtu");
        if mtu.is_empty() {
            Vec::from(b"1492")
        } else {
            mtu.into_owned()
        }
    } else {
        rt.inherited("mtu").into_encoded_bytes()
    };
    let autoipv6 = rt.inherited("autoipv6");
    let connect = rt.inherited("connect");
    let disconnect = rt.inherited("disconnect");
    let args = protocol.wrapper(device, config);
    let ctx = ppp_setup::Context {
        interface,
        protocol: protocol.name().as_bytes(),
        local_ip: local_ip.as_bytes(),
        autoipv6: autoipv6.as_bytes(),
        mtu: &mtu,
        connect: connect.as_bytes(),
        disconnect: disconnect.as_bytes(),
        wrapper_args: &args,
        has_ipv6: ipv6,
    };
    ppp_setup::dispatch(&ctx, config, |body| rt.notify(body)).map(SetupStatus::Returned)
}

fn dispatch(
    installed: &Installed,
    args: impl IntoIterator<Item = OsString>,
    rt: &mut impl Runtime,
    mut out: impl io::Write,
    mut err: impl io::Write,
) -> io::Result<u8> {
    if !installed.pppd {
        return Ok(0);
    }
    let mut args = args.into_iter();
    let protocol = args.next().unwrap_or_default();
    let mode = args.next().unwrap_or_default();
    for (plugin, name) in installed.plugins.iter().zip(["pppoe", "pppoa", "pptp"]) {
        if *plugin == Plugin::Ambiguous {
            writeln!(err, "PPP {name}: multiple plugin paths")?;
        }
    }
    if mode == "dump" {
        for p in Protocol::ALL.into_iter().filter(|&p| installed.includes(p)) {
            out.write_all(&p.descriptor(installed.ipv6).to_bytes())?;
            writeln!(out)?;
        }
        return Ok(installed.outer_status(None, 0));
    }
    let selected = Protocol::ALL
        .into_iter()
        .find(|&p| installed.includes(p) && protocol == p.name());
    if !matches!(mode.as_bytes(), b"setup" | b"teardown" | b"renew") {
        writeln!(err, "PPP: unknown provider action")?;
        return Ok(installed.outer_status(Some(Protocol::Pptp), 127));
    }
    let Some(protocol) = selected else {
        return Ok(installed.outer_status(None, 0));
    };
    if mode == "renew" {
        writeln!(err, "proto_{}_renew: not found", protocol.name())?;
        return Ok(installed.outer_status(Some(protocol), 127));
    }
    let interface = args.next().unwrap_or_default();
    let config = args.next().unwrap_or_default();
    let device = args.next().unwrap_or_default();
    let config = ppp_setup::parse_config(config.as_bytes())?;
    if mode == "teardown" {
        let error = rt.inherited("ERROR");
        let authfail = scalar(config.get("authfail"));
        let inner =
            ppp_teardown::dispatch(interface.as_bytes(), error.as_bytes(), &authfail, |body| {
                rt.notify(body)
            });
        return Ok(installed.outer_status(Some(protocol), inner));
    }
    Ok(
        match setup(
            protocol,
            interface.as_bytes(),
            device.as_bytes(),
            &config,
            installed.ipv6,
            rt,
            out,
        )? {
            SetupStatus::Returned(inner) => installed.outer_status(Some(protocol), inner),
            SetupStatus::ResolutionFailed => 1,
        },
    )
}

fn plugin(root: &Path, name: &str) -> Plugin {
    let Ok(dirs) = fs::read_dir(root) else {
        return Plugin::Missing;
    };
    let mut matched = None;
    for dir in dirs.flatten() {
        if dir.file_name().as_bytes().starts_with(b".") {
            continue;
        }
        let path = dir.path().join(name);
        if fs::symlink_metadata(&path).is_ok() {
            if matched.is_some() {
                return Plugin::Ambiguous;
            }
            matched = Some(path.is_file());
        }
    }
    if matched == Some(true) {
        Plugin::Present
    } else {
        Plugin::Missing
    }
}

pub(super) fn run(args: impl Iterator<Item = OsString>) -> io::Result<u8> {
    let pppd = rustix::fs::access("/usr/sbin/pppd", rustix::fs::Access::EXEC_OK).is_ok();
    let installed = Installed {
        pppd,
        plugins: if pppd {
            ["pppoe.so", "pppoatm.so", "pptp.so"]
                .map(|name| plugin(Path::new("/usr/lib/pppd"), name))
        } else {
            [Plugin::Missing; 3]
        },
        ipv6: pppd && Path::new("/proc/sys/net/ipv6").exists(),
    };
    dispatch(
        &installed,
        args,
        &mut System,
        io::stdout().lock(),
        io::stderr().lock(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::{convert, digest};

    #[derive(Debug, PartialEq)]
    enum Event {
        Load(Vec<String>),
        Resolve(Vec<u8>),
        Snapshot,
        Wait(u64),
        Notify(Json),
    }

    #[derive(Default)]
    struct Inert {
        events: Vec<Event>,
        code: u8,
        addresses: Vec<u8>,
        snapshot: Option<Json>,
        error: OsString,
    }

    impl Runtime for Inert {
        fn notify(&mut self, body: &BlobBuf) -> u8 {
            self.events.push(Event::Notify(
                convert::fields_to_json(body.payload()).unwrap(),
            ));
            self.code
        }
        fn load(&mut self, modules: &[&str]) {
            self.events.push(Event::Load(
                modules.iter().map(|module| (*module).into()).collect(),
            ));
        }
        fn resolve(&mut self, server: &[u8]) -> Vec<u8> {
            self.events.push(Event::Resolve(server.to_vec()));
            self.addresses.clone()
        }
        fn wait(&mut self, secs: u64) {
            self.events.push(Event::Wait(secs));
        }
        fn snapshot(&mut self) -> Option<Json> {
            self.events.push(Event::Snapshot);
            self.snapshot.clone()
        }
        fn inherited(&self, key: &str) -> OsString {
            if key == "ERROR" {
                self.error.clone()
            } else {
                OsString::new()
            }
        }
    }

    const STOCK: Installed = Installed {
        pppd: true,
        plugins: [Plugin::Present, Plugin::Missing, Plugin::Missing],
        ipv6: true,
    };
    const ALL: Installed = Installed {
        pppd: true,
        plugins: [Plugin::Present; 3],
        ipv6: true,
    };

    fn execute(installed: &Installed, args: &[&str], rt: &mut Inert) -> (u8, String, String) {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = dispatch(
            installed,
            args.iter().copied().map(OsString::from),
            rt,
            &mut out,
            &mut err,
        )
        .unwrap();
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn exact_ordered_original_descriptor_schema_with_or_without_ipv6() {
        for (ipv6, fingerprints) in [
            (
                true,
                [
                    (510, "dc69da724bedbeb2ce7fe42e1349eedd"),
                    (592, "31a744e108059f202d7538e0b123ce92"),
                    (545, "d4c1ac83016cbf142870d27355d1452f"),
                    (527, "af17ce9447824011ff14a71498e86123"),
                ],
            ),
            (
                false,
                [
                    (499, "789c3c426bf9077bebf344656eaf6f44"),
                    (581, "4794b40682036bfa3b9e04dd8fd842f2"),
                    (534, "0a311a4235f9a18a8028cadfeea7fbcd"),
                    (516, "615fe8dbb59dc45da0ab771d9453341d"),
                ],
            ),
        ] {
            let mut rt = Inert::default();
            let installed = Installed { ipv6, ..ALL };
            let (code, dump, err) = execute(&installed, &["", "dump"], &mut rt);
            assert_eq!(code, 0);
            assert!(err.is_empty() && rt.events.is_empty());
            assert_eq!(dump.lines().count(), 4);
            for (line, expected) in dump.lines().zip(fingerprints) {
                let fingerprint: String = digest::md5(line.as_bytes())
                    .into_iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                assert_eq!((line.len(), fingerprint.as_str()), expected);
            }
        }
        let mut rt = Inert::default();
        for argv in [["", "dump"], ["ppp", "dump"]] {
            let (code, dump, err) = execute(&STOCK, &argv, &mut rt);
            assert_eq!(code, 1);
            assert_eq!(dump.lines().count(), 2);
            assert!(err.is_empty() && rt.events.is_empty());
        }
    }

    #[test]
    fn registration_gates_pppd_absence_and_single_regular_plugin_file() {
        let missing_binary = Installed { pppd: false, ..ALL };
        let mut rt = Inert::default();
        for argv in [
            vec!["", "dump"],
            vec!["pppoe", "setup", "synthetic", "{}", "fake"],
        ] {
            assert_eq!(
                execute(&missing_binary, &argv, &mut rt),
                (0, String::new(), String::new())
            );
            assert!(rt.events.is_empty());
        }

        let template = std::env::temp_dir().join("owrt-ppp-provider-XXXXXX");
        let (file, path) = owrt_uci::sys::mkstemp(template.to_str().unwrap()).unwrap();
        drop(file);
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let root = Path::new(&path);
        fs::create_dir(root.join("a")).unwrap();
        fs::create_dir(root.join(".hidden")).unwrap();
        fs::write(root.join(".hidden/pptp.so"), b"inert").unwrap();
        assert_eq!(plugin(root, "pptp.so"), Plugin::Missing);
        fs::write(root.join("a/pptp.so"), b"inert").unwrap();
        assert_eq!(plugin(root, "pptp.so"), Plugin::Present);
        fs::create_dir(root.join("b")).unwrap();
        std::os::unix::fs::symlink("missing", root.join("b/pptp.so")).unwrap();
        assert_eq!(plugin(root, "pptp.so"), Plugin::Ambiguous);
        fs::remove_file(root.join("a/pptp.so")).unwrap();
        assert_eq!(plugin(root, "pptp.so"), Plugin::Missing);
        fs::remove_dir_all(root).unwrap();
    }

    fn assert_launch(event: &Event, last: &[&str], local: Option<&str>, mtu: Option<&str>) {
        let Event::Notify(message) = event else {
            panic!("expected launch: {event:?}")
        };
        assert_eq!(message.get("action"), Some(&Json::Int(1)));
        assert_eq!(
            message.get("interface").and_then(Json::as_str),
            Some("synthetic")
        );
        assert!(message.get("env").is_none());
        let command = message
            .get("command")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(command[0], "/usr/sbin/pppd");
        assert!(command.ends_with(last), "wrong args {command:?}");
        if let Some(local) = local {
            assert_eq!(command[6], local);
        }
        if let Some(mtu) = mtu {
            assert!(
                command
                    .windows(4)
                    .any(|args| args == ["mtu", mtu, "mru", mtu])
            );
        }
    }

    #[test]
    fn serial_ethernet_and_atm_keep_whitespace_order_and_outer_status() {
        let mut rt = Inert {
            code: 7,
            ..Inert::default()
        };
        assert_eq!(
            execute(
                &STOCK,
                &[
                    "ppp",
                    "setup",
                    "synthetic",
                    r#"{"device":"mock tty"}"#,
                    "unused"
                ],
                &mut rt
            )
            .0,
            1
        );
        assert_eq!(rt.events.len(), 1);
        assert_launch(&rt.events[0], &["mock tty"], None, None);
        rt.events.clear();
        assert_eq!(
            execute(
                &STOCK,
                &["pppoe", "setup", "synthetic", "{}", "mock eth"],
                &mut rt
            )
            .0,
            1
        );
        assert_eq!(rt.events.len(), 2);
        assert_eq!(
            rt.events[0],
            Event::Load(
                ["slhc", "ppp_generic", "pppox", "pppoe"]
                    .map(str::to_owned)
                    .to_vec()
            )
        );
        assert_launch(
            &rt.events[1],
            &["plugin", "pppoe.so", "nic-mock eth"],
            None,
            Some("1492"),
        );
        rt.events.clear();
        let conf = r#"{"mtu":1490,"ac":"ac name","service":"service name","ac_mac":"02:00:00:00:00:01","host_uniq":"fixture tag","padi_attempts":3,"padi_timeout":17}"#;
        assert_eq!(
            execute(
                &STOCK,
                &["pppoe", "setup", "synthetic", conf, "mock eth"],
                &mut rt
            )
            .0,
            1
        );
        assert_launch(
            &rt.events[1],
            &[
                "plugin",
                "pppoe.so",
                "rp_pppoe_ac",
                "ac name",
                "rp_pppoe_service",
                "service name",
                "pppoe-mac",
                "02:00:00:00:00:01",
                "host-uniq",
                "fixture tag",
                "pppoe-padi-attempts",
                "3",
                "pppoe-padi-timeout",
                "17",
                "nic-mock eth",
            ],
            None,
            Some("1490"),
        );
        for (conf, suffix) in [
            ("{}", ["plugin", "pppoatm.so", "8.35", "llc-encaps"]),
            (
                r#"{"atmdev":4,"vpi":0,"vci":36,"encaps":"vc"}"#,
                ["plugin", "pppoatm.so", "4.0.36", "vc-encaps"],
            ),
        ] {
            rt.events.clear();
            assert_eq!(
                execute(
                    &ALL,
                    &["pppoa", "setup", "synthetic", conf, "unused"],
                    &mut rt
                )
                .0,
                0
            );
            assert_eq!(rt.events.len(), 2);
            assert_launch(&rt.events[1], &suffix, None, None);
        }
    }

    fn packet(source: &str) -> Event {
        Event::Notify(json::parse(source).unwrap())
    }

    #[test]
    fn pptp_success_and_explicit_failure_have_exact_notification_order() {
        let mut rt = Inert {
            code: 7,
            addresses: b"192.0.2.21\n192.0.2.22\n".to_vec(),
            ..Inert::default()
        };
        let success = execute(
            &ALL,
            &[
                "pptp",
                "setup",
                "synthetic",
                r#"{"server":"known.test","interface":"uplink"}"#,
                "",
            ],
            &mut rt,
        );
        assert_eq!(success, (7, String::new(), String::new()));
        assert_eq!(
            &rt.events[..5],
            &[
                Event::Resolve(b"known.test".to_vec()),
                packet(
                    r#"{"action":6,"host":"192.0.2.21","ifname":"uplink","interface":"synthetic"}"#
                ),
                packet(
                    r#"{"action":6,"host":"192.0.2.22","ifname":"uplink","interface":"synthetic"}"#
                ),
                Event::Load(
                    [
                        "slhc",
                        "ppp_generic",
                        "ppp_async",
                        "ppp_mppe",
                        "ip_gre",
                        "gre",
                        "pptp"
                    ]
                    .map(str::to_owned)
                    .to_vec()
                ),
                Event::Wait(1),
            ]
        );
        assert_eq!(rt.events.len(), 6);
        assert_launch(
            &rt.events[5],
            &[
                "plugin",
                "pptp.so",
                "pptp_server",
                "known.test",
                "file",
                "/etc/ppp/options.pptp",
            ],
            None,
            None,
        );
        rt.addresses.clear();
        for conf in [r#"{"server":"unknown.test"}"#, "{}"] {
            rt.events.clear();
            let failed = execute(&ALL, &["pptp", "setup", "synthetic", conf, ""], &mut rt);
            assert_eq!(
                failed,
                (
                    1,
                    "Could not resolve server address\n".into(),
                    String::new()
                )
            );
            assert!(rt.events.ends_with(&[
                Event::Wait(5),
                packet(r#"{"action":7,"interface":"synthetic"}"#)
            ]));
            assert_eq!(rt.events.len(), if conf == "{}" { 2 } else { 3 });
        }
    }

    #[test]
    fn dependency_teardown_and_missing_protocol_never_start_a_ppp_process() {
        let mut rt = Inert { error: "2".into(), snapshot: Some(json::parse(r#"{"interface":[{"interface":"lab-source","ipv4-address":[{"address":"192.0.2.21","mask":32},{"address":"192.0.2.22","mask":24}]}]}"#).unwrap()), ..Inert::default() };
        let conf = r#"{"device":"mock tty","unnumbered":"lab-source"}"#;
        assert_eq!(
            execute(&STOCK, &["ppp", "setup", "synthetic", conf, ""], &mut rt).0,
            1
        );
        assert_eq!(
            &rt.events[..2],
            &[
                packet(r#"{"action":6,"host":"","ifname":"lab-source","interface":"synthetic"}"#),
                Event::Snapshot,
            ]
        );
        assert_launch(&rt.events[2], &["mock tty"], Some("192.0.2.22:"), None);
        rt.events.clear();
        assert_eq!(
            execute(
                &STOCK,
                &[
                    "ppp",
                    "setup",
                    "synthetic",
                    r#"{"unnumbered":"absent-source"}"#,
                    ""
                ],
                &mut rt
            )
            .0,
            1
        );
        assert_eq!(
            rt.events,
            [
                packet(
                    r#"{"action":6,"host":"","ifname":"absent-source","interface":"synthetic"}"#
                ),
                Event::Snapshot,
                packet(r#"{"action":4,"interface":"synthetic"}"#),
            ]
        );
        rt.events.clear();
        assert_eq!(
            execute(
                &STOCK,
                &["ppp", "teardown", "synthetic", "{}", "mock"],
                &mut rt
            )
            .0,
            1
        );
        assert_eq!(
            rt.events,
            [
                packet(r#"{"action":3,"error":["OPTION_ERROR"],"interface":"synthetic"}"#),
                packet(r#"{"action":4,"interface":"synthetic"}"#),
                packet(r#"{"action":2,"interface":"synthetic"}"#),
            ]
        );
        rt.events.clear();
        for protocol in ["pppoa", "unsupported"] {
            assert_eq!(
                execute(
                    &STOCK,
                    &[protocol, "setup", "synthetic", "{}", "mock"],
                    &mut rt
                ),
                (1, String::new(), String::new())
            );
        }
        let (code, out, err) = execute(
            &STOCK,
            &["ppp", "renew", "synthetic", "{}", "mock"],
            &mut rt,
        );
        assert_eq!(code, 1);
        assert!(
            out.is_empty() && err.contains("proto_ppp_renew: not found") && rt.events.is_empty()
        );
    }
}
