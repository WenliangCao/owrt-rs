//! The only side-effecting mac80211 adapter. Each dispatch owns a separate
//! ubus and netlink connection, a deadline and a one-element mailbox.
use super::{
    invalid,
    model::{Device, Plan, Setup, Target},
    phy::{self, Identity, Kernel},
    read,
    schema::{Fields, Schemas},
    sta, wdev, Result,
};
use crate::wireless::{self, Generation};
use owrt_ubus::{convert, json::Json, Connection};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::{
    fs::{fchown, MetadataExt, OpenOptionsExt, PermissionsExt},
    net::UnixStream,
};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) enum Request {
    Setup {
        config: Arc<Generation>,
        previous: Json,
        country: Option<String>,
    },
    Teardown {
        data: Json,
    },
}

pub(super) enum Event {
    Helper(Vec<String>, SyncSender<bool>),
    Data(Vec<(String, Json)>),
    External(String),
    Ready {
        ifnames: Vec<(String, String)>,
        procs: Vec<(i64, String)>,
    },
    Stopped,
    Failed(bool),
}

pub(super) struct Job {
    pub wake: UnixStream,
    pub events: Receiver<Event>,
    pub expired: bool,
}

impl Job {
    pub fn spawn(request: Request) -> Result<Self> {
        let (wake, writer) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        let (events, rx) = mpsc::sync_channel(1);
        let mut io = System {
            events,
            writer,
            deadline: Instant::now() + Duration::from_secs(30),
            bus: None,
        };
        std::thread::Builder::new()
            .name("wifi".into())
            .spawn(move || {
                let result = match request {
                    Request::Setup {
                        config,
                        previous,
                        country,
                    } => io.setup(config, previous, country),
                    Request::Teardown { data } => io.teardown(&data).map(|_| Event::Stopped),
                };
                let event = result
                    .unwrap_or_else(|e| Event::Failed(e.kind() == io::ErrorKind::InvalidData));
                let _ = io.report(event);
            })?;
        Ok(Self {
            wake,
            events: rx,
            expired: false,
        })
    }
}

pub(super) fn remaining(until: Instant) -> Result<Duration> {
    let time = until.saturating_duration_since(Instant::now());
    if time.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(time)
}

fn executable(path: &str) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub(super) struct System {
    events: SyncSender<Event>,
    writer: UnixStream,
    pub(super) deadline: Instant,
    bus: Option<Connection>,
}

impl System {
    fn rpc(
        &mut self,
        service: &str,
        method: &str,
        fields: Vec<(String, Json)>,
        wait: bool,
    ) -> Result<owrt_ubus::Reply> {
        if self.bus.is_none() {
            self.bus = Some(Connection::connect_timeout(
                None,
                remaining(self.deadline)?.min(Duration::from_secs(1)),
            )?);
        }
        let bus = self.bus.as_mut().ok_or_else(invalid)?;
        let id = loop {
            match bus.lookup_id_until(service, self.deadline) {
                Ok(id) => break id,
                Err(e)
                    if wait
                        && owrt_ubus::conn::error_status(&e)
                            == Some(owrt_ubus::status::NOT_FOUND) =>
                {
                    std::thread::sleep(remaining(self.deadline)?.min(Duration::from_millis(100)));
                }
                Err(e) => return Err(e),
            }
        };
        let request = convert::object_to_payload(&Json::Object(fields));
        let timeout = remaining(self.deadline)?.as_millis().clamp(1, 30_000) as i32;
        bus.invoke(id, method, &request, timeout)
    }
    pub fn reserved(
        &mut self,
        target: &Target,
        used: &mut std::collections::BTreeSet<[u8; 6]>,
    ) -> Result<()> {
        let reply = match self.rpc("hostapd", "config_get_macaddr_list", target.fields(), false) {
            Ok(reply) => reply,
            Err(e) if owrt_ubus::conn::error_status(&e) == Some(owrt_ubus::status::NOT_FOUND) => {
                return Ok(())
            }
            Err(e) => return Err(e),
        };
        let row = convert::fields_to_json(&reply.fields_view()).map_err(|_| invalid())?;
        let addresses = row
            .get("macaddr")
            .and_then(Json::as_array)
            .ok_or_else(invalid)?;
        for address in addresses.iter().filter_map(Json::as_str) {
            used.insert(crate::config::parse_macaddr(address).ok_or_else(invalid)?);
        }
        Ok(())
    }

    fn report(&mut self, value: Event) -> Result<()> {
        self.events
            .send(value)
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        self.writer.write_all(&[1])
    }
    pub fn helper(&mut self, args: Vec<String>) -> Result<bool> {
        remaining(self.deadline)?;
        let (tx, rx) = mpsc::sync_channel(1);
        self.report(Event::Helper(args, tx))?;
        rx.recv_timeout(remaining(self.deadline)?)
            .map_err(|_| io::ErrorKind::TimedOut.into())
    }
    fn setup(
        &mut self,
        input: Arc<Generation>,
        previous: Json,
        country: Option<String>,
    ) -> Result<Event> {
        let external =
            || Event::External(input.external_json(&wireless::handler_value_json(&previous)));
        let Some(schemas) = Schemas::qualified(Path::new("/")) else {
            return Ok(external());
        };
        // Third-party or locally extended configurations run the entire
        // external transaction, never just its final half.
        if compatibility_path(&input) {
            return Ok(external());
        }
        let cfg = Fields::from_parameters(&input.device);
        // The AX3000T is dual-band Wi-Fi 6. Let the actual matching .7
        // handler consume EHT beamforming capabilities and 6 GHz channel
        // syntax on other radios; do not partly tune them before fallback.
        if schemas.release7
            && (cfg.string("band") == "6g" || cfg.string("htmode").starts_with("EHT"))
        {
            return Ok(external());
        }
        let phys = Identity::all()?;
        let board = phy::board().unwrap_or(Json::Null);
        let (id, phy) = phy::resolve(&phys, &board, &cfg, schemas.release7)?;
        let setup = Setup::prepare(&input, cfg, country, id, &phy, &schemas)?;
        if schemas.release7
            && (setup.device.band == super::phy::Band::Ghz6
                || setup.device.fields.string("htmode").starts_with("EHT"))
        {
            return Ok(external());
        }
        let mut kernel = Kernel::open(self.deadline)?;
        let wiphy = kernel
            .dump(Some(id.index))?
            .remove(&id.index)
            .ok_or_else(invalid)?;
        if wiphy.name != id.name {
            return Err(invalid());
        }
        // FullMAC drivers can require reusing a down interface rather than
        // creating one. Let their installed handler own the whole transaction.
        if !wiphy.softmac {
            return Ok(external());
        }
        let mesh = if setup
            .interfaces
            .iter()
            .any(|v| v.mode == super::model::Mode::Mesh)
        {
            (!schemas.release7 || executable("/usr/sbin/wpa_supplicant"))
                && self.helper(vec!["/usr/sbin/wpa_supplicant".into(), "-vmesh".into()])?
        } else {
            false
        };
        // A malformed candidate must not partially retune a live radio.
        // Render once before the first side effect, and repeat only when the
        // new antenna mask or radio name changed a material input.
        let has_ca = Path::new(sta::CA_BUNDLE).is_file();
        let mut plan = setup.render(&wiphy, mesh, has_ca)?;
        let d = &setup.device;
        let previous = &previous;
        remaining(self.deadline)?;
        if phy != id.name {
            kernel.rename(id.index, &phy)?;
        }
        // Keep the worker's socket private and the plan immutable after
        // admission. No errors below this point may re-enter the script.
        if let Ok(old) = Target::from_record(previous) {
            if old != d.target {
                reset(self, &old)?;
            }
        }
        let reset_needed = d.reset_needed(previous);
        if reset_needed {
            reset(self, &d.target)?;
        }
        // Changes to the antenna mask can change advertised capabilities.
        // Keep a teardown token even when the post-tuning dump or render fails.
        self.report(Event::Data(d.record()))?;
        kernel.tune(
            id.index,
            (!d.release7 || reset_needed).then_some((d.tx, d.rx)),
            &d.fields,
            d.release7,
        );
        let phy = kernel
            .dump(Some(id.index))?
            .remove(&id.index)
            .ok_or_else(invalid)?;
        if phy.name != d.target.phy {
            return Err(invalid());
        }
        if phy != wiphy {
            drop(plan);
            plan = setup.render(&phy, mesh, has_ca)?;
        }
        let ifnames = std::mem::take(&mut plan.ifnames);
        let procs = apply(self, d, plan)?;
        Ok(Event::Ready { ifnames, procs })
    }
    fn teardown(&mut self, data: &Json) -> Result<()> {
        if data.get("phy").is_none() {
            return Ok(());
        }
        let target = Target::from_record(data)?;
        if reset(self, &target).is_ok() {
            return Ok(());
        }
        // Repeat an idempotent cleanup once on a fresh connection, still
        // within this transaction's single deadline. There is no UP on failure.
        remaining(self.deadline)?;
        self.bus = None;
        reset(self, &target)
    }
}

/// Supported custom credential files must remain under the control of their
/// owner. Never create an arbitrary path through netifd's file publisher.
fn compatibility_path(input: &Generation) -> bool {
    input.interfaces.iter().any(|v| {
        let c = &v.section.opts;
        ["sae_password_file", "wpa_psk_file"]
            .iter()
            .any(|k| c.get(k).is_some())
            || !matches!(
                c.text("mode"),
                Some("ap" | "sta" | "adhoc" | "mesh" | "monitor")
            )
    })
}

pub(super) trait Effects {
    fn present(&self, service: &str) -> bool;
    fn publish(&mut self, path: &str, data: &str, rotate: bool) -> Result<()>;
    fn wdev(&mut self, target: &Target, desired: wdev::Desired<'_>) -> Result<()>;
    fn call(&mut self, service: &str, fields: Vec<(String, Json)>, wait: bool) -> Result<i64>;
    fn exe(&self, service: &str) -> Result<String>;
}

fn program(service: &str) -> String {
    format!("/usr/sbin/{service}")
}

impl Effects for System {
    fn present(&self, service: &str) -> bool {
        executable(&program(service))
    }
    fn publish(&mut self, path: &str, data: &str, rotate: bool) -> Result<()> {
        remaining(self.deadline)?;
        // wpad runs as network:network and opens these files itself. Keep the
        // keys from other users, but never from the daemon that needs them.
        let group = read(Path::new("/etc/group"))
            .ok()
            .and_then(|s| gid(&s, "network"));
        let mode = if group.is_some() { 0o640 } else { 0o600 };
        replace(Path::new(path), data.as_bytes(), rotate, mode, group)
    }
    fn wdev(&mut self, target: &Target, desired: wdev::Desired<'_>) -> Result<()> {
        wdev::reconcile(self, target, desired)
    }
    fn call(&mut self, service: &str, fields: Vec<(String, Json)>, wait: bool) -> Result<i64> {
        let reply = self.rpc(service, "config_set", fields, wait)?;
        let fields = reply.fields_view();
        let pid = owrt_ubus::blob::fields(&fields)
            .find(|f| f.name == "pid")
            .and_then(|f| f.as_u32().or_else(|| u32::try_from(f.as_u64()?).ok()))
            .filter(|p| *p > 0 && *p <= i32::MAX as u32)
            .ok_or_else(invalid)?;
        Ok(i64::from(pid))
    }
    fn exe(&self, service: &str) -> Result<String> {
        fs::canonicalize(program(service))?
            .into_os_string()
            .into_string()
            .map_err(|_| invalid())
    }
}

pub(super) fn gid(groups: &str, name: &str) -> Option<u32> {
    groups.lines().find_map(|line| {
        let mut fields = line.split(':');
        (fields.next() == Some(name)).then(|| fields.nth(1)?.parse().ok())?
    })
}

/// Identical bytes skip writes, not side effects. Keep .prev coherent
/// with the running generation, including when hostapd has just restarted.
pub(super) fn replace(
    path: &Path,
    data: &[u8],
    rotate: bool,
    mode: u32,
    group: Option<u32>,
) -> Result<()> {
    let old = fs::symlink_metadata(path);
    if let Ok(ref meta) = old {
        if !meta.is_file() {
            return Err(invalid());
        }
        if meta.permissions().mode() & 0o777 == mode
            && group.is_none_or(|g| g == meta.gid())
            && meta.len() == data.len() as u64
            && read(path).is_ok_and(|s| s.as_bytes() == data)
        {
            if !rotate {
                return Ok(());
            }
            let prev = path.as_os_str().to_owned();
            let mut other = prev;
            other.push(".prev");
            if read(Path::new(&other)).is_ok_and(|s| s.as_bytes() == data) {
                return Ok(());
            }
        }
    }
    // A previous process can have died after creating a staging file.
    // Never open, truncate or remove another writer's staging inode.
    let mut created = None;
    for slot in 0..8 {
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(format!(".owrt-{}-{slot}", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)
        {
            Ok(file) => {
                created = Some((tmp, file));
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    let (tmp, mut file) = created.ok_or(io::ErrorKind::AlreadyExists)?;
    let result = (|| {
        if group.is_some() {
            fchown(&file, None, group)?;
            // The inherited umask may have removed the group's access.
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
        file.write_all(data)?;
        drop(file);
        if rotate && old.is_ok() {
            let mut prev = path.as_os_str().to_owned();
            prev.push(".prev");
            match fs::remove_file(&prev) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            fs::hard_link(path, prev)?;
        }
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub(super) fn reset(io: &mut impl Effects, target: &Target) -> Result<()> {
    let mut ap = target.fields();
    ap.push(("config".into(), Json::Str(String::new())));
    ap.push(("prev_config".into(), Json::Str(target.hostapd())));
    // A daemon not yet registered (or absent from the image) has no state
    // to clear. Other errors are real, but never skip the remaining actors.
    let clear = |reply: Result<i64>| match reply {
        Err(e) if owrt_ubus::conn::error_status(&e) == Some(owrt_ubus::status::NOT_FOUND) => Ok(()),
        result => result.map(|_| ()),
    };
    let ap_result = clear(io.call("hostapd", ap, false));
    let mut sta = target.fields();
    sta.push(("config".into(), Json::Array(Vec::new())));
    let sta_result = clear(io.call("wpa_supplicant", sta, false));
    let dev_result = io.wdev(target, wdev::Desired::Reset);
    ap_result.and(sta_result).and(dev_result)
}

fn client(d: &Device, config: Option<Vec<Json>>) -> Vec<(String, Json)> {
    let mut request = d.target.fields();
    if let Some(config) = config {
        request.push(("config".into(), Json::Array(config)));
        request.push(("defer".into(), Json::Bool(true)));
    }
    request.push((
        "num_global_macaddr".into(),
        Json::Int(d.fields.number("num_global_macaddr")),
    ));
    request.push((
        "macaddr_base".into(),
        Json::Str(d.fields.string("macaddr_base").into()),
    ));
    request
}

pub(super) fn apply(io: &mut impl Effects, d: &Device, plan: Plan) -> Result<Vec<(i64, String)>> {
    let mut procs = vec![];
    let active = !plan.supplicant.is_empty();
    let hostapd = io.present("hostapd");
    let supplicant = io.present("wpa_supplicant");
    if (active && !supplicant) || (plan.ap && !hostapd) {
        return Err(io::ErrorKind::NotFound.into());
    }
    for file in &plan.files {
        io.publish(&file.path, &file.bytes, file.rotate)?;
    }
    io.wdev(&d.target, wdev::Desired::Set(&plan.wdev))?;
    if supplicant {
        let pid = io.call("wpa_supplicant", client(d, Some(plan.supplicant)), true)?;
        procs.push((pid, io.exe("wpa_supplicant")?));
    }
    if hostapd {
        let path = d.target.hostapd();
        let mut ap = d.target.fields();
        ap.push((
            "config".into(),
            Json::Str(if plan.ap { path.clone() } else { String::new() }),
        ));
        ap.push(("prev_config".into(), Json::Str(format!("{path}.prev"))));
        let pid = io.call("hostapd", ap, true)?;
        procs.push((pid, io.exe("hostapd")?));
    }
    if active {
        io.call("wpa_supplicant", client(d, None), false)?;
    }
    Ok(procs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wireless::{Binding, HandlerSection, HandlerVif, Parameters, Projected};

    #[test]
    fn only_a_whole_compatible_generation_can_reach_the_native_writer() {
        let interface = |mode: &str, file: Option<&str>| {
            let mut fields = vec![("mode".to_owned(), Projected::Str(mode.to_owned()))];
            if let Some(key) = file {
                fields.push((key.to_owned(), Projected::Str("external".into())));
            }
            HandlerVif {
                section: HandlerSection {
                    name: "synthetic".into(),
                    opts: Parameters(fields),
                    binding: Binding::Standalone,
                },
                radios: vec![],
                vlans: vec![],
                stations: vec![],
            }
        };
        let mut generation = Generation::default();
        for mode in ["sta", "ap", "mesh", "adhoc", "monitor"] {
            generation.interfaces.push(interface(mode, None));
            assert!(!compatibility_path(&generation));
        }
        for last in [
            interface("ap", Some("sae_password_file")),
            interface("ap", Some("wpa_psk_file")),
            interface("vendor", None),
        ] {
            generation.interfaces.push(last);
            assert!(compatibility_path(&generation));
            generation.interfaces.pop();
        }
    }
}
