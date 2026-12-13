//! These fixtures describe invented radios, never the build host's hardware.
use super::model::{members, Setup, Target};
use super::phy::{Identity, Wiphy};
use super::runtime::{self, Effects};
use super::schema::{self, Schemas};
use super::*;
use owrt_ubus::json;
use std::collections::BTreeMap;
use std::path::PathBuf;

fn identity() -> Identity {
    let mac = String::from("02:1a:2b:3c:4d:50");
    Identity {
        index: 0,
        name: "phy0".into(),
        path: "/sys/devices/platform/wifi".into(),
        mac: mac.clone(),
        mask: "ff:ff:ff:ff:ff:ff".into(),
        addresses: vec![mac],
    }
}

fn parse_wire(v: &Json) -> Wiphy {
    let mut phy = Wiphy::default();
    for raw in v.as_array().unwrap() {
        let bytes = raw
            .as_str()
            .unwrap()
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect::<Vec<_>>();
        phy.update(&bytes);
    }
    phy
}

fn discovery(row: &Json) {
    use owrt_uci::{context::Context, file};
    use std::fmt::Write as _;
    use std::fs;
    let name = get(row, "name");
    let mut board = row.get("board").unwrap().clone();
    let ids = [identity()];
    let phys = BTreeMap::from([(0, parse_wire(row.get("wire").unwrap()))]);
    detect::refresh(&mut board, &ids, &phys).unwrap();
    assert_eq!(&board, row.get("result").unwrap(), "board {name}");
    let once = board.clone();
    detect::refresh(&mut board, &ids, &phys).unwrap();
    assert_eq!(board, once);

    let path = std::env::temp_dir().join(format!("wifi-detect-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let mut config = String::new();
    for (section, v) in members(row.get("existing")) {
        writeln!(&mut config, "config {} {section}", get(v, ".type")).unwrap();
        for (k, v) in members(Some(v)) {
            if k != ".type" {
                writeln!(&mut config, "option {k} '{}'", v.as_str().unwrap()).unwrap();
            }
        }
    }
    fs::write(path.join("wireless"), config).unwrap();
    let open = || {
        let mut ctx = Context::new();
        ctx.confdir = path.to_str().unwrap().into();
        ctx.conf2dir = None;
        ctx.savedir = path.join("saved").to_str().unwrap().into();
        ctx.delta_path = vec![ctx.savedir.clone()];
        let index = file::load(&mut ctx, "wireless").unwrap();
        (ctx, index)
    };
    let (mut ctx, idx) = open();
    let edits = detect::defaults(&board, &ids, &ctx.root[idx]).unwrap();
    let mut emitted = Vec::new();
    let mut record = |key: String, value: &str| {
        emitted.push(Json::Array(vec![Json::Str(key), Json::Str(value.into())]))
    };
    for edit in &edits {
        let key = format!("wireless.{}", edit.name);
        record(key.clone(), edit.kind);
        for (k, v) in &edit.options {
            record(format!("{key}.{k}"), v);
        }
    }
    assert_eq!(
        emitted,
        row.get("edits").unwrap().as_array().unwrap(),
        "edits {name}"
    );
    detect::apply(&mut ctx, idx, edits).unwrap();
    let (ctx, idx) = open();
    let again = detect::defaults(&board, &ids, &ctx.root[idx]).unwrap();
    let _ = fs::remove_dir_all(&path);
    assert!(again.is_empty(), "not idempotent: {name}");
}

#[derive(Default)]
struct Trace {
    files: BTreeMap<String, String>,
    wdev: Vec<(String, Json)>,
    calls: Vec<(String, Json)>,
    stop_at: Option<usize>,
    actions: usize,
}
impl Trace {
    fn step(&mut self) -> Result<()> {
        self.actions += 1;
        if self.stop_at == Some(self.actions) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(())
    }
}
impl Effects for Trace {
    fn present(&self, _: &str) -> bool {
        true
    }
    fn publish(&mut self, path: &str, data: &str, _: bool) -> Result<()> {
        self.step()?;
        self.files.insert(path.into(), data.into());
        Ok(())
    }
    fn wdev(&mut self, t: &Target, c: Json) -> Result<()> {
        self.step()?;
        self.wdev.push((t.name(':'), c));
        Ok(())
    }
    fn call(&mut self, s: &str, f: Vec<(String, Json)>, _: bool) -> Result<i64> {
        self.step()?;
        self.calls.push((s.into(), Json::Object(f)));
        Ok(if s == "hostapd" { 111 } else { 222 })
    }
    fn exe(&self, _: &str) -> Result<String> {
        Ok("/usr/sbin/wpad".into())
    }
}

fn get<'a>(v: &'a Json, key: &str) -> &'a str {
    v.get(key).unwrap().as_str().unwrap()
}

fn check(row: &Json, s: &Schemas, phy: &Wiphy) -> Result<bool> {
    let name = get(row, "name");
    let input = row.get("input").unwrap();
    let setup = Setup::prepare(
        input,
        Some(get(row, "country").into()),
        &identity(),
        "phy0",
        s,
    )?;
    let plan = setup.render(phy, row.get("mesh") == Some(&Json::Bool(true)), true)?;
    let mut trace = Trace::default();
    let dev = &setup.device;
    if dev.reset_needed(input.get("data").unwrap()) {
        runtime::reset(&mut trace, &dev.target)?;
    }
    let ifnames = plan.ifnames.clone();
    let procs = runtime::apply(&mut trace, dev, plan)?;
    let expected = row.get("expected").unwrap();
    let mut ok = true;
    for (path, value) in members(expected.get("files")) {
        let Some(actual) = trace.files.remove(path) else {
            eprintln!("{name} missing {path}");
            ok = false;
            continue;
        };
        let value = value.as_str().unwrap();
        if actual != value {
            let i = actual
                .bytes()
                .zip(value.bytes())
                .position(|(a, b)| a != b)
                .unwrap_or(actual.len().min(value.len()));
            let snippet = |s: &str| {
                String::from_utf8_lossy(&s.as_bytes()[i..s.len().min(i + 75)]).into_owned()
            };
            eprintln!(
                "{name} {path}@{i} R:{:?} U:{:?}",
                snippet(&actual),
                snippet(value)
            );
            ok = false;
        }
    }
    if !trace.files.is_empty() {
        eprintln!("{name} extra files {:?}", trace.files.keys());
        ok = false;
    }
    let mut calls = vec![];
    let mut vifs = vec![];
    let mut pids = vec![];
    let mut data = None;
    for event in expected.get("calls").unwrap().as_array().unwrap() {
        let call = event.as_array().unwrap();
        let service = call[0].as_str().unwrap();
        let v = &call[2];
        if service != "network.wireless" {
            assert_eq!(call[1].as_str(), Some("config_set"));
            calls.push((service.into(), v.clone()));
        } else if call[1].as_str() == Some("notify") {
            let fields = v.get("data").unwrap();
            match v.get("command") {
                Some(Json::Int(1)) => {
                    if let Some(key) = v.get("interface") {
                        let mut section = get(
                            input
                                .get("interfaces")
                                .unwrap()
                                .get(key.as_str().unwrap())
                                .unwrap(),
                            "name",
                        )
                        .to_owned();
                        if let Some(vlan) = v.get("vlan") {
                            let entry = input
                                .get("interfaces")
                                .unwrap()
                                .get(key.as_str().unwrap())
                                .unwrap()
                                .get("vlans")
                                .unwrap()
                                .get(vlan.as_str().unwrap())
                                .unwrap();
                            section.push('/');
                            section.push_str(get(entry, "name"));
                        }
                        vifs.push((section, get(fields, "ifname").to_owned()));
                    } else {
                        data = Some(fields);
                    }
                }
                Some(Json::Int(2)) => {
                    let Some(Json::Int(pid)) = fields.get("pid") else {
                        panic!()
                    };
                    pids.push((*pid, get(fields, "exe").to_owned()));
                }
                Some(Json::Int(0)) => {}
                _ => panic!("unexpected notification in {name}"),
            }
        }
    }
    let wdev = expected
        .get("commands")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| {
            let cmd = c.as_str()?;
            let (prefix, args) = cmd.split_once(" set_config ")?;
            let target = prefix.split_whitespace().last()?;
            Some((
                target.to_owned(),
                json::parse(args.trim_matches('\'')).unwrap(),
            ))
        })
        .collect::<Vec<_>>();
    macro_rules! compare {
        ($rust:expr,$release:expr) => {
            if $rust != $release {
                eprintln!(
                    "{} {} R:{:?} U:{:?}",
                    name,
                    stringify!($rust),
                    $rust,
                    $release
                );
                ok = false;
            }
        };
    }
    compare!(trace.calls, calls);
    compare!(trace.wdev, wdev);
    compare!(ifnames, vifs);
    compare!(procs, pids);
    compare!(Json::Object(dev.record()), data.unwrap().clone());
    Ok(ok)
}

#[test]
#[ignore = "run tools/wireless/check.py with the hash-pinned release"]
fn oracle() {
    let path = PathBuf::from(std::env::var_os("OWRT_WIFI_CASES").unwrap());
    let root = PathBuf::from(std::env::var_os("OWRT_WIFI_ROOT").unwrap());
    let load =
        |name: &str| json::parse(&std::fs::read_to_string(path.join(name)).unwrap()).unwrap();
    let s = Schemas::open(&root).unwrap();
    let oracle = wireless::handler_from(Path::new(schema::MAC80211), &load("dump.json")).unwrap();
    let h = s.handler();
    let mut failures = 0;
    for (kind, _) in wireless::KINDS {
        if h.attrs_of(kind) != oracle.attrs_of(kind) {
            eprintln!("mismatch in schema projection {kind}");
            failures += 1;
        }
    }
    if h.validate != oracle.validate {
        eprintln!("mismatch in schema validator order");
        failures += 1;
    }
    let phy = parse_wire(&load("wire.json"));
    for row in load("detect.json").as_array().unwrap() {
        discovery(row);
    }
    let records = load("fixtures.json");
    let cases = records.as_array().unwrap();
    assert!(!cases.is_empty());
    for row in cases {
        match check(row, &s, &phy) {
            Ok(true) => {}
            Ok(false) => failures += 1,
            Err(e) => {
                eprintln!("{}: {e}", get(row, "name"));
                failures += 1;
            }
        }
    }
    eprintln!(
        "{} setups, 4 schema projections, {failures} failures",
        cases.len()
    );
    assert_eq!(failures, 0);
}
