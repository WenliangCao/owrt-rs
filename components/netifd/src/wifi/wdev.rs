//! Direct (non-wpad) wdev ownership. A state file belongs to one PHY[:radio].
//! Reconcile one complete set, not one destructive replacement per interface.
//! This is not a second BSS, association, regulatory or mesh state machine.
use super::{
    invalid,
    model::{members, Mode, Target},
    phy::{Identity, Kernel},
    read,
    runtime::{self, System},
    token, Result, FILE_LIMIT,
};
use crate::{config::parse_macaddr, netlink::Attrs, sys};
use owrt_platform::genl::{self, wifi::*, AttrIter, Msg};
use owrt_ubus::json::{self, Json};
use std::collections::BTreeSet;
use std::io;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Monitor,
    Ibss,
    Mesh,
}
impl Role {
    fn number(self) -> u32 {
        match self {
            Self::Ibss => NL80211_IFTYPE_ADHOC as u32,
            Self::Monitor => NL80211_IFTYPE_MONITOR as u32,
            Self::Mesh => NL80211_IFTYPE_MESH_POINT as u32,
        }
    }
}

/// Keep precisely the representation read by wdev.uc on fallback. Only a
/// non-wpad interface can enter this set. Keys are never passed to iw.
pub(super) struct Entry {
    name: String,
    role: Role,
    record: Json,
}
impl Entry {
    pub fn new(name: &str, mode: Mode, fields: Vec<(String, Json)>) -> Result<Self> {
        let role = match mode {
            Mode::Monitor => Role::Monitor,
            Mode::Adhoc => Role::Ibss,
            Mode::Mesh => Role::Mesh,
            _ => return Err(invalid()),
        };
        let record = Json::Object(fields);
        if role != Role::Monitor {
            let ssid = record
                .get("ssid")
                .and_then(Json::as_str)
                .ok_or_else(invalid)?;
            if ssid.is_empty() || ssid.len() > 32 || ssid.contains('\0') {
                return Err(invalid());
            }
        }
        Ok(Self {
            name: name.into(),
            role,
            record,
        })
    }

    pub fn pair(&self) -> (String, Json) {
        (self.name.clone(), self.record.clone())
    }

    fn mac(
        &self,
        phy: &Identity,
        radio: i32,
        used: &mut BTreeSet<[u8; 6]>,
    ) -> Result<Option<[u8; 6]>> {
        if let Some(value) = self.record.get("macaddr").and_then(Json::as_str) {
            let mac = parse_macaddr(value).ok_or_else(invalid)?;
            used.insert(mac);
            return Ok(Some(mac));
        }
        if self.role == Role::Monitor {
            return Ok(None);
        }
        for index in 0..32 {
            let value = phy.mac("", radio, index, 1, false)?;
            let mac = parse_macaddr(&value).ok_or_else(invalid)?;
            if used.insert(mac) {
                return Ok(Some(mac));
            }
        }
        Err(io::ErrorKind::AddrNotAvailable.into())
    }

    fn create(&self, msg: &mut Msg, phy: u32, radio: i32, address: Option<&[u8; 6]>) {
        msg.put_u32(NL80211_ATTR_WIPHY, phy);
        msg.put_string(NL80211_ATTR_IFNAME, &self.name);
        msg.put_u32(NL80211_ATTR_IFTYPE, self.role.number());
        if let Some(address) = address {
            msg.put_mac(NL80211_ATTR_MAC, address);
        }
        if radio >= 0 {
            msg.put_u32(NL80211_ATTR_VIF_RADIO_MASK, 1u32 << radio);
        }
    }

    /// Keep iw's channel definition and join grammar at this kernel boundary.
    /// No interpolated shell, no general argument splitter, no driver secrets.
    fn commands(&self) -> Vec<Vec<String>> {
        let entry = &self.record;
        let ht = entry.get("htmode").and_then(Json::as_str).unwrap_or("NOHT");
        let arg = |key| match entry.get(key) {
            Some(Json::Int(n)) if *n != 0 => Some(n.to_string()),
            Some(Json::Str(s)) if !s.is_empty() => Some(s.clone()),
            _ => None,
        };
        let command = |a: &str, b: &str| {
            vec![
                "/usr/sbin/iw".into(),
                "dev".into(),
                self.name.clone(),
                a.into(),
                b.into(),
            ]
        };
        let mut cmds = Vec::new();
        if let Some(freq) = arg("freq") {
            let mut set = command("set", "freq");
            set.extend([freq, ht.into()]);
            cmds.push(set);
        }
        let ibss = match self.role {
            Role::Monitor => return cmds,
            Role::Ibss => true,
            Role::Mesh => false,
        };
        let mut join = command(if ibss { "ibss" } else { "mesh" }, "join");
        join.push(arg("ssid").unwrap_or_default());
        if ibss {
            join.extend([
                arg("freq").unwrap_or_default(),
                ht.into(),
                "fixed-freq".into(),
            ]);
            join.extend(arg("bssid"));
        } else if let Some(f) = arg("freq") {
            join.extend(["freq".into(), f]);
            if ht != "NOHT" {
                join.push(ht.into());
            }
        }
        let options = if ibss {
            ["beacon-interval", "basic-rates", "mcast-rate"]
        } else {
            ["basic-rates", "mcast-rate", "beacon-interval"]
        };
        for key in options {
            if let Some(v) = arg(key) {
                join.extend([key.into(), v]);
            }
        }
        cmds.push(join);
        cmds
    }

    /// nl80211 meshconf ids, widths and the historical spelling of "neighor"
    /// follow hostap/common.uc + ucode/lib/nl80211.c, not the config JSON types.
    fn mesh(&self) -> Result<Attrs> {
        let mut attrs = Attrs::new();
        if self.role != Role::Mesh {
            return Ok(attrs);
        }
        for (key, val) in members(Some(&self.record)) {
            let Some(name) = key.strip_prefix("mesh_") else {
                continue;
            };
            let n = match val {
                Json::Int(n) => *n,
                Json::Bool(v) => i64::from(*v),
                Json::Str(s) => s.parse().map_err(|_| invalid())?,
                _ => return Err(invalid()),
            };
            let (id, width) = match name {
                "retry_timeout" => (1, 2),
                "confirm_timeout" => (2, 2),
                "holding_timeout" => (3, 2),
                "max_peer_links" => (4, 2),
                "max_retries" => (5, 1),
                "ttl" => (6, 1),
                "auto_open_plinks" => (7, 1),
                "hwmp_max_preq_retries" => (8, 1),
                "path_refresh_time" => (9, 4),
                "min_discovery_timeout" => (10, 2),
                "hwmp_active_path_timeout" => (11, 4),
                "hwmp_preq_min_interval" => (12, 2),
                "hwmp_net_diameter_traversal_time" => (13, 2),
                "hwmp_rootmode" => (14, 1),
                "element_ttl" => (15, 1),
                "hwmp_rann_interval" => (16, 2),
                "gate_announcements" => (17, 1),
                "fwding" => (19, 1),
                "rssi_threshold" => (20, 0),
                "sync_offset_max_neighor" => (21, 4),
                "hwmp_active_path_to_root_timeout" => (23, 4),
                "hwmp_root_interval" => (24, 2),
                "hwmp_confirmation_interval" => (25, 2),
                "power_mode" => (26, 4),
                "awake_window" => (27, 2),
                "plink_timeout" => (28, 4),
                "nolearn" => (30, 1),
                _ => return Err(invalid()),
            };
            match width {
                1 => attrs.u8(id, u8::try_from(n).map_err(|_| invalid())?),
                2 => attrs.u16(id, u16::try_from(n).map_err(|_| invalid())?),
                4 => attrs.u32(id, u32::try_from(n).map_err(|_| invalid())?),
                _ => attrs.u32(id, i32::try_from(n).map_err(|_| invalid())? as u32),
            };
        }
        Ok(attrs)
    }
}

pub(super) enum Desired<'a> {
    Reset,
    Set(&'a [Entry]),
}
impl<'a> Desired<'a> {
    pub fn entries(&self) -> &'a [Entry] {
        match self {
            Self::Reset => &[],
            Self::Set(list) => list,
        }
    }
}

struct Link {
    name: String,
    index: u32,
    kind: u32,
    mac: Option<[u8; 6]>,
    down: bool,
}
impl Link {
    fn parse(attrs: &[u8], phy: u32, radio: i32) -> Result<Option<Self>> {
        let field = |key| AttrIter::new(attrs).find(|a| a.nla_type() == key);
        let int = |key| {
            field(key)
                .filter(|a| a.data.len() == 4)
                .map(|a| a.get_u32())
        };
        if int(NL80211_ATTR_WIPHY) != Some(phy) {
            return Ok(None);
        }
        let kind = int(NL80211_ATTR_IFTYPE).ok_or_else(invalid)?;
        if kind == u32::from(NL80211_IFTYPE_AP_VLAN)
            || radio >= 0
                && int(NL80211_ATTR_VIF_RADIO_MASK).is_some_and(|mask| mask != 1u32 << radio)
        {
            return Ok(None);
        }
        let Some(index) = int(NL80211_ATTR_IFINDEX).filter(|i| *i != 0) else {
            // Unnamed P2P devices have only a wdev id.
            return Ok(None);
        };
        let name = field(NL80211_ATTR_IFNAME)
            .and_then(|a| std::ffi::CStr::from_bytes_until_nul(a.data).ok())
            .and_then(|s| s.to_str().ok())
            .filter(|s| s.len() <= 15 && token(s))
            .ok_or_else(invalid)?;
        let mac = field(NL80211_ATTR_MAC).and_then(|a| a.data.try_into().ok());
        Ok(Some(Self {
            name: name.into(),
            index,
            kind,
            mac,
            down: false,
        }))
    }
}

impl Kernel {
    fn inventory(&mut self, phy: u32, radio: i32) -> Result<Vec<Link>> {
        let mut msg = self.message(NL80211_CMD_GET_INTERFACE, genl::NLM_F_DUMP);
        msg.put_u32(NL80211_ATTR_WIPHY, phy);
        let mut links = vec![];
        let mut result = Ok(());
        self.send(msg, &mut |reply| {
            if result.is_err() {
                return;
            }
            match Link::parse(reply.genl_attrs(), phy, radio) {
                Ok(Some(link)) if links.len() < 1024 => links.push(link),
                Ok(None) => {}
                _ => result = Err(invalid()),
            }
        })?;
        result?;
        for link in &mut links {
            let path = format!("/sys/class/net/{}/operstate", link.name);
            link.down = read(Path::new(&path)).is_ok_and(|s| s.trim() == "down");
        }
        Ok(links)
    }

    fn remove(&mut self, link: &Link) -> Result<()> {
        check_index(link)?;
        let mut msg = self.message(NL80211_CMD_DEL_INTERFACE, 0);
        msg.put_u32(NL80211_ATTR_IFINDEX, link.index);
        self.send(msg, &mut |_| {})
    }

    fn add(&mut self, entry: &Entry, phy: u32, radio: i32, mac: Option<&[u8; 6]>) -> Result<Link> {
        let mut msg = self.message(NL80211_CMD_NEW_INTERFACE, crate::netlink::NLM_F_CREATE);
        entry.create(&mut msg, phy, radio, mac);
        self.send(msg, &mut |_| {})?;
        let link = self
            .inventory(phy, radio)?
            .into_iter()
            .find(|l| l.name == entry.name && l.kind == entry.role.number())
            .ok_or_else(invalid)?;
        check_index(&link)?;
        sys::System::open()?.set_link_up(link.index, true)?;
        Ok(link)
    }
}

fn check_index(link: &Link) -> Result<()> {
    let path = format!("/sys/class/net/{}/ifindex", link.name);
    if read(Path::new(&path))?.trim().parse::<u32>().ok() != Some(link.index) {
        return Err(invalid());
    }
    Ok(())
}

struct Delta<'a> {
    remove: Vec<&'a Link>,
    create: Vec<&'a Entry>,
}
fn diff<'a>(
    links: &'a [Link],
    old: &Json,
    pending: &Json,
    want: &Desired<'a>,
) -> Result<Delta<'a>> {
    let mut remove = vec![];
    let mut create = vec![];
    let mut keep = BTreeSet::new();
    for link in links {
        let new = want.entries().iter().find(|e| e.name == link.name);
        let prior = old.get(&link.name);
        let interrupted = pending.get(&link.name).is_some();
        let direct = [Role::Monitor, Role::Mesh, Role::Ibss]
            .iter()
            .any(|r| r.number() == link.kind);
        if !interrupted
            && !link.down
            && direct
            && new.is_some_and(|e| e.role.number() == link.kind && prior == Some(&e.record))
        {
            keep.insert(link.name.as_str());
            continue;
        }
        // Never retire an active BSS/station on the authority of a stale file.
        // Match OpenWrt's sweep of inactive defaults only during a radio reset.
        if (direct && (prior.is_some() || interrupted))
            || link.down && (matches!(want, Desired::Reset) || new.is_some())
        {
            remove.push(link);
        } else if new.is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
    }
    for entry in want.entries() {
        if !keep.contains(entry.name.as_str()) {
            create.push(entry);
        }
    }
    Ok(Delta { remove, create })
}

fn load(path: &Path) -> Result<Json> {
    let text = match read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Json::Object(vec![])),
        Err(e) => return Err(e),
    };
    match json::parse(&text).map_err(|_| invalid())? {
        j @ Json::Object(_) => Ok(j),
        _ => Err(invalid()),
    }
}

/// Journal only creations. A crash before publishing a completed state file
/// cannot orphan an UP direct link. A second reset can always finish removal.
pub(super) fn reconcile(io: &mut System, target: &Target, want: Desired<'_>) -> Result<()> {
    let filename = format!("/var/run/wdev-{}.json", target.name(':'));
    let state = Path::new(&filename);
    let intent = state.with_extension("json.pending");
    let old = load(state)?;
    let pending = load(&intent)?;
    if matches!(want, Desired::Set([]))
        && members(Some(&old)).is_empty()
        && members(Some(&pending)).is_empty()
    {
        return Ok(());
    }
    let id = Identity::all()?
        .into_iter()
        .find(|i| i.name == target.phy)
        .ok_or(io::ErrorKind::NotFound)?;
    let mut kernel = Kernel::open(io.deadline)?;
    let links = kernel.inventory(id.index, target.radio)?;
    let changes = diff(&links, &old, &pending, &want)?;
    let mut used = links.iter().filter_map(|l| l.mac).collect::<BTreeSet<_>>();
    if changes
        .create
        .iter()
        .any(|e| e.role != Role::Monitor && e.record.get("macaddr").is_none())
    {
        io.reserved(target, &mut used)?;
    }
    let mut start = vec![];
    for entry in &changes.create {
        let address = entry.mac(&id, target.radio, &mut used)?;
        start.push((*entry, address, entry.mesh()?));
    }
    let state_text = Json::Object(want.entries().iter().map(Entry::pair).collect()).to_compact();
    if state_text.len() > FILE_LIMIT {
        return Err(invalid());
    }
    for l in changes.remove {
        kernel.remove(l)?;
    }
    if !start.is_empty() {
        let staged = Json::Object(changes.create.iter().map(|e| e.pair()).collect()).to_compact();
        runtime::replace(&intent, staged.as_bytes(), false, 0o600, None)?;
    }
    for (entry, mac, mesh) in start {
        let link = kernel.add(entry, id.index, target.radio, mac.as_ref())?;
        for command in entry.commands() {
            check_index(&link)?;
            if !io.helper(command)? {
                return Err(io::Error::other("iw direct link failed"));
            }
        }
        if !mesh.as_bytes().is_empty() {
            let mut msg = kernel.message(NL80211_CMD_SET_MESH_CONFIG, 0);
            msg.put_u32(NL80211_ATTR_IFINDEX, link.index);
            msg.put_nested(NL80211_ATTR_MESH_CONFIG, mesh.as_bytes())?;
            kernel.send(msg, &mut |_| {})?;
        }
    }
    runtime::replace(state, state_text.as_bytes(), false, 0o600, None)?;
    match std::fs::remove_file(intent) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
pub(super) mod tests;
