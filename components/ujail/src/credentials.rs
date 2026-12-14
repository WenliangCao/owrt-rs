//! Credentials are resolved in the requested filesystem, before privileges fall.
//! No external program runs between the first and final capability transitions.
use crate::{
    Result, bad,
    policy::{Object, int, string},
};
use owrt_platform::identity;
use owrt_ubus::json::Json;
use rustix::{
    process::{self, Gid, Uid},
    thread::{self, CapabilitiesSecureBits as Bits, CapabilitySet as Set, CapabilitySets},
};
use std::io;

#[derive(Default, Debug)]
pub struct Caps {
    bounding: Option<Set>,
    effective: Option<Set>,
    permitted: Option<Set>,
    inheritable: Option<Set>,
    ambient: Option<Set>,
}

fn each_bit(mut mask: Set) -> impl Iterator<Item = Set> {
    std::iter::from_fn(move || {
        let n = mask.bits().trailing_zeros();
        if n == 64 {
            return None;
        }
        let bit = Set::from_bits_retain(1u64 << n);
        mask.remove(bit);
        Some(bit)
    })
}
impl Caps {
    pub fn parse(json: &Json) -> Result<Self> {
        let obj = Object::new(
            json,
            &[
                "bounding",
                "effective",
                "permitted",
                "inheritable",
                "ambient",
            ],
        )?;
        let field = |key| -> Result<Option<Set>> {
            if obj.get(key).is_none() {
                return Ok(None);
            }
            let mut value = Set::empty();
            for entry in obj.list(key)? {
                let name = string(entry)?.to_ascii_uppercase();
                let cap = name
                    .strip_prefix("CAP_")
                    .and_then(Set::from_name)
                    .ok_or_else(|| bad(format!("unknown capability: {name}")))?;
                value.insert(cap);
            }
            Ok(Some(value))
        };
        let caps = Self {
            bounding: field("bounding")?,
            effective: field("effective")?,
            permitted: field("permitted")?,
            inheritable: field("inheritable")?,
            ambient: field("ambient")?,
        };
        for (subset, superset) in [
            (caps.effective, caps.permitted),
            (caps.ambient, caps.permitted),
            (caps.ambient, caps.inheritable),
            (caps.ambient, caps.effective),
            (caps.ambient, caps.bounding),
        ] {
            if let (Some(a), Some(b)) = (subset, superset)
                && !b.contains(a)
            {
                return Err(bad("inconsistent capability sets"));
            }
        }
        if caps.bounding.is_none()
            && caps.effective.is_none()
            && caps.inheritable.is_none()
            && caps.permitted.is_none()
            && caps.ambient.is_none()
        {
            return Err(bad("empty capability policy"));
        }
        Ok(caps)
    }

    fn ceiling(&self) -> Set {
        self.bounding.unwrap_or(Set::all())
            & self.permitted.unwrap_or(Set::all())
            & self.effective.unwrap_or(Set::all())
    }
    // UID 0's ordinary exec also considers the inheritable set. An explicit
    // request outside a supplied ceiling must not be "fixed" by silently
    // expanding that ceiling. Absent fields can only narrow inherited bits.
    fn final_inheritable(&self, current: Set, root: bool) -> Result<Set> {
        if !root {
            return Ok(current);
        }
        let limit = self.ceiling();
        if self.inheritable.is_some() && !limit.contains(current) {
            return Err(bad("ambiguous root capability policy"));
        }
        Ok(current & limit)
    }
    fn prepare(&self) -> Result<(Bits, CapabilitySets)> {
        let old = thread::capabilities_secure_bits()?;
        let initial = thread::capabilities(None)?;
        let permitted = self.permitted.unwrap_or(initial.permitted);
        let target = CapabilitySets {
            permitted,
            effective: self.effective.unwrap_or(initial.effective & permitted),
            inheritable: self.inheritable.unwrap_or(initial.inheritable),
        };
        let setup = Set::SETUID | Set::SETGID | Set::SETPCAP;
        let keep = CapabilitySets {
            permitted: target.permitted | setup,
            effective: target.effective | setup,
            inheritable: target.inheritable,
        };
        thread::set_capabilities_secure_bits(old | Bits::NO_SETUID_FIXUP)?;
        thread::set_capabilities(None, keep)?;
        // UID 0 receives the bounding set again on ordinary exec. Never let a
        // partial file accidentally re-grant explicitly dropped permissions.
        if self.bounding.is_some() || self.effective.is_some() || self.permitted.is_some() {
            let bound = self.ceiling();
            for n in 0..64 {
                let cap = Set::from_bits_retain(1 << n);
                if bound.contains(cap) {
                    continue;
                }
                match thread::remove_capability_from_bounding_set(cap) {
                    Ok(()) => (),
                    Err(rustix::io::Errno::INVAL) if n > 40 => break,
                    Err(e) => return Err(e.into()),
                }
            }
        }
        Ok((old, target))
    }
    fn finish(&self, old: Bits, mut target: CapabilitySets, user_ns: bool) -> Result<()> {
        target.inheritable = self.final_inheritable(
            target.inheritable,
            process::getuid().is_root() || process::geteuid().is_root(),
        )?;
        let lock = Bits::NO_ROOT_LOCKED | Bits::NO_SETUID_FIXUP_LOCKED | Bits::KEEP_CAPS_LOCKED;
        thread::set_capabilities_secure_bits(if user_ns { old } else { old | lock })?;
        thread::set_capabilities(None, target)?;
        if let Some(ambient) = self.ambient {
            thread::clear_ambient_capability_set()?;
            for cap in each_bit(ambient) {
                thread::configure_capability_in_ambient_set(cap, true)?;
            }
        }
        Ok(())
    }
}

#[derive(Default, Debug)]
pub enum Credentials {
    #[default]
    Inherit,
    Named {
        user: Option<String>,
        group: Option<String>,
    },
    Numeric {
        uid: Uid,
        gid: Gid,
        additional: Vec<Gid>,
        umask: Option<rustix::fs::Mode>,
    },
}

fn valid_id(id: u32) -> Result<u32> {
    if id == u32::MAX {
        return Err(bad("invalid uid or gid"));
    }
    Ok(id)
}

type Resolved = (Option<(u32, u32)>, Option<u32>);
impl Credentials {
    pub fn named(user: Option<String>, group: Option<String>) -> Self {
        if user.is_none() && group.is_none() {
            Self::Inherit
        } else {
            Self::Named { user, group }
        }
    }
    pub fn numeric(v: &Json) -> Result<Self> {
        let user = Object::new(v, &["uid", "gid", "additionalGids", "umask"])?;
        let uid = Uid::from_raw(valid_id(int(user.need("uid")?)?)?);
        let gid = Gid::from_raw(valid_id(int(user.need("gid")?)?)?);
        let additional = user
            .list("additionalGids")?
            .iter()
            .map(|v| Ok(Gid::from_raw(valid_id(int(v)?)?)))
            .collect::<Result<_>>()?;
        let umask = user
            .number::<u32>("umask")?
            .map(|n| {
                if n > 0o777 {
                    return Err(bad("umask out of range"));
                }
                Ok(rustix::fs::Mode::from_bits_retain(n))
            })
            .transpose()?;
        Ok(Self::Numeric {
            uid,
            gid,
            additional,
            umask,
        })
    }

    fn resolve(&self) -> Result<Resolved> {
        let Self::Named { user, group } = self else {
            return Ok((None, None));
        };
        let passwd = user
            .as_deref()
            .map(|name| identity::lookup_user(name).ok_or_else(|| bad("unknown user")))
            .transpose()?;
        let gid = group
            .as_deref()
            .map(|name| identity::lookup_group(name).ok_or_else(|| bad("unknown group")))
            .transpose()?;
        Ok((passwd, gid))
    }
    pub fn map_root(&self) -> Result<(u32, u32)> {
        let (passwd, group) = self.resolve()?;
        let (uid, gid) = passwd.unwrap_or((65534, 65534));
        Ok((valid_id(uid)?, valid_id(group.unwrap_or(gid))?))
    }

    fn set(&self) -> Result<()> {
        match self {
            Self::Inherit => (),
            Self::Numeric {
                uid,
                gid,
                additional,
                umask,
            } => {
                thread::set_thread_groups(additional)?;
                thread::set_thread_res_gid(*gid, *gid, *gid)?;
                thread::set_thread_res_uid(*uid, *uid, *uid)?;
                if let Some(mode) = umask {
                    process::umask(*mode);
                }
            }
            Self::Named { user, .. } => {
                let (passwd, explicit) = self.resolve()?;
                if let (Some((_, gid)), Some(name)) = (passwd, user) {
                    if !identity::init_groups(name, valid_id(gid)?) {
                        return Err(io::Error::last_os_error());
                    }
                } else {
                    thread::set_thread_groups(&[])?;
                }
                if let Some(gid) = explicit.or(passwd.map(|p| p.1)) {
                    let gid = Gid::from_raw(valid_id(gid)?);
                    thread::set_thread_res_gid(gid, gid, gid)?;
                }
                if let Some((uid, _)) = passwd {
                    let uid = Uid::from_raw(valid_id(uid)?);
                    thread::set_thread_res_uid(uid, uid, uid)?;
                }
            }
        }
        Ok(())
    }
    pub fn restrict(self, caps: Option<Caps>, user_ns: bool, no_new_privs: bool) -> Result<()> {
        if let Some(caps) = caps {
            let (bits, target) = caps.prepare()?;
            self.set()?;
            caps.finish(bits, target, user_ns)?;
        } else {
            self.set()?;
        }
        if no_new_privs {
            thread::set_no_new_privs(true)?;
        }
        Ok(())
    }
}

/// Each map is written exactly once. Disallow ambiguous overlapping ranges
/// independently on the host and guest axes.
pub fn mapping(input: &[Json]) -> Result<Option<String>> {
    use std::fmt::Write;
    if input.is_empty() {
        return Ok(None);
    }
    if input.len() > 340 {
        return Err(bad("too many ID mappings"));
    }
    let mut ranges = Vec::<(std::ops::Range<u32>, std::ops::Range<u32>)>::new();
    let mut rows = String::new();
    for row in input {
        let o = Object::new(row, &["containerID", "hostID", "size"])?;
        let inner: u32 = int(o.need("containerID")?)?;
        let outer: u32 = int(o.need("hostID")?)?;
        let count: u32 = int(o.need("size")?)?;
        if count == 0 {
            return Err(bad("zero-length mapping"));
        }
        let a = inner
            ..inner
                .checked_add(count)
                .ok_or_else(|| bad("ID range overflow"))?;
        let b = outer
            ..outer
                .checked_add(count)
                .ok_or_else(|| bad("ID range overflow"))?;
        if ranges.iter().any(|(x, y)| {
            (x.start < a.end && a.start < x.end) || (y.start < b.end && b.start < y.end)
        }) {
            return Err(bad("overlapping ID maps"));
        }
        ranges.push((a, b));
        writeln!(rows, "{inner} {outer} {count}").expect("write to string");
    }
    if rows.len() >= 4096 || !ranges.iter().any(|(a, _)| a.start == 0) {
        return Err(bad("invalid root mapping"));
    }
    Ok(Some(rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    #[test]
    fn pinned_wpad_and_ntpd() {
        for (names, bits) in [
            (
                r#""CAP_NET_ADMIN","CAP_NET_BIND_SERVICE","cap_net_raw""#,
                0x3400u64,
            ),
            (r#""CAP_SYS_TIME","CAP_NET_BIND_SERVICE""#, 0x2000400),
        ] {
            let v = parse(&format!(r#"{{"bounding":[{names}]}}"#)).unwrap();
            let c = Caps::parse(&v).unwrap();
            assert_eq!(c.bounding.unwrap().bits(), bits);
            assert!(c.ambient.is_none());
        }
        for src in [
            r#"{"ambient":["CAP_SETUID"],"inheritable":[]}"#,
            r#"{"bounding":["CAP_UNKNOWN"]}"#,
            r#"{"permitted":false}"#,
            r#"{"bounding":["CAP_BPF"],"effective":null}"#,
            "{}",
        ] {
            assert!(Caps::parse(&parse(src).unwrap()).is_err());
        }
    }
    #[test]
    fn root_exec_never_expands_a_supplied_ceiling() {
        for mask in 0..8 {
            for inherited in 0..8 {
                let cap = Set::from_bits_retain(inherited);
                let mut policy = Caps {
                    effective: Some(Set::from_bits_retain(mask)),
                    ..Caps::default()
                };
                assert_eq!(
                    policy.final_inheritable(cap, true).unwrap().bits(),
                    inherited & mask
                );
                policy.inheritable = Some(cap);
                assert_eq!(
                    policy.final_inheritable(cap, true).is_ok(),
                    inherited & !mask == 0
                );
                assert_eq!(policy.final_inheritable(cap, false).unwrap(), cap);
            }
        }
    }

    #[test]
    fn map_exploration() {
        for first in 0..8 {
            for second in 0..8 {
                let src = format!(
                    r#"[{{"containerID":0,"hostID":10,"size":4}},{{"containerID":{first},"hostID":1{second},"size":2}}]"#
                );
                let json = parse(&src).unwrap();
                assert_eq!(
                    mapping(json.as_array().unwrap()).is_ok(),
                    first >= 4 && second >= 4
                );
            }
        }
    }
}
