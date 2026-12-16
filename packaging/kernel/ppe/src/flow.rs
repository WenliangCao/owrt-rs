// SPDX-License-Identifier: GPL-2.0-only
//! A cookie owns a software rule. A learnt hardware *way*, not an entire
//! hash set, has at most one owner. A bridge may own many independent ways.
//! All links are ids, never retained pointers into the Linux XArrays.
#![forbid(unsafe_code)]
use crate::engine::{Counters, Phase, Serial};
use crate::platform::{Device, Locked, Packet, Request, Wed};
use crate::wire::{BOUND, FIN, Image, Key, Kind, STATE, STATIC, Template, UNBOUND};
use crate::{EBUSY, EEXIST, EINVAL, ENODEV, ENOENT, ENTRIES, EOPNOTSUPP, Result, classifier};

// Leave 16 bytes for header fields rather than touching a 33rd 4 KiB
// page. Multiply-high maps a 32-bit SipHash result to [0, HEADS).
const HEADS: usize = 4096 - 2;
fn bucket(hash: u32) -> usize {
    ((u64::from(hash) * HEADS as u64) >> 32) as usize
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Slot(u16);
impl Slot {
    pub fn new(v: u16) -> Option<Self> {
        if (v as usize) < ENTRIES {
            Some(Self(v))
        } else {
            None
        }
    }
    fn from_link(l: u16) -> Option<Self> {
        Self::new(l.wrapping_sub(1))
    }
    fn link(self) -> u16 {
        self.0.wrapping_add(1)
    }
    fn i(self) -> usize {
        self.0 as usize & (ENTRIES - 1)
    }
    pub fn raw(self) -> u16 {
        self.0
    }
}

/// All-zero bits form the initial, down, empty directory. XArray IDs
/// start at 1. Software admission is independent of hardware occupancy.
#[repr(C)]
pub struct State {
    owner: [u32; ENTRIES],
    checked: [u16; ENTRIES],
    pending: [u32; HEADS],
    cookies: [u32; HEADS],
    bridges: u32,
    pub phase: Phase,
    pub serial: Serial,
}

#[repr(C)]
pub struct Row {
    cookie: u64,
    image: Template,
    wed: i32,
    next_cookie: u32,
    pending: Links,
    active: u16, // slot + 1 for L4, first child + 1 for a bridge
    stamp: u16,
    since_tc: Counters,
    slot_total: Counters,
}
/// Equal tuples under different cookies are legal and all hash to the
/// same bucket. A predecessor makes even oldest-first teardown O(1)
/// after cookie resolution. Self as predecessor denotes detached.
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Links {
    prev: u32,
    next: u32,
}

#[derive(Clone, Copy)]
struct Cookie {
    id: u32,
    prev: u32,
    bucket: usize,
}

#[repr(C)]
pub struct Child {
    key: Key,
    prev: u16,
    next: u16,
    total: Counters,
}

const _: () = {
    assert!(size_of::<State>() <= 128 * 1024);
    assert!(size_of::<Row>() <= 128);
    assert!(size_of::<Child>() <= 64);
};

#[derive(Default)]
#[repr(C)]
pub struct Stats {
    pub delta: Counters,
    pub idle: u32,
    pub reserved: u32,
}

impl Device<'_> {
    /// Keep a stopped interface's unbound TC rules, but never its ownership
    /// of pre-reset hardware. Short lock slices also bound teardown stalls.
    pub fn forget_slots(&mut self) {
        for base in (0..ENTRIES as u16).step_by(64) {
            self.with(|l| {
                for i in base..base + 64 {
                    let slot = Slot(i);
                    if l.state.owner[slot.i()] != 0 {
                        l.forget(slot);
                    }
                    l.state.checked[slot.i()] = 0;
                }
            });
        }
    }
    pub fn remove(&mut self) {
        self.with(|l| l.state.phase = Phase::Removed);
        self.forget_slots();
        for bucket in 0..HEADS {
            loop {
                let row = self.with(|l| {
                    let id = l.state.cookies[bucket];
                    if id == 0 {
                        return None;
                    }
                    l.unlink(Cookie {
                        id,
                        prev: 0,
                        bucket,
                    })
                });
                let Some(wed) = row else {
                    break;
                };
                Wed::release(wed);
            }
        }
    }
}

impl Locked<'_> {
    pub fn quiesce(&mut self) -> Result<Phase> {
        if self.state.phase == Phase::Removed {
            return Err(ENODEV);
        }
        Ok(core::mem::replace(&mut self.state.phase, Phase::Quiescing))
    }
    fn cookie_bucket(&self, cookie: u64) -> usize {
        bucket(self.hw.cookie_hash(cookie))
    }
    fn pending_bucket(&self, k: &Key) -> usize {
        bucket(self.hw.key_hash(k))
    }
    fn cookie(&self, cookie: u64) -> Option<Cookie> {
        let bucket = self.cookie_bucket(cookie);
        let mut id = self.state.cookies[bucket];
        let mut prev = 0;
        while let Some(row) = self.rows.at(id) {
            if row.cookie == cookie {
                return Some(Cookie { id, prev, bucket });
            }
            prev = id;
            id = row.next_cookie;
        }
        None
    }
    fn lookup(&self, k: &Key) -> Option<u32> {
        let mut i = self.state.pending[self.pending_bucket(k)];
        while i != 0 {
            let r = self.rows.at(i)?;
            if r.image.matches(self.hw.soc(), k) {
                return Some(i);
            }
            i = r.pending.next;
        }
        None
    }
    fn unindex(&mut self, id: u32, links: Links, key: &Key) {
        if links.prev == id {
            return;
        }
        if links.prev == 0 {
            self.state.pending[self.pending_bucket(key)] = links.next;
        } else if let Some(r) = self.rows.at_mut(links.prev) {
            r.pending.next = links.next;
        }
        if let Some(r) = self.rows.at_mut(links.next) {
            r.pending.prev = links.prev;
        }
    }
    fn detach(&mut self, id: u32, key: &Key) {
        if let Some(r) = self.rows.at_mut(id) {
            let links = core::mem::replace(&mut r.pending, Links { prev: id, next: 0 });
            self.unindex(id, links, key);
        }
    }
    fn unlink(&mut self, cookie: Cookie) -> Option<i32> {
        // The TC mutex pins both the predecessor and the victim. RX
        // cannot publish or remove a software rule.
        let id = cookie.id;
        let row = self.rows.take(id)?;
        let key = row.image.key(self.hw.soc())?;
        if cookie.prev == 0 {
            *self.state.cookies.get_mut(cookie.bucket)? = row.next_cookie;
        } else {
            self.rows.at_mut(cookie.prev)?.next_cookie = row.next_cookie;
        }
        self.unindex(id, row.pending, &key);
        if row.image.bridge(self.hw.soc()) {
            self.state.bridges -= 1;
        }
        Some(row.wed)
    }
    fn admit(&mut self, id: u32, cookie: u64, key: &Key) -> Result<()> {
        if self.state.phase == Phase::Removed {
            return Err(ENODEV);
        }
        if self.state.phase == Phase::Stuck {
            return Err(EBUSY);
        }
        let bridge = self.hw.soc().kind(key.0[0]) == Some(Kind::Bridge);
        let b = self.pending_bucket(key);
        let c = self.cookie_bucket(cookie);
        // Only a bridge uses replace-by-key. Destroying the old cookie
        // must not remove the replacement or resurrect it after destroy.
        let old = if bridge { self.lookup(key) } else { None };
        let row = self.rows.at_mut(id).ok_or(ENOENT)?;
        row.next_cookie = self.state.cookies[c];
        row.pending.next = self.state.pending[b];
        if let Some(next) = self.rows.at_mut(self.state.pending[b]) {
            next.pending.prev = id;
        }
        self.state.cookies[c] = id;
        self.state.pending[b] = id;
        if bridge {
            self.state.bridges += 1;
        }
        if let Some(old) = old {
            self.detach(old, key);
            self.revoke(old);
        }
        Ok(())
    }

    /// Remove ownership of exactly this way. Already-accounted deltas live
    /// on the rule, not here, so repeated expiry cannot charge them again.
    fn forget(&mut self, slot: Slot) {
        self.state.serial.cancel(slot);
        let id = core::mem::take(&mut self.state.owner[slot.i()]);
        if id == 0 {
            return;
        }
        let Some(row) = self.rows.at_mut(id) else {
            return;
        };
        if !row.image.bridge(self.hw.soc()) {
            row.active = 0;
            row.slot_total = Counters::default();
            return;
        }
        let Some(child) = self.children.take(u32::from(slot.link())) else {
            return;
        };
        if child.prev == 0 {
            row.active = child.next;
        } else if let Some(p) = self.children.at_mut(u32::from(child.prev)) {
            p.next = child.next;
        }
        if let Some(n) = self.children.at_mut(u32::from(child.next)) {
            n.prev = child.prev;
        }
    }
    fn owns(&self, id: u32, slot: Slot, img: &Image) -> bool {
        if id == 0 || self.state.owner[slot.i()] != id {
            return false;
        }
        let Some(row) = self.rows.at(id) else {
            return false;
        };
        let Some(key) = img.key(self.hw.soc()) else {
            return false;
        };
        if row.image.bridge(self.hw.soc()) {
            self.children
                .at(u32::from(slot.link()))
                .is_some_and(|c| c.key == key)
        } else {
            row.active == slot.link() && row.image.matches(self.hw.soc(), &key)
        }
    }
    fn invalidate(&mut self, id: u32, slot: Slot) -> bool {
        if self.state.owner[slot.i()] != id {
            return false;
        }
        let mut dirty = false;
        if self.state.phase == Phase::Running
            && let Some(img) = self.hw.snapshot(slot, false)
            && matches!(img.state(), BOUND | FIN)
            && self.owns(id, slot, &img)
        {
            self.hw.header(slot.raw(), img.0[0] & !STATE);
            dirty = true;
        }
        self.forget(slot);
        dirty
    }
    fn revoke(&mut self, id: u32) {
        let mut dirty = false;
        while let Some(slot) = self.rows.at(id).and_then(|r| Slot::from_link(r.active)) {
            if self.state.owner[slot.i()] != id {
                break;
            }
            dirty |= self.invalidate(id, slot);
        }
        if dirty {
            self.hw.fence();
            self.hw.flush();
        }
    }
    fn read_mib(&mut self, slot: Slot, track: bool) -> Result<Counters> {
        if let Some((old, delta)) = self.state.serial.finish(&self.hw)? {
            // forget() disarms a timed-out request before software can
            // reuse its slot. Also defend against hardware expiry/reuse.
            let id = self.state.owner[old.i()];
            if let Some(img) = self.hw.snapshot(old, false)
                && matches!(img.state(), BOUND | FIN)
                && self.owns(id, old, &img)
            {
                self.credit(old, id, &img, delta);
            }
        }
        self.state.serial.read(&self.hw, slot, track)
    }

    /// Debugfs and flower share one destructive port, but not one cursor.
    /// Each successful sample contributes to *both* cursors exactly once.
    fn account(&mut self, slot: Slot, img: &Image) -> Counters {
        let id = self.state.owner[slot.i()];
        if id == 0 {
            return Counters::default();
        }
        if !matches!(img.state(), BOUND | FIN) || !self.owns(id, slot, img) {
            self.forget(slot);
            return Counters::default();
        }
        let delta = self.read_mib(slot, true).unwrap_or_default();
        self.credit(slot, id, img, delta)
    }
    fn credit(&mut self, slot: Slot, id: u32, img: &Image, delta: Counters) -> Counters {
        let s = self.hw.soc();
        let Some(row) = self.rows.at_mut(id) else {
            return Counters::default();
        };
        row.since_tc.add(delta);
        let stamp = (img.0[0] & s.ts()) as u16;
        if row.image.bridge(s) {
            let now = self.hw.now();
            if s.age(now, u32::from(stamp)) < s.age(now, u32::from(row.stamp)) {
                row.stamp = stamp;
            }
            if let Some(child) = self.children.at_mut(u32::from(slot.link())) {
                child.total.add(delta);
                return child.total;
            }
        } else {
            row.stamp = stamp;
            row.slot_total.add(delta);
        }
        row.slot_total
    }
    fn stats(&mut self, id: u32) -> Result<Stats> {
        let row = self.rows.at(id).ok_or(ENOENT)?;
        let mut cur = row.active;
        let bridge = row.image.bridge(self.hw.soc());
        if self.state.phase == Phase::Running {
            while let Some(slot) = Slot::from_link(cur) {
                cur = if bridge {
                    self.children.at(u32::from(cur)).map_or(0, |c| c.next)
                } else {
                    0
                };
                if let Some(img) = self.hw.snapshot(slot, false) {
                    self.account(slot, &img);
                }
            }
        }
        let row = self.rows.at_mut(id).ok_or(ENOENT)?;
        let idle = if self.state.phase == Phase::Running {
            self.hw.soc().age(self.hw.now(), u32::from(row.stamp))
        } else {
            0
        };
        Ok(Stats {
            delta: core::mem::take(&mut row.since_tc),
            idle,
            reserved: 0,
        })
    }

    pub fn rx(&mut self, slot: Slot, pkt: &Packet<'_>, tick: u16, interval: u16) {
        if self.state.phase != Phase::Running {
            return;
        }
        let last = &mut self.state.checked[slot.i()];
        if tick.wrapping_sub(*last) < interval {
            return;
        }
        *last = tick;
        let s = self.hw.soc();
        let Some(head) = self.hw.snapshot(slot, false) else {
            return;
        };
        if head.state() != UNBOUND || head.0[0] & STATIC != 0 {
            return;
        }
        self.forget(slot);
        let Some(key) = head.key(s) else {
            return;
        };
        if s.kind(key.0[0]) == Some(Kind::Bridge) {
            return;
        }
        let routed = s
            .bucket(&key)
            .filter(|base| slot.raw() >= *base && slot.raw() < *base + u16::from(s.ways))
            .and_then(|_| self.lookup(&key));
        let (id, mut image, child) = if let Some(id) = routed {
            let Some(r) = self.rows.at(id) else {
                return;
            };
            let Some(image) = r.image.image(s) else {
                return;
            };
            (id, image, false)
        } else {
            if self.state.bridges == 0 {
                return;
            }
            let Some(mac) = pkt.key(s) else {
                return;
            };
            let Some(id) = self.lookup(&mac) else {
                return;
            };
            let Some(parent) = self.rows.at(id) else {
                return;
            };
            let Some(learned) = self.hw.snapshot(slot, true) else {
                return;
            };
            if learned.key(s) != Some(key) || learned.state() != UNBOUND {
                return;
            }
            let Some(img) = learned.bridge_child(s, &parent.image) else {
                return;
            };
            (id, img, true)
        };
        let now = self.hw.now();
        if image.stamp(s, now).is_none() {
            return;
        }
        // Drain a previous generation before publishing the BIND bit.
        // On timeout leave software forwarding active for this packet.
        if self.read_mib(slot, false).is_err() {
            return;
        }
        let Some(check) = self.hw.snapshot(slot, false) else {
            return;
        };
        if check.state() != UNBOUND || check.key(s) != Some(key) || check.0[0] & STATIC != 0 {
            return;
        }
        let Some(row) = self.rows.at(id) else {
            return;
        };
        let first = row.active;
        if child {
            let info = Child {
                key,
                prev: 0,
                next: first,
                total: Counters::default(),
            };
            if self.children.insert_at(slot, &info).is_err() {
                return;
            }
            if let Some(next) = self.children.at_mut(u32::from(first)) {
                next.prev = slot.link();
            }
        } else if let Some(previous) = Slot::from_link(first) {
            // Moving one tuple to another way must not leave the old rule
            // live, even when both ways are in the same four-way set.
            if let Some(old) = self.hw.snapshot(previous, false) {
                self.account(previous, &old);
            }
            if self.invalidate(id, previous) {
                self.hw.fence();
            }
        }
        let Some(row) = self.rows.at_mut(id) else {
            return;
        };
        row.active = slot.link();
        if !child {
            row.stamp = (now & s.ts()) as u16;
        }
        self.state.owner[slot.i()] = id;
        self.hw.publish(slot, &image);
        self.hw.flush();
    }
    pub fn debug(&mut self, slot: Slot, only_bound: bool) -> Option<(Image, Counters)> {
        if self.state.phase != Phase::Running {
            return None;
        }
        let img = self.hw.snapshot(slot, true)?;
        if img.state() == crate::wire::INVALID || (only_bound && img.state() != BOUND) {
            return None;
        }
        let counts = self.account(slot, &img);
        Some((img, counts))
    }
}

/// TC serializes all cookie mutations per Ethernet device. RX and debugfs
/// never take the sleeping lock and never call WED under an engine lock.
pub fn command(req: &Request<'_>, cmd: u32, cookie: u64, fallback: i32) -> Result<()> {
    if !matches!(cmd, 0..=2) {
        return Err(EOPNOTSUPP);
    }
    let s = req.soc()?;
    for i in 0..s.engines {
        let Some(mut dev) = req.device(i) else {
            continue;
        };
        let found = dev.with(|l| {
            let cursor = l.cookie(cookie)?;
            let id = cursor.id;
            Some(match cmd {
                0 => Err(EEXIST),
                1 => {
                    l.revoke(id);
                    l.unlink(cursor).map(|wed| (wed, None)).ok_or(ENOENT)
                }
                _ => l.stats(id).map(|stats| (-1, Some(stats))),
            })
        });
        if let Some(result) = found {
            let (wed, stats) = result?;
            Wed::release(wed);
            if let Some(stats) = stats {
                req.report(stats);
            }
            return Ok(());
        }
    }
    if cmd != 0 {
        return Err(ENOENT);
    }
    let plan = classifier::compile(req, s, fallback)?;
    let mut device = req.device(plan.engine).ok_or(ENODEV)?;
    let key = plan.image.key(s).ok_or(EINVAL)?;
    let lease = Wed::reserve(plan.wed)?;
    let row = Row {
        cookie,
        image: plan.image,
        wed: lease.id(),
        next_cookie: 0,
        pending: Links::default(),
        active: 0,
        stamp: 0,
        since_tc: Counters::default(),
        slot_total: Counters::default(),
    };
    let id = req.prepare(&mut device, &row)?;
    device.with(|l| {
        let result = l.admit(id, cookie, &key);
        if result.is_err() {
            l.rows.take(id);
        }
        result
    })?;
    lease.commit();
    Ok(())
}
