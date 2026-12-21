//! These fixtures describe invented radios, never the build host's hardware.
use super::model::{members, Setup, Target};
use super::phy::{Identity, Wiphy};
use super::runtime::{self, Effects};
use super::schema::{self, Schemas};
use super::*;
use owrt_ubus::json;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub(super) fn identity() -> Identity {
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
    fn wdev(&mut self, t: &Target, c: wdev::Desired<'_>) -> Result<()> {
        if matches!(c, wdev::Desired::Reset) {
            self.step()?;
            self.wdev.push((t.name(':'), Json::Object(Vec::new())));
        }
        for item in c.entries() {
            self.step()?;
            self.wdev
                .push((t.name(':'), Json::Object(vec![item.pair()])));
        }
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

/// Independent translation of captured iw arguments to iw-6.17/phy.c
/// attribute widths and values. No WIPHY_SET is ever sent during testing.
fn iw(row: &Json) -> Vec<Vec<(u16, Vec<u8>)>> {
    let word = |n: u32| n.to_ne_bytes().to_vec();
    let number = |n: &str| n.parse::<u32>().unwrap();
    row.get("commands")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| {
            let args = v.as_str()?.strip_prefix("iw phy phy0 set ")?;
            Some(
                match args.split_whitespace().collect::<Vec<_>>().as_slice() {
                    ["antenna", tx, rx] => vec![(105, word(number(tx))), (106, word(number(rx)))],
                    ["distance", d] => vec![(89, vec![number(d).div_ceil(450) as u8])],
                    ["txpower", "auto"] => vec![(97, word(0))],
                    ["txpower", "fixed", n] => vec![(97, word(2)), (98, word(number(n)))],
                    ["frag", n] => vec![(63, word(number(n)))],
                    ["rts", n] => vec![(64, word(number(n)))],
                    _ => panic!("unknown setting {args}"),
                },
            )
        })
        .collect()
}

/// Test-only decoder of the oracle's scripted inputs. The daemon projects
/// UCI directly into Generation and never runs this decoder.
fn generation(input: &Json) -> wireless::Generation {
    use wireless::{Binding, Generation, HandlerSection, HandlerVif, Parameters, Projected};
    fn options(j: &Json) -> Parameters {
        Parameters(
            members(j.get("config"))
                .iter()
                .filter(|(k, _)| k != "radios")
                .map(|(key, value)| {
                    let item = match value {
                        Json::Str(v) => Projected::Str(v.clone()),
                        Json::Bool(v) => Projected::Bool(*v),
                        Json::Int(v) => Projected::Int(*v),
                        Json::Float(v) => Projected::Float(*v),
                        Json::Null => Projected::Undefined,
                        Json::Array(v) => Projected::Array(
                            v.iter()
                                .map(|n| {
                                    n.as_str()
                                        .map(String::from)
                                        .unwrap_or_else(|| n.to_compact())
                                })
                                .collect(),
                        ),
                        _ => panic!(),
                    };
                    (key.clone(), item)
                })
                .collect(),
        )
    }
    fn section(j: &Json) -> HandlerSection {
        let binding = if let Some(Json::Str(name)) = j.get("bridge") {
            assert_eq!(name, get(j, "bridge-ifname"));
            Binding::Bridge {
                device: name.clone(),
                multicast: None,
            }
        } else {
            Binding::Standalone
        };
        HandlerSection {
            name: get(j, "name").into(),
            opts: options(j),
            binding,
        }
    }
    Generation {
        device: options(input),
        interfaces: members(input.get("interfaces"))
            .iter()
            .map(|(_, v)| HandlerVif {
                section: section(v),
                radios: vec![0],
                vlans: members(v.get("vlans"))
                    .iter()
                    .map(|(_, p)| section(p))
                    .collect(),
                stations: members(v.get("stas"))
                    .iter()
                    .map(|(_, p)| section(p))
                    .collect(),
            })
            .collect(),
    }
}

fn teardown(row: &Json) {
    let target = Target::from_record(row.get("data").unwrap());
    let expected = row.get("result").unwrap();
    let mut trace = Trace::default();
    let mut commands = vec![];
    if let Ok(ref t) = target {
        runtime::reset(&mut trace, t).unwrap();
    }
    let no_token = target.is_err() && get(row, "radio") != "#mlo";
    // The pinned program exits 1 on missing data, but its caller always
    // completes the teardown. Neither side performs remote effects then.
    assert_eq!(row.get("code"), Some(&Json::Int(i64::from(no_token))));
    for (device, opts) in trace.wdev {
        commands.push(Json::Str(format!(
            "ucode /usr/share/hostap/wdev.uc {device} set_config '{}'",
            opts.to_compact()
        )));
    }
    let calls = trace
        .calls
        .into_iter()
        .map(|(name, data)| {
            Json::Array(vec![Json::Str(name), Json::Str("config_set".into()), data])
        })
        .collect();
    assert_eq!(expected.get("calls"), Some(&Json::Array(calls)));
    assert_eq!(expected.get("commands"), Some(&Json::Array(commands)));
}

fn check(
    row: &Json,
    config: wireless::Generation,
    s: &Schemas,
    phy: &Wiphy,
    injected: &mut usize,
    rejected: &mut usize,
) -> Result<bool> {
    let name = get(row, "name");
    let input = row.get("input").unwrap();
    let setup = Setup::prepare(
        &config,
        schema::Fields::from_parameters(&config.device),
        status_country(std::iter::once(get(row, "country"))),
        &identity(),
        "phy0",
        s,
    )?;
    let render = setup.render(phy, row.get("mesh") == Some(&Json::Bool(true)), true);
    // Keep these as *counted* intentional differences: there is no
    // authenticated configuration at the original direct-join boundary.
    if matches!(
        name,
        "adhoc-secured" | "mesh-secured" | "sta-compat" | "sta-mixed-eap"
    ) {
        let expected = row.get("expected").unwrap();
        let protected_setup = setup
            .interfaces
            .iter()
            .all(|v| !matches!(v.fields.string("encryption"), "" | "none"));
        assert!(protected_setup);
        if name.starts_with("sta-") {
            assert!(members(expected.get("files"))
                .iter()
                .any(|(path, value)| path.contains("supplicant")
                    && value.as_str().unwrap().contains("key_mgmt=NONE")));
        } else {
            assert!(expected
                .get("commands")
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Json::as_str)
                .any(|c| c.contains(" set_config ") && c.contains("ssid") && !c.contains("keys")));
        }
        assert!(matches!(render,Err(e) if e.kind()==io::ErrorKind::InvalidData));
        *rejected += 1;
        return Ok(true);
    }
    let plan = render?;
    let mut trace = Trace::default();
    let dev = &setup.device;
    if dev.reset_needed(input.get("data").unwrap()) {
        runtime::reset(&mut trace, &dev.target)?;
    }
    let ifnames = plan.ifnames.clone();
    let procs = runtime::apply(&mut trace, dev, plan)?;
    // Interrupt every externally visible apply step. No interrupted
    // transaction may publish Ready, and an independent replay against
    // its retained file state must converge to the original generation.
    let replay = |adapter: &mut Trace| -> Result<_> {
        if dev.reset_needed(input.get("data").unwrap()) {
            runtime::reset(adapter, &dev.target)?;
        }
        let plan = setup.render(phy, row.get("mesh") == Some(&Json::Bool(true)), true)?;
        runtime::apply(adapter, dev, plan)
    };
    for n in 1..=trace.actions {
        let mut interrupted = Trace {
            stop_at: Some(n),
            ..Default::default()
        };
        assert_eq!(
            replay(&mut interrupted).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        interrupted.stop_at = None;
        interrupted.wdev.clear();
        interrupted.calls.clear();
        assert_eq!(replay(&mut interrupted)?, procs);
        assert_eq!(interrupted.files, trace.files);
        assert_eq!(interrupted.wdev, trace.wdev);
        assert_eq!(interrupted.calls, trace.calls);
        *injected += 1;
    }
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
    let mut up = 0;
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
                Some(Json::Int(0)) => up += 1,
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
    let tuning = phy::settings(Some((dev.tx, dev.rx)), &dev.fields, dev.release7)
        .map(|op| {
            let mut msg = owrt_platform::genl::Msg::new(1, 2, 0);
            op.encode(&mut msg);
            msg.attrs()
                .map(|a| (a.nla_type(), a.data.to_vec()))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    compare!(tuning, iw(expected));
    compare!(1, up);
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
    cli::oracle(&load("cli.json"));
    selectors(&load("identity.json"));
    wdev::tests::replay(&load("wdev.json"));
    failures += s.replay(&load("validation.json"));
    let phy = parse_wire(&load("wire.json"));
    assert!(phy.softmac);
    assert_eq!(
        status_country(["FR", "DE", ""].into_iter()).as_deref(),
        Some("DE")
    );
    for row in load("detect.json").as_array().unwrap() {
        discovery(row);
    }
    for row in load("teardown.json").as_array().unwrap() {
        teardown(row);
    }
    let mut suites = vec![
        ("fixtures.json", "setups", 128, 4),
        ("controls.json", "capability overrides", 64, 0),
    ];
    let sweep = std::env::var_os("OWRT_WIFI_SWEEP").is_some();
    if sweep {
        suites.push(("sweep.cases", "single-option and HE renders", 462, 0));
    }
    for (file, label, expected, departures) in suites {
        let records = load(file);
        let cases = records.as_array().unwrap();
        assert_eq!(cases.len(), expected);
        let (mut injected, mut rejected) = (0, 0);
        for row in cases {
            match check(
                row,
                generation(row.get("input").unwrap()),
                &s,
                &phy,
                &mut injected,
                &mut rejected,
            ) {
                Ok(true) => {}
                Ok(false) => failures += 1,
                Err(e) => {
                    eprintln!("{}: {e}", get(row, "name"));
                    failures += 1;
                }
            }
        }
        eprintln!(
            "{} {label} (including {rejected} fail-closed), {injected} interruptions, {failures} failures",
            cases.len()
        );
        assert_eq!(rejected, departures);
    }
    assert_eq!(failures, 0);

    if std::env::var_os("OWRT_WIFI_PROJECTED").is_some() {
        Schemas::profile_drift(&root);
        projected(&load("uci.cases"), &s, &phy, 128, 4, 0);
        if sweep {
            projected(&load("sweep.uci"), &s, &phy, 466, 0, 4);
        }
    }
}

/// Second path: the committed cases originate in the pinned pre-rewrite
/// UCI reader, not the test-only JSON decoder. Only the bridge resolution
/// (which depends on live devices) comes from an explicit topology fixture.
fn projected(
    records: &Json,
    schemas: &Schemas,
    phy: &Wiphy,
    cases: usize,
    departures: usize,
    invalid_uci: usize,
) {
    use std::fs;
    let dir = std::env::temp_dir().join(format!("wifi-config-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let handlers = [schemas.handler()];
    let rows = records.as_array().unwrap();
    assert_eq!(rows.len(), cases);
    let (mut injected, mut rejected, mut failed, mut invalid) = (0, 0, 0, 0);
    for row in rows {
        fs::write(dir.join("wireless"), get(row, "text")).unwrap();
        let radio = wireless::load_config(dir.to_str().unwrap(), &handlers);
        if get(row, "document") == "null" {
            assert!(radio.is_empty(), "{}", get(row, "name"));
            invalid += 1;
            continue;
        }
        assert_eq!(radio.len(), 1);
        let mut generation = wireless::Generation::project(&radio[0], &handlers, &[]);
        let input = row.get("input").unwrap();
        let name = get(row, "name");
        assert_eq!(
            generation.external_json("{}"),
            get(row, "document"),
            "{name}"
        );
        let interfaces = members(input.get("interfaces"));
        assert_eq!(generation.interfaces.len(), interfaces.len());
        for (vif, (_, data)) in generation.interfaces.iter_mut().zip(interfaces) {
            assert_eq!(vif.section.name, get(data, "name"));
            if let Some(Json::Str(device)) = data.get("bridge") {
                vif.section.binding = wireless::Binding::Bridge {
                    device: device.clone(),
                    multicast: None,
                };
            }
        }
        let document =
            generation.external_json(&wireless::handler_value_json(input.get("data").unwrap()));
        assert_eq!(json::parse(&document).unwrap(), *input, "{name}");
        match check(row, generation, schemas, phy, &mut injected, &mut rejected) {
            Ok(true) => {}
            Ok(false) => failed += 1,
            Err(error) => {
                eprintln!("UCI {name}: {error}");
                failed += 1;
            }
        }
    }
    fs::remove_dir_all(dir).unwrap();
    eprintln!("{} UCI replays ({invalid} invalid names, {rejected} fail-closed), {injected} interruptions, {failed} failures", rows.len());
    assert_eq!(invalid, invalid_uci);
    assert_eq!(rejected, departures);
    assert_eq!(failed, 0);
}

#[test]
fn atomic_files_are_private_replayable_and_do_not_consume_stale_staging() {
    use std::{
        fs,
        os::unix::fs::{symlink, MetadataExt},
    };
    let dir = std::env::temp_dir().join(format!("wifi-private-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("config");
    let prev = dir.join("config.prev");
    let abandoned = dir.join(format!("config.owrt-{}-0", std::process::id()));
    fs::write(&abandoned, "interrupted").unwrap();
    runtime::replace(&path, b"first", true, 0o600, None).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    assert!(!prev.exists());
    runtime::replace(&path, b"new", true, 0o600, None).unwrap();
    assert_eq!(fs::read(&prev).unwrap(), b"first");
    runtime::replace(&path, b"new", true, 0o600, None).unwrap();
    let inode = fs::metadata(&path).unwrap().ino();
    runtime::replace(&path, b"new", true, 0o600, None).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
    assert_eq!(fs::read(&prev).unwrap(), b"new");
    assert_eq!(fs::read(&abandoned).unwrap(), b"interrupted");
    // Unreadable to the daemon's group: identical bytes must not keep it.
    let group = fs::metadata(&dir).unwrap().gid();
    runtime::replace(&path, b"new", true, 0o640, Some(group)).unwrap();
    let meta = fs::metadata(&path).unwrap();
    assert_eq!((meta.mode() & 0o777, meta.gid()), (0o640, group));
    let link = dir.join("not-generated");
    symlink(&path, &link).unwrap();
    assert!(runtime::replace(&link, b"skip", false, 0o600, None).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"new");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn daemon_group_comes_from_the_system_database() {
    let groups = "root:x:0:\nnetworks:x:7:\nnetwork:x:101:network\nbad:x:\n";
    assert_eq!(runtime::gid(groups, "network"), Some(101));
    assert_eq!(runtime::gid(groups, "bad"), None);
    assert_eq!(runtime::gid(groups, "absent"), None);
}

#[test]
fn split_dumps_and_mac_indices_keep_identity_in_bounds() {
    let source = identity();
    let addresses: std::collections::BTreeSet<_> = (0..64)
        .map(|index| source.mac("", -1, index, 1, false).unwrap())
        .collect();
    assert_eq!(addresses.len(), 64);
    assert!(source.mac("", -1, 64, 1, false).is_err());
    for idx in 0..=255 {
        let addr = source.mac("", -1, idx, 1, true).unwrap();
        assert_eq!(
            crate::config::parse_macaddr(&addr).unwrap()[5],
            0x50 ^ idx as u8
        );
    }
    let mut state = 0x0038_0291u32;
    let mut bytes = [0u8; 256];
    for i in 0..4096 {
        for v in &mut bytes {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *v = (state >> 24) as u8;
        }
        let input = &bytes[..i % 257];
        let mut phy = Wiphy::default();
        phy.update(input);
        assert!(phy.radios.len() <= input.len() / 4);
        assert!(phy.bands.len() <= 4);
    }
}

#[test]
fn qualification_never_claims_an_extension_and_empty_teardown_needs_no_io() {
    use std::time::{Duration, Instant};
    let mut c = Control::default();
    let dir = Path::new("/no-such-wireless-folder");
    assert!(c.discover(dir).is_empty());
    assert!(!c.selected(Path::new(schema::MAC80211), "mac80211"));
    c.enabled = true;
    assert!(!c.selected(&dir.join("mac80211.sh"), "mac80211"));
    assert!(!c.selected(Path::new(schema::MAC80211), "vendor"));
    assert!(runtime::remaining(Instant::now()).is_err());
    let job = Job::spawn(Request::Teardown { data: Json::Null }).unwrap();
    assert!(matches!(
        job.events.recv_timeout(Duration::from_secs(5)),
        Ok(Event::Stopped)
    ));
    for name in ["", "..", "not/phy", "-", "phy0\n", "phy 0"] {
        assert!(Target::new(name, 0).is_err());
    }
    for radio in [-2, 32] {
        assert!(Target::new("phy0", radio).is_err());
    }
}

#[test]
fn only_live_setup_can_commit_callbacks_and_claim_the_radio() {
    use crate::{wireless::WState, WRadio};
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    for state in [WState::Setup, WState::Teardown, WState::Down] {
        for auto in [true, false] {
            for expired in [true, false] {
                for failure in [true, false] {
                    let name = "radioTest".to_owned();
                    let mut radio = WRadio {
                        name: name.clone(),
                        state,
                        autostart: auto,
                        retry: 3,
                        retry_setup_failed: false,
                        ifnames: vec![],
                        handler_config: Default::default(),
                        native_generation: true,
                        removed_config: None,
                        links: vec![],
                        device_data: vec![],
                        procs: vec![],
                        config_change: failure,
                        disabled_vifs: vec![],
                        bridges: vec![],
                    };
                    let (tx, rx) = mpsc::sync_channel(1);
                    let (wake, mut writer) = UnixStream::pair().unwrap();
                    wake.set_nonblocking(true).unwrap();
                    let mut owner = Control {
                        job: Some(Job {
                            wake,
                            events: rx,
                            expired: false,
                        }),
                        ..Default::default()
                    };
                    let mut send = |owner: &mut Control, event| {
                        tx.try_send(event).unwrap();
                        writer.write_all(&[1]).unwrap();
                        owner.event()
                    };
                    if expired {
                        assert!(owner.expire() && owner.active());
                        let (reply, result) = mpsc::sync_channel(1);
                        assert!(send(&mut owner, Event::Helper(vec![], reply)).is_none());
                        assert!(!result.try_recv().unwrap());
                    }
                    let stamp = vec![("phy".into(), Json::Str("phy0".into()))];
                    assert!(
                        matches!(send(&mut owner,Event::Data(stamp.clone())),Some(Event::Data(v)) if v==stamp)
                    );
                    let terminal = if failure {
                        Event::Failed(true)
                    } else {
                        Event::Ready {
                            ifnames: vec![("s".into(), "ap".into())],
                            procs: vec![(111, "wpad".into())],
                        }
                    };
                    let committed = match send(&mut owner, terminal).unwrap() {
                        Event::Ready { ifnames, procs } => radio.native_ready(ifnames, procs),
                        Event::Failed(permanent) => {
                            if permanent {
                                radio.native_rejected();
                            }
                            false
                        }
                        _ => panic!("unexpected terminal event"),
                    };
                    let valid = !expired && auto && !failure && state == WState::Setup;
                    assert_eq!(committed, valid);
                    assert_eq!(radio.state == WState::Up, valid);
                    assert_eq!(radio.ifnames.len(), usize::from(valid));
                    assert_eq!(radio.procs.len(), usize::from(valid));
                    assert_eq!(radio.retry, 3);
                }
            }
        }
    }
}

fn selectors(row: &Json) {
    let list = |key| row.get(key).unwrap().as_array().unwrap();
    let number = |j: &Json, key| match j.get(key) {
        Some(Json::Int(n)) => *n,
        _ => panic!("missing integer {key}"),
    };
    let expected = row.get("expected").unwrap();
    let phys = row.get("phys").unwrap();
    let mut ids = members(Some(phys))
        .iter()
        .map(|(name, spec)| Identity {
            name: name.clone(),
            path: get(spec, "path").into(),
            index: number(spec, "index") as u32,
            ..identity()
        })
        .collect::<Vec<_>>();
    ids.sort_by_key(|item| item.index);
    let lookups = expected.get("lookups").unwrap().as_array().unwrap();
    assert_eq!(list("lookups").len(), lookups.len());
    for (test, outcome) in list("lookups").iter().zip(lookups) {
        let cfg = schema::Fields::parse(test.get("cfg").unwrap()).unwrap();
        let resolved = phy::resolve_by(&ids, test.get("board").unwrap(), &cfg, |id| {
            phys.get(&id.name)?
                .get("selector")?
                .as_str()
                .map(String::from)
        });
        let name = resolved.as_ref().ok().map(|(_, name)| name.as_str());
        assert_eq!(
            name,
            outcome.get("selected").and_then(Json::as_str),
            "{test:?}"
        );
        assert_eq!(name, outcome.get("cli").and_then(Json::as_str), "{test:?}");
        let mut writes = vec![];
        if let Ok((id, selected)) = resolved {
            if selected != id.name {
                writes.push(Json::Object(vec![
                    ("wiphy".into(), Json::Int(id.index.into())),
                    ("wiphy_name".into(), Json::Str(selected)),
                ]));
            }
        }
        assert_eq!(Some(&Json::Array(writes)), outcome.get("writes"));
    }
    let results = expected.get("addresses").unwrap().as_array().unwrap();
    assert_eq!(results.len(), list("macs").len());
    for (spec, outcomes) in list("macs").iter().zip(results) {
        let id = Identity {
            mac: get(spec, "mac").into(),
            mask: get(spec, "mask").into(),
            addresses: spec
                .get("addresses")
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().into())
                .collect(),
            ..identity()
        };
        let radio = number(spec, "radio") as i32;
        let values = outcomes.as_array().unwrap();
        assert_eq!(values.len(), list("options").len());
        for (args, value) in list("options").iter().zip(values) {
            let actual = id.mac(
                get(args, "macaddr_base"),
                radio,
                number(args, "id") as u32,
                number(args, "num_global") as u32,
                number(args, "mbssid") != 0,
            );
            assert_eq!(actual.as_deref().ok(), value.as_str(), "{spec:?} {args:?}");
        }
    }
}

/// Called with the existing isolated ubusd peer and stub radio. Exercise
/// completion through Netifd (including helper reaping and deadline expiry),
/// not only through the lower-level transition checks above. There is no
/// PHY in the synthetic cleanup record, so teardown has no device effects.
pub(crate) fn exercise_owner(n: &mut Netifd) {
    use crate::wireless::WState;
    use owrt_ubus::{blob, status};
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    let mut notify = blob::BlobBuf::new();
    notify.msg_string("device", "radio0");
    notify.msg_u32("command", wireless::NOTIFY_UP as u32);
    let fields = blob::fields(notify.payload()).collect::<Vec<_>>();
    for expire in [false, true] {
        assert!(n.wcur.is_none() && n.wqueue.is_empty());
        let r = n.wradio("radio0").unwrap();
        assert_eq!(r.state, WState::Down);
        r.state = WState::Setup;
        r.retry = 0;
        r.retry_setup_failed = false;
        r.autostart = true;
        r.native_generation = false;
        n.wcur = Some(("radio0".into(), "setup"));
        let (tx, events) = mpsc::sync_channel(1);
        let (wake, mut writer) = UnixStream::pair().unwrap();
        wake.set_nonblocking(true).unwrap();
        n.native.job = Some(Job {
            wake,
            events,
            expired: false,
        });
        assert!(n.native.fd() >= 0);
        let mut deliver = |n: &mut Netifd, event: Event| {
            tx.try_send(event).unwrap();
            writer.write_all(&[1]).unwrap();
            n.native_poll();
        };
        let until = Instant::now() + Duration::from_secs(10);
        let (reply, result) = mpsc::sync_channel(1);
        deliver(n, Event::Helper(vec!["/bin/true".into()], reply));
        while n.native.helper.is_some() {
            assert!(Instant::now() < until);
            n.poll_child_output();
            n.wireless_reap();
            std::thread::yield_now();
        }
        assert!(result.try_recv().unwrap());
        assert_eq!(n.wireless_notify(&fields), status::INVALID_ARGUMENT);
        assert_eq!(n.wradios[0].state, WState::Setup);
        if expire {
            n.wdeadline = Some(0);
            n.pump_wireless_deadline();
            assert!(n.native.active() && n.wdeadline.is_none());
        }
        deliver(n, Event::Data(vec![("probe".into(), Json::Bool(true))]));
        assert!(n.wradios[0].native_generation);
        assert_eq!(n.wradios[0].device_data.len(), 1);
        deliver(
            n,
            Event::Ready {
                ifnames: vec![("test".into(), "stub".into())],
                procs: vec![(1234, "synthetic".into())],
            },
        );
        if !expire {
            assert_eq!(n.wradios[0].state, WState::Up);
            assert_eq!(n.wradios[0].procs.len(), 1);
            assert!(n.wcur.is_none() && n.native.fd() == -1);
            n.wireless_reload(); // an identical generation stays untouched
            assert_eq!(n.wradios[0].state, WState::Up);
            assert!(n.wcur.is_none());
            n.wradios[0].autostart = false;
            n.wireless_teardown("radio0");
        }
        // Even though the only discovered handler is external, ownership
        // stays with the generation that supplied the teardown stamp.
        assert_eq!(n.wradios[0].state, WState::Teardown);
        assert!(n.native.active());
        while n.native.active() {
            assert!(Instant::now() < until);
            n.native_poll();
            std::thread::yield_now();
        }
        let r = &n.wradios[0];
        assert_eq!(r.state, WState::Down);
        assert_eq!(r.retry_setup_failed, expire);
        assert!(r.procs.is_empty() && r.ifnames.is_empty() && r.device_data.is_empty());
        assert!(n.wcur.is_none() && n.wdeadline.is_none());
    }
}

#[test]
fn unsupported_setup_returns_one_external_generation_with_the_previous_token() {
    let source = json::parse(
        r#"{"config":{"type":"mac80211"},"interfaces":{"01":{"name":"x","config":{"mode":"vendor"}}}}"#,
    ).unwrap();
    let config = std::sync::Arc::new(generation(&source));
    let expected = config.external_json(r#"{"previous":"kept"}"#);
    let previous = json::parse(r#"{"previous":"kept"}"#).unwrap();
    let job = Job::spawn(Request::Setup {
        config,
        previous,
        country: None,
    })
    .unwrap();
    assert!(matches!(
        job.events.recv_timeout(std::time::Duration::from_secs(5)),
        Ok(Event::External(document)) if document == expected
    ));
}

#[test]
fn release7_coherent_wifi_profile_and_tuning() {
    // When supplied this is a freshly extracted stock root, with the exact
    // release-handler shebang staged by profile_drift before verification.
    if let Some(root) = std::env::var_os("OWRT_WIFI_25127_ROOT") {
        let root = std::path::Path::new(&root);
        assert!(Schemas::open(root).expect("official .7 files").release7);
        Schemas::profile_drift(root);
    }
    let empty = schema::Fields::parse(&Json::Object(vec![])).unwrap();
    let mut zero = empty.clone();
    zero.int("txpower", 0);
    let list = |f: &schema::Fields, release7| phy::settings(None, f, release7).collect::<Vec<_>>();
    assert!(list(&empty, true)
        .iter()
        .any(|v| matches!(v, phy::Setting::AutoPower)));
    assert!(list(&zero, true)
        .iter()
        .any(|v| matches!(v, phy::Setting::FixedPower(0))));
    assert!(list(&zero, false)
        .iter()
        .any(|v| matches!(v, phy::Setting::AutoPower)));
    assert!(list(&zero, true)
        .iter()
        .all(|v| !matches!(v, phy::Setting::Antenna { .. })));
}
