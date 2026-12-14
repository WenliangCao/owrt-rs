//! Verify intent at the actual wdev.uc -> nl80211 / command boundary.
use super::*;
use crate::{device::format_macaddr, wifi::tests::identity};

fn str_field<'a>(j: &'a Json, key: &str) -> &'a str {
    j.get(key).unwrap().as_str().unwrap()
}
fn u32_field(j: &Json, key: &str) -> u32 {
    let Json::Int(num) = j.get(key).unwrap() else {
        panic!()
    };
    u32::try_from(*num).unwrap()
}

fn inventory(input: &Json, radio: i32) -> Vec<Link> {
    let mut links = vec![];
    for (i, (name, row)) in members(input.get("links")).iter().enumerate() {
        let mut a = Attrs::new();
        a.u32(1, 0)
            .u32(3, (i + 1) as u32)
            .str0(4, name)
            .u32(5, u32_field(row, "iftype"));
        let mac = parse_macaddr(str_field(row, "mac")).unwrap();
        a.bytes(6, &mac);
        if row.get("vif_radio_mask").is_some() {
            a.u32(333, u32_field(row, "vif_radio_mask"));
        }
        let Some(mut item) = Link::parse(a.as_bytes(), 0, radio).unwrap() else {
            continue;
        };
        item.down = str_field(row, "state") == "down";
        links.push(item);
    }
    links
}

pub(in crate::wifi) fn replay(rows: &Json) {
    let id = identity();
    for row in rows.as_array().unwrap() {
        let name = str_field(row, "name");
        let Json::Int(radio) = *row.get("radio").unwrap() else {
            panic!()
        };
        let radio = radio as i32;
        let links = inventory(row, radio);
        let mut used = links.iter().filter_map(|l| l.mac).collect::<BTreeSet<_>>();
        for address in row.get("used").unwrap().as_array().unwrap() {
            used.insert(parse_macaddr(address.as_str().unwrap()).unwrap());
        }
        let entries: Vec<_> = members(row.get("config"))
            .iter()
            .map(|(key, item)| {
                let mode = match str_field(item, "mode") {
                    "adhoc" => Mode::Adhoc,
                    "monitor" => Mode::Monitor,
                    "mesh" => Mode::Mesh,
                    _ => panic!(),
                };
                Entry::new(key, mode, members(Some(item)).to_vec()).unwrap()
            })
            .collect();
        let wanted = if entries.is_empty() {
            Desired::Reset
        } else {
            Desired::Set(&entries)
        };
        let d = diff(&links, row.get("previous").unwrap(), &Json::Null, &wanted).unwrap();
        let mut created = Vec::new();
        let mut mesh = Vec::new();
        let mut commands = Vec::new();
        for entry in d.create {
            let addr = entry.mac(&id, radio, &mut used).unwrap();
            let mut msg = Msg::new(1, 7, 0x400);
            entry.create(&mut msg, 0, radio, addr.as_ref());
            let mut r = vec![];
            for a in msg.attrs() {
                let (key, value) = match a.nla_type() {
                    1 => ("wiphy", Json::Int(a.get_u32().into())),
                    4 => (
                        "ifname",
                        Json::Str(
                            std::ffi::CStr::from_bytes_with_nul(a.data)
                                .unwrap()
                                .to_str()
                                .unwrap()
                                .into(),
                        ),
                    ),
                    5 => ("iftype", Json::Int(a.get_u32().into())),
                    6 => (
                        "mac",
                        Json::Str(format_macaddr(&a.data.try_into().unwrap())),
                    ),
                    333 => ("vif_radio_mask", Json::Int(a.get_u32().into())),
                    _ => panic!(),
                };
                r.push((key.into(), value));
            }
            created.push(Json::Object(r));
            for mut argv in entry.commands() {
                assert_eq!(argv[0], "/usr/sbin/iw");
                argv[0] = "iw".into();
                commands.push(argv);
            }
            let attrs = entry.mesh().unwrap();
            if !attrs.as_bytes().is_empty() {
                let mut fields = vec![];
                let mut envelope = Msg::new(1, 29, 0);
                envelope.put_nested(35, attrs.as_bytes()).unwrap();
                for a in envelope.attrs().next().unwrap().nested() {
                    let (key, n) = match (a.nla_type(), a.data.len()) {
                        (1, 2) => ("retry_timeout", i64::from(a.get_u16())),
                        (19, 1) => ("forwarding", i64::from(a.get_u8())),
                        (20, 4) => ("rssi_threshold", i64::from(a.get_u32() as i32)),
                        (28, 4) => ("plink_timeout", i64::from(a.get_u32())),
                        _ => panic!(),
                    };
                    fields.push((key.into(), Json::Int(n)));
                }
                fields.sort_by(|(a, _): &(String, Json), (b, _)| a.cmp(b));
                mesh.push((entry.name.clone(), fields));
            }
        }
        let expected = row.get("expected").unwrap();
        let list = |key| expected.get(key).unwrap().as_array().unwrap();
        let strings = |items: &[Json]| {
            items
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(String::from)
                        .unwrap_or_else(|| v.to_compact())
                })
                .collect::<Vec<_>>()
        };
        let mut reference = vec![];
        for item in list("mesh") {
            let mut opts = members(item.get("mesh_params")).to_vec();
            opts.sort_by(|(a, _), (b, _)| a.cmp(b));
            reference.push((str_field(item, "dev").to_owned(), opts));
        }
        assert_eq!(mesh, reference, "{name}");
        assert_eq!(created, list("created"), "{name}");
        assert_eq!(
            commands,
            list("commands")
                .iter()
                .map(|v| strings(v.as_array().unwrap()))
                .collect::<Vec<_>>(),
            "{name}"
        );
        assert_eq!(
            d.remove.iter().map(|l| l.name.clone()).collect::<Vec<_>>(),
            strings(list("removed")),
            "{name}"
        );
        assert_eq!(
            Json::Object(entries.iter().map(Entry::pair).collect()),
            *expected.get("state").unwrap(),
            "{name}"
        );
    }
}

#[test]
fn reset_after_interruption_only_retires_authorized_direct_devices() {
    for active in [true, false] {
        for kind in [1, 2, 3, 6, 7] {
            for old in [true, false] {
                for journal in [true, false] {
                    let snapshot = |present| {
                        if present {
                            Json::Object(vec![("direct".into(), Json::Object(vec![]))])
                        } else {
                            Json::Null
                        }
                    };
                    let link = Link {
                        name: "direct".into(),
                        index: 5,
                        kind,
                        down: !active,
                        mac: None,
                    };
                    let links = [link];
                    let direct = matches!(kind, 1 | 6 | 7);
                    let d = diff(
                        &links,
                        &snapshot(old),
                        &snapshot(journal),
                        &Desired::Set(&[]),
                    )
                    .unwrap();
                    assert_eq!(d.remove.len(), usize::from(direct && (old || journal)));
                    let d =
                        diff(&links, &snapshot(old), &snapshot(journal), &Desired::Reset).unwrap();
                    assert_eq!(
                        d.remove.len(),
                        usize::from(!active || direct && (old || journal))
                    );
                    let entry = Entry::new("direct", Mode::Monitor, vec![]).unwrap();
                    let entries = [entry];
                    let action = diff(
                        &links,
                        &snapshot(old),
                        &snapshot(journal),
                        &Desired::Set(&entries),
                    );
                    assert_eq!(action.is_err(), active && !(direct && (old || journal)));
                }
            }
        }
    }
}

#[test]
fn first_link_survives_sibling_and_orphan_is_retried() {
    let link = Link {
        name: "mon0".into(),
        index: 7,
        kind: 6,
        down: false,
        mac: None,
    };
    let entries = ["mon0", "mon1"]
        .map(|s| Entry::new(s, Mode::Monitor, vec![("ssid".into(), Json::Null)]).unwrap());
    let committed = Json::Object(vec![entries[0].pair()]);
    let mut links = [link];
    let d = diff(&links, &committed, &Json::Null, &Desired::Set(&entries)).unwrap();
    assert!(d.remove.is_empty());
    assert_eq!(d.create.len(), 1);
    assert_eq!(d.create[0].name, "mon1");
    let d = diff(&links, &committed, &committed, &Desired::Set(&entries)).unwrap();
    assert_eq!(d.remove.len(), 1);
    assert_eq!(d.create.len(), 2);
    links[0].down = true;
    let d = diff(&links, &committed, &Json::Null, &Desired::Set(&entries)).unwrap();
    assert_eq!(d.remove.len(), 1);
    assert_eq!(d.create.len(), 2);
}
