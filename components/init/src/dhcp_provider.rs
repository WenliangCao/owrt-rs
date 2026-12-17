//! Native netifd provider entry points. The existing `.sh` filenames are part
//! of discovery, but neither a shell nor an external JSON dumper is needed.
use crate::{dhcp_lifecycle, dhcp_v4_setup, dhcp_v6_setup};
use owrt_ubus::json::Json;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt as _;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Provider {
    V4,
    V6,
}

#[derive(Clone, Copy)]
enum FieldKind {
    Array = 1,
    String = 3,
    Integer = 5,
    Boolean = 7,
}

const V4: &[(&str, FieldKind)] = {
    use FieldKind::{Array, Boolean, String};
    &[
        ("ipaddr:ipaddr", String),
        ("hostname:hostname", String),
        ("clientid", String),
        ("sendclientid", String),
        ("vendorid", String),
        ("broadcast:bool", Boolean),
        ("norelease:bool", Boolean),
        ("reqopts:list(string)", String),
        ("defaultreqopts:bool", Boolean),
        ("iface6rd", String),
        ("sendopts:list(string)", Array),
        ("delegate", Boolean),
        ("zone6rd", String),
        ("zone", String),
        ("mtu6rd", String),
        ("customroutes", String),
        ("classlessroute", Boolean),
    ]
};

const V6: &[(&str, FieldKind)] = {
    use FieldKind::{Array, Boolean, Integer, String};
    &[
        (r#"reqaddress:or("try","force","none")"#, String),
        ("reqprefix", String),
        ("clientid", String),
        (r#"sendclientid:or("auto","global","hardware")"#, String),
        ("reqopts:list(uinteger)", String),
        ("defaultreqopts:bool", String),
        ("noslaaconly:bool", String),
        ("forceprefix:bool", String),
        ("extendprefix:bool", String),
        ("norelease:bool", String),
        ("strict_rfc7550", Boolean),
        ("noserverunicast:bool", String),
        ("noclientfqdn:bool", String),
        ("noacceptreconfig:bool", String),
        ("ip6prefix:list(ip6addr)", Array),
        ("iface_dslite", String),
        ("zone_dslite", String),
        ("encaplimit_dslite", String),
        ("mtu_dslite", Integer),
        ("iface_map", String),
        ("zone_map", String),
        ("encaplimit_map", String),
        ("iface_464xlat", String),
        ("zone_464xlat", String),
        ("zone", String),
        ("ip6ifaceid:ip6addr", String),
        ("userclass", String),
        ("vendorclass", String),
        ("sendopts:list(string)", Array),
        ("delegate", Boolean),
        ("skpriority", Integer),
        ("soltimeout", Integer),
        ("fakeroutes", Boolean),
        ("sourcefilter", Boolean),
        ("keep_ra_dnslifetime", Boolean),
        ("ra_holdoff", Integer),
        ("verbose:range(0, 7)", Integer),
        ("dynamic", Boolean),
    ]
};

impl Provider {
    pub fn from_applet(name: &OsStr) -> Option<Self> {
        match name.as_bytes() {
            b"dhcp.sh" => Some(Self::V4),
            b"dhcpv6.sh" => Some(Self::V6),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::V4 => "dhcp",
            Self::V6 => "dhcpv6",
        }
    }

    fn descriptor(self) -> Json {
        let config = match self {
            Self::V4 => V4,
            Self::V6 => V6,
        };
        let mut fields = vec![
            ("name".to_owned(), Json::Str(self.name().to_owned())),
            (
                "config".to_owned(),
                Json::Array(
                    config
                        .iter()
                        .map(|(name, kind)| {
                            Json::Array(vec![
                                Json::Str((*name).to_owned()),
                                Json::Int(*kind as i64),
                            ])
                        })
                        .collect(),
                ),
            ),
        ];
        fields.extend(
            [
                ("no-device", false),
                ("no-device-config", false),
                ("no-proto-task", false),
                ("available", false),
                ("renew-handler", true),
                ("lasterror", false),
                ("teardown-on-l3-link-down", false),
            ]
            .map(|(name, value)| (name.to_owned(), Json::Bool(value))),
        );
        Json::Object(fields)
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Call {
    Setup {
        interface: OsString,
        device: OsString,
        config: OsString,
    },
    Lifecycle {
        interface: OsString,
        renew: bool,
    },
}

fn dispatch(
    provider: Provider,
    argv: impl IntoIterator<Item = OsString>,
    mut stdout: impl Write,
    mut stderr: impl Write,
    call: impl FnOnce(Call) -> io::Result<u8>,
) -> io::Result<u8> {
    let mut argv = argv.into_iter();
    let selector = argv.next().unwrap_or_default();
    let command = argv.next().unwrap_or_default();
    match command.as_bytes() {
        b"dump" => {
            stdout.write_all(&provider.descriptor().to_bytes())?;
            stdout.write_all(b"\n")?;
            stdout.flush()?;
            Ok(0)
        }
        b"setup" | b"renew" | b"teardown" => {
            if selector != provider.name() {
                return Ok(0);
            }
            let interface = argv.next().unwrap_or_default();
            if command == "setup" {
                let config = argv.next().unwrap_or_default();
                let device = argv.next().unwrap_or_default();
                call(Call::Setup {
                    interface,
                    device,
                    config,
                })
            } else {
                call(Call::Lifecycle {
                    interface,
                    renew: command == "renew",
                })
            }
        }
        _ => {
            writeln!(
                stderr,
                "{}.sh: unsupported provider command",
                provider.name()
            )?;
            Ok(127)
        }
    }
}

pub fn run(provider: Provider, argv: impl IntoIterator<Item = OsString>) -> io::Result<u8> {
    dispatch(
        provider,
        argv,
        io::stdout(),
        io::stderr(),
        |call| match call {
            Call::Setup {
                interface,
                device,
                config,
            } => match provider {
                Provider::V4 => dhcp_v4_setup::run([interface, device, config]),
                Provider::V6 => dhcp_v6_setup::run([
                    interface,
                    device,
                    config,
                    std::env::var_os("encaplimit_464xlat").unwrap_or_default(),
                ]),
            },
            Call::Lifecycle { interface, renew } => dhcp_lifecycle::run([
                OsString::from(if renew { "renew" } else { "stop" }),
                interface,
            ]),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::digest;

    #[test]
    fn exact_ordered_reference_registration() {
        for (provider, len, fingerprint) in [
            (Provider::V4, 505, "c456672e3e424c61644b6517f081d726"),
            (Provider::V6, 1029, "ece1c2fb33637ded0cb33a8ed928c39f"),
        ] {
            for name in ["", provider.name(), "wrong"] {
                let mut out = Vec::new();
                assert_eq!(
                    dispatch(
                        provider,
                        [name, "dump"].map(OsString::from),
                        &mut out,
                        Vec::new(),
                        |_| {
                            panic!("dump must not dispatch setup or lifecycle");
                        }
                    )
                    .unwrap(),
                    0
                );
                let payload = out.strip_suffix(b"\n").unwrap();
                // Regression fingerprint of normalized JSON from both pinned
                // originals; not used for authentication or packaging.
                let hash: String = digest::md5(payload)
                    .into_iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                assert_eq!((payload.len(), hash.as_str()), (len, fingerprint));
            }
        }
    }

    #[test]
    fn provider_identity_mismatch_failure_and_forwarding_preserve_paths() {
        for (file, provider) in [("dhcp.sh", Provider::V4), ("dhcpv6.sh", Provider::V6)] {
            assert_eq!(Provider::from_applet(file.as_ref()), Some(provider));
            assert_eq!(Provider::from_applet("other.sh".as_ref()), None);
            for command in ["setup", "renew", "teardown"] {
                let mut out = Vec::new();
                let mut err = Vec::new();
                let mismatch = dispatch(
                    provider,
                    ["wrong", command].map(OsString::from),
                    &mut out,
                    &mut err,
                    |_| {
                        panic!("mismatched provider must not dispatch");
                    },
                )
                .unwrap();
                assert_eq!(mismatch, 0);
                assert!(out.is_empty() && err.is_empty());
                for result in [0_u8, 7, 255] {
                    let argv = [
                        provider.name(),
                        command,
                        "synthetic",
                        r#"{"note":"a b"}"#,
                        "eth0.35",
                        "ignored",
                    ];
                    assert_eq!(
                        dispatch(
                            provider,
                            argv.map(OsString::from),
                            &mut out,
                            &mut err,
                            |call| {
                                let expected = if command == "setup" {
                                    Call::Setup {
                                        interface: "synthetic".into(),
                                        device: "eth0.35".into(),
                                        config: argv[3].into(),
                                    }
                                } else {
                                    Call::Lifecycle {
                                        interface: "synthetic".into(),
                                        renew: command == "renew",
                                    }
                                };
                                assert_eq!(call, expected);
                                Ok(result)
                            }
                        )
                        .unwrap(),
                        result
                    );
                    assert!(out.is_empty() && err.is_empty());
                }
            }
            for argv in [
                vec![],
                vec![provider.name()],
                vec![provider.name(), "unknown"],
            ] {
                let mut err = Vec::new();
                assert_eq!(
                    dispatch(
                        provider,
                        argv.into_iter().map(OsString::from),
                        Vec::new(),
                        &mut err,
                        |_| {
                            panic!("unknown provider command must not dispatch");
                        }
                    )
                    .unwrap(),
                    127
                );
                assert!(!err.is_empty());
            }
            let result = dispatch(
                provider,
                [provider.name(), "setup", "synthetic", "{}"].map(OsString::from),
                Vec::new(),
                Vec::new(),
                |call| {
                    assert_eq!(
                        call,
                        Call::Setup {
                            interface: "synthetic".into(),
                            device: OsString::new(),
                            config: "{}".into()
                        }
                    );
                    Ok(7)
                },
            )
            .unwrap();
            assert_eq!(result, 7);
        }
    }
}
