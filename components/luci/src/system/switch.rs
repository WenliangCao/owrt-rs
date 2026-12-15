//! The legacy switch editor reads the physical port layout from board
//! metadata, the available options from rpcd, and membership from the
//! caller's UCI session. Link changes are live, not configuration changes.
mod edit;
mod render;

use super::{
    Call, Json, Page, Request, Response, Session, Status, flag, input, members, package,
    rows::Rows, text, values,
};
use crate::{bus::string, overview::natural};
use std::collections::BTreeMap;

pub const PATH: &str = "admin/network/switch";
const CONFIG: &str = "network";

fn number(value: Option<&Json>) -> Option<u16> {
    match value? {
        Json::Int(n) => u16::try_from(*n).ok(),
        Json::Str(n) => n.parse().ok(),
        _ => None,
    }
}

struct Port {
    id: u16,
    label: String,
    device: Option<String>,
}

fn topology(board: &Json, name: &str) -> Option<Vec<Port>> {
    let ports = board.get("switch")?.get(name)?.get("ports")?.as_array()?;
    let mut positions = Vec::new();
    let mut counts = BTreeMap::new();
    for port in ports {
        let Some(id) = number(port.get("num")) else {
            continue;
        };
        let device = text(port, "device");
        let role = match text(port, "role") {
            Some(role) if !role.is_empty() => role,
            _ if device.is_some() => "cpu",
            _ => continue,
        };
        let index = number(port.get("index")).unwrap_or(id);
        *counts.entry(role).or_insert(0_u32) += 1;
        positions.push((role, index, id, device));
    }
    positions.sort_by(|a, b| natural(a.0, b.0).then(a.1.cmp(&b.1)));
    let mut seen = BTreeMap::new();
    Some(
        positions
            .into_iter()
            .map(|(role, _, id, device)| {
                let label = if role == "cpu" {
                    format!("CPU ({})", device.unwrap_or("undefined"))
                } else if counts[role] > 1 {
                    let n = seen.entry(role).or_insert(0_u32);
                    *n += 1;
                    format!("{} {n}", role.to_uppercase())
                } else {
                    role.to_uppercase()
                };
                Port {
                    id,
                    label,
                    device: device.map(str::to_owned),
                }
            })
            .collect(),
    )
}

fn fallback() -> Vec<Port> {
    (0..=5)
        .map(|id| Port {
            id,
            label: if id == 5 {
                "CPU (eth0)".to_owned()
            } else {
                format!("Port {}", id + 1)
            },
            device: (id == 5).then(|| "eth0".to_owned()),
        })
        .collect()
}

// The plugin describes a closed set of UCI options. Reject any attempt
// to introduce an arbitrary key through a malformed features response.
struct Features {
    title: Option<String>,
    vid: Option<&'static str>,
    bounds: (u16, u16),
    extended: bool,
    vlan: bool,
    learning: bool,
    jumbo: bool,
    mirror: bool,
}
impl Features {
    fn read(value: &Json) -> Result<Self, Status> {
        let vid = match text(value, "vid_option") {
            Some("vid") => Some("vid"),
            Some("tag") => Some("tag"),
            Some("pvid") => Some("pvid"),
            None => None,
            _ => return Err(Status::Unavailable),
        };
        let min = number(value.get("min_vid")).unwrap_or(0);
        let max = if vid.is_some() {
            4094
        } else {
            number(value.get("num_vlans"))
                .unwrap_or(16)
                .saturating_sub(1)
        };
        if min > max {
            return Err(Status::Unavailable);
        }
        Ok(Self {
            title: text(value, "switch_title")
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            vid,
            bounds: (min, max),
            extended: text(value, "vlan4k_option") == Some("enable_vlan4k"),
            vlan: text(value, "vlan_option") == Some("enable_vlan"),
            learning: text(value, "learning_option") == Some("enable_learning"),
            jumbo: text(value, "jumbo_option") == Some("max_length"),
            mirror: text(value, "mirror_option") == Some("enable_mirror_rx"),
        })
    }

    fn flags(
        &self,
    ) -> impl Iterator<Item = (&'static str, &'static str, &'static str, Option<bool>)> {
        [
            (
                self.vlan,
                "enable_vlan",
                "Enable VLAN functionality",
                "1",
                None,
            ),
            (
                self.learning,
                "enable_learning",
                "Enable learning and aging",
                "1",
                Some(true),
            ),
            (
                self.jumbo,
                "max_length",
                "Enable Jumbo Frame passthrough",
                "3",
                Some(false),
            ),
            (
                self.mirror,
                "enable_mirror_rx",
                "Enable mirroring of incoming packets",
                "1",
                Some(false),
            ),
            (
                self.mirror,
                "enable_mirror_tx",
                "Enable mirroring of outgoing packets",
                "1",
                Some(false),
            ),
        ]
        .into_iter()
        .filter_map(|(supported, key, label, on, default)| {
            supported.then_some((key, label, on, default))
        })
    }
    fn key(&self) -> &'static str {
        self.vid.unwrap_or("vlan")
    }

    fn id<'a>(&self, row: &'a Json) -> &'a str {
        text(row, self.key())
            .filter(|s| !s.is_empty())
            .or_else(|| text(row, "vlan"))
            .unwrap_or("")
    }
}

fn device<'a>(sid: &'a str, options: &'a Json) -> Result<&'a str, Status> {
    let name = text(options, "name")
        .filter(|n| !n.is_empty())
        .unwrap_or(sid);
    if name.starts_with('-')
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
    {
        return Err(Status::Bad);
    }
    Ok(name)
}

fn query(
    bus: &mut impl Call,
    s: &Session,
    name: &str,
    method: &'static str,
) -> Result<Json, Status> {
    s.invoke(bus, "luci", method, [("switch", string(name))])
        .map_err(Status::Ubus)
}

struct Fabric<'a> {
    sid: &'a str,
    name: &'a str,
    options: &'a Json,
    features: Features,
    ports: Vec<Port>,
    guessed: bool,
    vlans: Vec<(&'a str, &'a Json)>,
}

struct Snapshot<'a> {
    rows: &'a Rows,
    fabrics: Vec<Fabric<'a>>,
    revision: String,
}
impl<'a> Snapshot<'a> {
    fn read(rows: &'a Rows, bus: &mut impl Call, s: &Session) -> Result<Self, Status> {
        use sha2::{Digest, Sha256};
        let board = s
            .invoke(bus, "luci-rpc", "getBoardJSON", [])
            .map_err(Status::Ubus)?;
        let mut hash = Sha256::new();
        hash.update(rows.revision(&["switch", "switch_vlan", "interface"]));
        if let Some(layout) = board.get("switch") {
            hash.update(layout.to_bytes())
        }
        let mut fabrics = Vec::new();
        for (sid, options) in rows
            .iter()
            .filter(|(_, r)| text(r, ".type") == Some("switch"))
        {
            let name = device(sid, options)?;
            let layout = topology(&board, name);
            let guessed = layout.is_none();
            let ports = layout.unwrap_or_else(fallback);
            let raw = if guessed {
                Json::Null
            } else {
                query(bus, s, name, "getSwconfigFeatures")?
            };
            hash.update(raw.to_bytes());
            let features = Features::read(&raw)?;
            let mut vlans = rows
                .iter()
                .filter(|(_, r)| {
                    text(r, ".type") == Some("switch_vlan") && text(r, "device") == Some(name)
                })
                .collect::<Vec<_>>();
            vlans.sort_by(|(_, a), (_, b)| {
                let key = |r: &Json| features.id(r).parse::<f64>().unwrap_or(9999.);
                key(a).total_cmp(&key(b))
            });
            fabrics.push(Fabric {
                sid,
                name,
                options,
                features,
                ports,
                guessed,
                vlans,
            });
        }
        Ok(Self {
            rows,
            fabrics,
            revision: crate::staging::hex(&hash.finalize()),
        })
    }
}

pub fn links(p: &Page, bus: &mut impl Call, s: &Session) -> Result<Response, Status> {
    let rows = Rows::new(package(bus, s, CONFIG)?)?;
    let mut links = Vec::new();
    for (sid, options) in rows
        .iter()
        .filter(|(_, r)| text(r, ".type") == Some("switch"))
    {
        let name = device(sid, options)?;
        let ports = query(bus, s, name, "getSwconfigPortState")?;
        links.push((name.to_owned(), render::links(p, &ports)));
    }
    Ok(Response::json(Json::Object(links).to_bytes()))
}

pub fn view(
    p: &Page,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
    notices: &[String],
) -> Result<String, Status> {
    let rows = Rows::new(package(bus, s, CONFIG)?)?;
    let snap = Snapshot::read(&rows, bus, s)?;
    render::view(p, bus, s, &snap, writable, notices)
}

pub fn submit(
    p: &Page,
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<Vec<String>, Status> {
    if !writable || !s.has(bus, "uci", CONFIG, "write") {
        return Err(Status::Forbidden);
    }
    req.action(&s.token, 2)?;
    let command = input(req, "command")?;
    let _guard = crate::cgi::edit_lock()?;
    let rows = Rows::new(package(bus, s, CONFIG)?)?;
    let snap = Snapshot::read(&rows, bus, s)?;
    if req.posted("before") != Some(&snap.revision) {
        return Err(Status::Bad);
    }
    let (journal, notices) = snap.plan(&command)?;
    journal.stage(bus, s)?;
    Ok(notices.into_iter().map(|m| render::notice(p, m)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;

    #[test]
    fn port_number_is_not_a_column_index() {
        let board = parse(
            r#"{"switch":{"sw":{"ports":[
           {"num":3,"role":"lan","index":1},
           {"num":1,"role":"wan"},
           {"num":5,"device":"eth0"},
           {"num":4,"role":"lan","index":0},
           {"num":7}
        ]}}}"#,
        )
        .unwrap();
        let ports = topology(&board, "sw").unwrap();
        assert_eq!(
            ports
                .iter()
                .map(|p| (p.id, p.label.as_str()))
                .collect::<Vec<_>>(),
            [(5, "CPU (eth0)"), (4, "LAN 1"), (3, "LAN 2"), (1, "WAN")]
        );
        assert!(topology(&board, "absent").is_none());
        let ports = fallback();
        assert_eq!(ports.len(), 6);
        assert_eq!(ports[5].device.as_deref(), Some("eth0"));
    }

    #[test]
    fn table_slot_and_explicit_vlan_id_are_distinct() {
        let row = parse(r#"{"vlan":"2","vid":"79"}"#).unwrap();
        let plain = Features::read(&Json::Null).unwrap();
        assert_eq!(plain.bounds, (0, 15));
        assert_eq!(plain.id(&row), "2");
        let explicit =
            Features::read(&parse(r#"{"num_vlans":"16","min_vid":1,"vid_option":"vid"}"#).unwrap())
                .unwrap();
        assert_eq!(explicit.bounds, (1, 4094));
        assert_eq!(explicit.id(&row), "79");
        assert_eq!(explicit.id(&parse(r#"{"vlan":"2"}"#).unwrap()), "2");
        assert!(Features::read(&parse(r#"{"vid_option":"vendor"}"#).unwrap()).is_err());
    }

    #[test]
    fn only_a_cpu_move_can_rewrite_the_legacy_binding() {
        let rows=Rows::new(parse(r#"{
            "sw":{".type":"switch",".index":0,".name":"sw","name":"switch0"},
            "lan":{".type":"interface",".index":1,".name":"lan","ifname":["dummy","eth0.7"]},
            "other":{".type":"interface",".index":2,".name":"other","device":"eth0.7"},
            "v":{".type":"switch_vlan",".index":3,".name":"v","device":"switch0","vlan":"1","vid":"7","ports":"0t 2u"}
        }"#).unwrap()).unwrap();
        let sw = Fabric {
            sid: "sw",
            name: "switch0",
            options: rows.find("sw").unwrap().1,
            guessed: false,
            features: Features::read(&parse(r#"{"vid_option":"vid"}"#).unwrap()).unwrap(),
            ports: vec![
                Port {
                    id: 0,
                    label: "cpu".to_owned(),
                    device: Some("eth0".to_owned()),
                },
                Port {
                    id: 2,
                    label: "lan".to_owned(),
                    device: None,
                },
            ],
            vlans: vec![rows.find("v").unwrap()],
        };
        let snap = Snapshot {
            rows: &rows,
            fabrics: vec![sw],
            revision: String::new(),
        };
        let action = r#"[["add","sw"],{"sw":{},"v":{"vid":"9","description":"","0":"t","2":"u"}}]"#;
        let (plan, moves) = snap.plan(&parse(action).unwrap()).unwrap();
        assert_eq!(moves.len(), 1);
        assert_eq!(moves[0].interface, "lan");
        assert_eq!(moves[0].from, "eth0.7");
        assert_eq!(moves[0].to, "eth0.9");
        assert_eq!(plan.add.len(), 1);
        assert_eq!(text(&plan.add[0].values, "vlan"), Some("2"));
        assert!(plan.add[0].values.get("vid").is_none());
        assert_eq!(
            plan.updates.last().unwrap().delta.set,
            [("ifname".to_owned(), string("dummy eth0.9"))]
        );
        for invalid in [
            action.replace("\"sw\"],", "\"v\"],"),
            action.replace("\"add\"", "\"remove\""),
            action.replace("\"9\"", "\"4095\""),
            action.replace("\"u\"", "\"tagged\""),
            action.replace("\"2\":\"u\"", "\"1\":\"u\""),
            action.replace("\"sw\":{}", "\"sw\":{\"vendor\":\"0\"}"),
        ] {
            assert!(snap.plan(&parse(&invalid).unwrap()).is_err(), "{invalid}");
        }
        let (_, moves) = snap
            .plan(&parse(&action.replace("\"9\"", "\"7\"").replace("\"u\"", "\"t\"")).unwrap())
            .unwrap();
        assert!(moves.is_empty());
    }
}
