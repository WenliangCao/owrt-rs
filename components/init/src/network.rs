//! S20 network owns the service definition, not netifd's state. In
//! particular ifdown -a means a bus snapshot, not a walk of /etc/config.
use crate::{
    config::respawn,
    wire::{Registration, Schema, request, strings},
};
use owrt_ubus::{BlobBuf, Connection};
use owrt_uci::Section;
use std::{io, path::Path, time::Duration};

const fn schema(section: &'static str, fields: &'static [&'static str]) -> Schema {
    Schema {
        package: "network",
        section,
        fields,
    }
}
const fn rule(src: &'static str, dest: &'static str) -> [&'static str; 10] {
    [
        "in:string",
        "out:string",
        src,
        dest,
        "tos:range(0,31)",
        "mark:string",
        "invert:bool",
        "lookup:or(range(0,65535),string)",
        "goto:range(0,65535)",
        r#"action:or("prohibit", "unreachable", "blackhole", "throw")"#,
    ]
}

const SCHEMAS: &[Schema] = &[
    schema(
        "atm-bridge",
        &[
            "unit:uinteger:0",
            "vci:range(32, 65535):35",
            "vpi:range(0, 255):8",
            "atmdev:uinteger:0",
            r#"encaps:or("llc", "vc"):llc"#,
            r#"payload:or("bridged", "routed"):bridged"#,
        ],
    ),
    schema(
        "route",
        &[
            "interface:string",
            "target:cidr4",
            "netmask:netmask4",
            "gateway:ip4addr",
            "metric:uinteger",
            "mtu:uinteger",
            "table:or(range(0,65535),string)",
        ],
    ),
    schema(
        "route6",
        &[
            "interface:string",
            "target:cidr6",
            "gateway:ip6addr",
            "metric:uinteger",
            "mtu:uinteger",
            "table:or(range(0,65535),string)",
        ],
    ),
    schema("rule", &rule("src:cidr4", "dest:cidr4")),
    schema("rule6", &rule("src:cidr6", "dest:cidr6")),
    schema(
        "switch",
        &[
            "name:string",
            "enable:bool",
            "enable_vlan:bool",
            "reset:bool",
            "ar8xxx_mib_poll_interval:uinteger",
            "ar8xxx_mib_type:range(0,1)",
        ],
    ),
    schema(
        "switch_vlan",
        &["device:string", "vlan:uinteger", "ports:list(ports)"],
    ),
];

pub fn register(
    reg: &mut Registration,
    system: &[Section],
    ipv6: bool,
    core: bool,
) -> io::Result<()> {
    reg.instance("", &["/sbin/netifd"], |b| {
        respawn(b, system);
        strings(b, "watch", &["network.interface"]);
        if core {
            let section = b.msg_open_table("limits");
            b.msg_string("core", "unlimited");
            b.msg_close(section);
        }
    })?;
    reg.reload(&["network", "wireless"]);
    for item in SCHEMAS {
        if ipv6 || !matches!(item.section, "route6" | "rule6") {
            reg.validator(item)
        }
    }
    Ok(())
}

pub fn reload() -> io::Result<u8> {
    // No setup_switch in the supported device roots. Refuse unexamined
    // shell hooks at staging rather than silently dropping arbitrary work.
    match request("network", "reload", &BlobBuf::new()) {
        Ok(_) => Ok(0),
        Err(e) if owrt_ubus::conn::error_status(&e) == Some(owrt_ubus::status::NOT_FOUND) => {
            eprintln!("Command failed: Not found");
            Ok(1)
        }
        Err(e) => Err(e),
    }
}

fn down_all() -> io::Result<()> {
    let objects = Connection::connect_timeout(None, Duration::from_secs(30))?
        .lookup(Some("network.interface.*"), 30_000)?;
    // Keep the returned order and target the aggregate method even if
    // an individual object goes away between the snapshot and this call.
    for item in objects {
        let Some(name) = item.path.strip_prefix("network.interface.") else {
            continue;
        };
        let mut args = BlobBuf::new();
        args.msg_string("interface", name);
        if let Err(e) = request("network.interface", "down", &args) {
            eprintln!("owrt-init: interface down: {e}");
        }
    }
    Ok(())
}

pub enum Drain {
    Stop,
    Shutdown,
}

pub fn drain(mode: Drain) {
    use std::os::unix::fs::PermissionsExt;
    if matches!(mode, Drain::Stop)
        && Path::new("/sbin/wifi")
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        && let Err(e) = request("network.wireless", "down", &BlobBuf::new())
    {
        eprintln!("owrt-init: wireless down: {e}");
    }
    if let Err(e) = down_all() {
        eprintln!("owrt-init: interface list: {e}");
    }
    // This grace period is part of the shutdown protocol, even with an
    // empty snapshot or a failed bus. Only Stop proceeds to service.delete.
    std::thread::sleep(Duration::from_secs(1));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{UNITS, Unit};
    use owrt_ubus::{
        convert::fields_to_json,
        json::{self, Json},
    };

    #[test]
    fn stock_and_v041_boot_wire_image() -> io::Result<()> {
        use owrt_uci::{Opt, OptionValue};
        // Both unmodified S20 entries emitted this same ordered object;
        // the source captures use a non-default respawn policy.
        let expected=json::parse(r#"{"name":"network","script":"/etc/rc.d/S20network",
            "instances":{"instance1":{"command":["/sbin/netifd"],"respawn":["1234","3","6"],"watch":["network.interface"],"limits":{"core":"unlimited"}}},
            "triggers":[
                ["config.change",["if",["eq","package","network"],["run_script","/etc/init.d/network","reload"]],1000],
                ["config.change",["if",["eq","package","wireless"],["run_script","/etc/init.d/network","reload"]],1000]
            ],
            "validate":[
                {"package":"network","type":"atm-bridge","data":{"unit":"uinteger","vci":"range(32, 65535)","vpi":"range(0, 255)","atmdev":"uinteger","encaps":"or(llc, vc)","payload":"or(bridged, routed)"}},
                {"package":"network","type":"route","data":{"interface":"string","target":"cidr4","netmask":"netmask4","gateway":"ip4addr","metric":"uinteger","mtu":"uinteger","table":"or(range(0,65535),string)"}},
                {"package":"network","type":"route6","data":{"interface":"string","target":"cidr6","gateway":"ip6addr","metric":"uinteger","mtu":"uinteger","table":"or(range(0,65535),string)"}},
                {"package":"network","type":"rule","data":{"in":"string","out":"string","src":"cidr4","dest":"cidr4","tos":"range(0,31)","mark":"string","invert":"bool","lookup":"or(range(0,65535),string)","goto":"range(0,65535)","action":"or(prohibit, unreachable, blackhole, throw)"}},
                {"package":"network","type":"rule6","data":{"in":"string","out":"string","src":"cidr6","dest":"cidr6","tos":"range(0,31)","mark":"string","invert":"bool","lookup":"or(range(0,65535),string)","goto":"range(0,65535)","action":"or(prohibit, unreachable, blackhole, throw)"}},
                {"package":"network","type":"switch","data":{"name":"string","enable":"bool","enable_vlan":"bool","reset":"bool","ar8xxx_mib_poll_interval":"uinteger","ar8xxx_mib_type":"range(0,1)"}},
                {"package":"network","type":"switch_vlan","data":{"device":"string","vlan":"uinteger","ports":"list(ports)"}}
            ]
        }"#).unwrap();
        let service = Section {
            name: "cfg0".into(),
            ty: "service".into(),
            anonymous: true,
            options: [("threshold", "1234"), ("timeout", "3"), ("retry", "6")]
                .into_iter()
                .map(|(key, value)| Opt {
                    name: format!("respawn_{key}"),
                    value: OptionValue::Str(value.into()),
                })
                .collect(),
        };
        let spec = *UNITS.iter().find(|s| s.unit == Unit::Network).unwrap();
        let mut reg = Registration::new(spec, "/etc/rc.d/S20network", false);
        register(&mut reg, &[service], true, true)?;
        assert_eq!(
            reg.finish()?.payload(),
            owrt_ubus::convert::object_to_payload(&expected)
        );
        Ok(())
    }

    #[test]
    fn conditional_schemas_preserve_description_order_and_wire_types() -> io::Result<()> {
        let spec = *UNITS.iter().find(|s| s.unit == Unit::Network).unwrap();
        for ipv6 in [false, true] {
            for core in [false, true] {
                let mut reg = Registration::new(spec, "/etc/rc.d/S20network", false);
                register(&mut reg, &[], ipv6, core)?;
                let msg = fields_to_json(reg.finish()?.payload()).unwrap();
                let net = msg.get("instances").unwrap().get("instance1").unwrap();
                let respawn = json::parse(r#"["3600","5","5"]"#).unwrap();
                let watch = json::parse(r#"["network.interface"]"#).unwrap();
                assert_eq!(net.get("respawn"), Some(&respawn));
                assert_eq!(net.get("watch"), Some(&watch));
                assert_eq!(net.get("limits").is_some(), core);
                if core {
                    assert_eq!(
                        net.get("limits")
                            .unwrap()
                            .get("core")
                            .and_then(Json::as_str),
                        Some("unlimited")
                    );
                }
                let schemas = msg.get("validate").unwrap().as_array().unwrap();
                let names = schemas
                    .iter()
                    .map(|v| v.get("type").unwrap().as_str().unwrap())
                    .collect::<Vec<_>>();
                if ipv6 {
                    assert_eq!(
                        names,
                        [
                            "atm-bridge",
                            "route",
                            "route6",
                            "rule",
                            "rule6",
                            "switch",
                            "switch_vlan"
                        ]
                    );
                } else {
                    assert_eq!(
                        names,
                        ["atm-bridge", "route", "rule", "switch", "switch_vlan"]
                    );
                }
                let desc = |name: &str, field: &str| {
                    schemas
                        .iter()
                        .find(|s| s.get("type").and_then(Json::as_str) == Some(name))
                        .unwrap()
                        .get("data")
                        .unwrap()
                        .get(field)
                        .and_then(Json::as_str)
                };
                assert_eq!(desc("atm-bridge", "vpi"), Some("range(0, 255)"));
                assert_eq!(desc("atm-bridge", "encaps"), Some("or(llc, vc)"));
                assert_eq!(
                    desc("rule", "action"),
                    Some("or(prohibit, unreachable, blackhole, throw)")
                );
                assert_eq!(desc("route", "netmask"), Some("netmask4"));
                if ipv6 {
                    assert_eq!(desc("route6", "netmask"), None);
                }
            }
        }
        Ok(())
    }
}
