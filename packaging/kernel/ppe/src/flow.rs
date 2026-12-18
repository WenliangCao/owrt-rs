// SPDX-License-Identifier: GPL-2.0-only
//! A cookie owns a software rule. A learnt hardware *way*, not an entire
//! hash set, has at most one owner. A bridge may own many independent ways.
//! All links are ids, never retained pointers into the Linux XArrays.
#![forbid(unsafe_code)]
use crate::engine::{Counters, Phase, Serial};
use crate::platform::{Arena, Device, Hw, Locked, Observation, Packet, Request, Wed};
use crate::wire::{BOUND, FIN, Image, Key, STATE, Template, UNBOUND};
use crate::{EBUSY, EEXIST, EINVAL, ENODEV, ENOENT, ENTRIES, EOPNOTSUPP, Result, classifier};
use core::sync::atomic::{AtomicU16, Ordering::Relaxed};

// Leave 16 bytes for header fields rather than touching a 33rd 4 KiB
// page. Multiply-high maps a 32-bit keyed hash to [0, HEADS).
const REGIONS: usize = ENTRIES / 16;
const HEADS: usize = 4096 - REGIONS - 2;

// A group of 16 slots contains complete 2-, 4- or 8-way sets. The xor
// recovers the only live ID in O(1), including after removal. Collisions
// always fall back to a keyed full-tuple comparison, not a physical list.
#[derive(Clone, Copy)]
struct Region {
    count: u32,
    ids: u32,
}
fn region(slot: u16) -> usize {
    usize::from(slot >> 4) & (REGIONS - 1)
}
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

/// Admission is not ownership. A relaxed clock only decides whether an
/// RX attempt should take the engine lock. No DMA or directory access is
/// permitted based on it. A competing winner makes this attempt redundant.
pub struct Pace([AtomicU16; ENTRIES]);
impl Pace {
    pub fn admit(&self, slot: Slot, tick: u16, interval: u16) -> bool {
        let clock = &self.0[slot.i()];
        let last = clock.load(Relaxed);
        tick.wrapping_sub(last) >= interval
            && clock.compare_exchange(last, tick, Relaxed, Relaxed).is_ok()
    }
    fn clear(&self, slot: Slot) {
        self.0[slot.i()].store(0, Relaxed);
    }
}

/// All-zero bits form the initial, down, empty directory. XArray IDs
/// start at 1. Software admission is independent of hardware occupancy.
#[repr(C)]
pub struct State {
    owner: [u32; ENTRIES],
    routes: [Region; REGIONS],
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
                    l.pace.clear(slot);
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

/// Resolve each stable row only once per batch under the engine lock.
struct Binding<'a, 'lock> {
    id: u32,
    row: &'a mut Row,
    children: &'a mut Arena<'lock, Child>,
    state: &'a mut State,
    hw: &'a Hw<'lock>,
}
enum Read<'a> {
    Port,
    Debug(&'a Image),
    Late(Counters),
}
enum Reply {
    Destroyed(i32),
    Drain(Cookie),
    Report(Stats),
    More { id: u32, next: Slot, left: u16 },
}
impl Binding<'_, '_> {
    fn forget(&mut self, slot: Slot) {
        self.state.serial.cancel(slot);
        self.state.owner[slot.i()] = 0;
        if !self.row.image.bridge(self.hw.soc()) {
            self.row.active = 0;
            self.row.slot_total = Counters::default();
            return;
        }
        let Some(child) = self.children.take(u32::from(slot.link())) else {
            return;
        };
        if child.prev == 0 {
            self.row.active = child.next;
        } else if let Some(p) = self.children.at_mut(u32::from(child.prev)) {
            p.next = child.next;
        }
        if let Some(n) = self.children.at_mut(u32::from(child.next)) {
            n.prev = child.prev;
        }
    }
    fn invalidate(&mut self, slot: Slot) -> bool {
        if self.state.owner[slot.i()] != self.id {
            return false;
        }
        let mut dirty = false;
        if self.state.phase == Phase::Running {
            let key = if self.row.image.bridge(self.hw.soc()) {
                self.children.at(u32::from(slot.link())).map(|c| &c.key.0)
            } else {
                (self.row.active == slot.link()).then(|| self.row.image.words())
            };
            if let Some(key) = key
                && let Observation::Live(ib1) = self.hw.compare(slot, key)
            {
                self.hw.header(slot.raw(), ib1 & !STATE);
                dirty = true;
            }
        }
        self.forget(slot);
        dirty
    }

    /// The debug cursor and flower delta share one destructive port.
    /// A matching completion contributes to both exactly once. Return
    /// the next link even when expiring a child or skipping a torn read.
    fn account(&mut self, slot: Slot, read: Read<'_>) -> (Counters, u16) {
        if self.state.owner[slot.i()] != self.id {
            return (Counters::default(), 0);
        }
        let s = self.hw.soc();
        let child = if self.row.image.bridge(s) {
            let Some(c) = self.children.at_mut(u32::from(slot.link())) else {
                return (Counters::default(), 0);
            };
            Some(c)
        } else {
            None
        };
        let next = child.as_ref().map_or(0, |c| c.next);
        let key = child
            .as_ref()
            .map_or_else(|| self.row.image.words(), |c| &c.key.0);
        let observation = match read {
            Read::Debug(img) if matches!(img.state(), BOUND | FIN) && img.matches(s, key) => {
                Observation::Live(img.0[0])
            }
            Read::Debug(_) => Observation::Stale,
            _ => self.hw.compare(slot, key),
        };
        let ib1 = match observation {
            Observation::Changed => return (Counters::default(), next),
            Observation::Stale => {
                self.forget(slot);
                return (Counters::default(), next);
            }
            Observation::Live(ib1) => ib1,
        };
        let delta = match read {
            Read::Late(counts) => counts,
            _ => self
                .state
                .serial
                .read(self.hw, slot, true)
                .unwrap_or_default(),
        };
        self.row.since_tc.add(delta);
        let stamp = (ib1 & s.ts()) as u16;
        let total = if let Some(c) = child {
            let now = self.hw.now();
            if s.age(now, u32::from(stamp)) < s.age(now, u32::from(self.row.stamp)) {
                self.row.stamp = stamp;
            }
            &mut c.total
        } else {
            self.row.stamp = stamp;
            &mut self.row.slot_total
        };
        total.add(delta);
        (*total, next)
    }
    fn stats(&mut self, from: Option<Slot>, mut left: u16) -> Reply {
        let mut cursor = from.or_else(|| Slot::from_link(self.row.active));
        let running = self.state.phase == Phase::Running;
        if running {
            // Release BH between batches. RX can expire/reuse a link;
            // account() checks ownership. Even a reinserted same-slot
            // child cannot extend this pass beyond a full table.
            for _ in 0..16 {
                let Some(slot) = cursor else {
                    break;
                };
                if left == 0 || self.state.serial.pending() {
                    break;
                }
                cursor = Slot::from_link(self.account(slot, Read::Port).1);
                left -= 1;
            }
            if left != 0
                && !self.state.serial.pending()
                && let Some(next) = cursor
            {
                return Reply::More {
                    id: self.id,
                    next,
                    left,
                };
            }
        }
        let idle = if running {
            self.hw.soc().age(self.hw.now(), u32::from(self.row.stamp))
        } else {
            0
        };
        Reply::Report(Stats {
            delta: core::mem::take(&mut self.row.since_tc),
            idle,
            reserved: 0,
        })
    }
}

impl<'lock> Locked<'lock> {
    fn binding(&mut self, id: u32) -> Option<Binding<'_, 'lock>> {
        Some(Binding {
            id,
            row: self.rows.at_mut(id)?,
            children: &mut self.children,
            state: self.state,
            hw: &self.hw,
        })
    }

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
    fn dispatch(&mut self, cmd: u32, cookie: u64) -> Option<Result<Reply>> {
        if cmd == 2 {
            self.settle();
        }
        let bucket = self.cookie_bucket(cookie);
        let mut id = self.state.cookies[bucket];
        let mut prev = 0;
        while let Some(row) = self.rows.at_mut(id) {
            if row.cookie != cookie {
                prev = id;
                id = row.next_cookie;
                continue;
            }
            return Some(match cmd {
                0 => Err(EEXIST),
                1 => self.destroy(Cookie { id, prev, bucket }, true),
                _ => Ok(Binding {
                    id,
                    row,
                    state: self.state,
                    children: &mut self.children,
                    hw: &self.hw,
                }
                .stats(None, ENTRIES as u16)),
            });
        }
        None
    }
    fn lookup(&self, k: &Key) -> Option<(u32, &Row)> {
        let mut i = self.state.pending[self.pending_bucket(k)];
        while let Some(r) = self.rows.at(i) {
            if r.image.matches(self.hw.soc(), k) {
                return Some((i, r));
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
        if let Some(base) = self.hw.soc().bucket(&key) {
            let group = &mut self.state.routes[region(base)];
            group.count -= 1;
            group.ids ^= id;
        } else {
            self.state.bridges -= 1;
        }
        Some(row.wed)
    }
    fn index(&mut self, id: u32, key: &Key) -> Result<()> {
        let b = self.pending_bucket(key);
        let head = self.state.pending[b];
        let row = self.rows.at_mut(id).ok_or(ENOENT)?;
        row.pending = Links {
            prev: 0,
            next: head,
        };
        if let Some(next) = self.rows.at_mut(head) {
            next.pending.prev = id;
        }
        self.state.pending[b] = id;
        Ok(())
    }
    fn admit(&mut self, id: u32, cookie: u64, key: &Key) -> Result<Option<u32>> {
        if self.state.phase == Phase::Removed {
            return Err(ENODEV);
        }
        if self.state.phase == Phase::Stuck {
            return Err(EBUSY);
        }
        let base = self.hw.soc().bucket(key);
        let c = self.cookie_bucket(cookie);
        // No keyed list for the first route in an empty region. Promote
        // it once on collision. A sole survivor after deletion can stay
        // in the keyed index: its direct ID is still the region XOR.
        let (old, index) = if let Some(base) = base {
            let group = self.state.routes[region(base)];
            if group.count == 1 {
                let r = self.rows.at(group.ids).ok_or(ENOENT)?;
                if r.pending.prev == group.ids {
                    let k = r.image.key(self.hw.soc()).ok_or(EINVAL)?;
                    self.index(group.ids, &k)?;
                }
            }
            (None, group.count != 0)
        } else {
            // Only bridges replace by key. Destroying the old cookie
            // must not remove or resurrect the replacement.
            (self.lookup(key).map(|(id, _)| id), true)
        };
        let row = self.rows.at_mut(id).ok_or(ENOENT)?;
        row.next_cookie = self.state.cookies[c];
        if index {
            self.index(id, key)?;
        } else {
            row.pending.prev = id;
        }
        self.state.cookies[c] = id;
        if let Some(base) = base {
            let group = &mut self.state.routes[region(base)];
            group.count += 1;
            group.ids ^= id;
        } else {
            self.state.bridges += 1;
        }
        if let Some(old) = old {
            self.detach(old, key);
            return Ok(self.revoke(old).then_some(old));
        }
        Ok(None)
    }
    fn forget(&mut self, slot: Slot) {
        if let Some(mut owner) = self.binding(self.state.owner[slot.i()]) {
            owner.forget(slot);
        }
    }

    // A TC mutex pins each rule across batches. Once its pending link
    // has been cut RX can only *shrink* the old owner's child list. Keep
    // the WED lease until the last batch has invalidated and flushed.
    fn revoke(&mut self, id: u32) -> bool {
        let Some(mut owner) = self.binding(id) else {
            return false;
        };
        let mut dirty = false;
        for _ in 0..64 {
            let Some(slot) = Slot::from_link(owner.row.active) else {
                break;
            };
            if owner.state.owner[slot.i()] != id {
                break;
            }
            dirty |= owner.invalidate(slot);
        }
        if dirty {
            owner.hw.fence();
            owner.hw.flush();
        }
        owner.row.active != 0
    }

    fn destroy(&mut self, cookie: Cookie, first: bool) -> Result<Reply> {
        let id = cookie.id;
        if self.revoke(id) {
            if first {
                let row = self.rows.at(id).ok_or(ENOENT)?;
                let k = row.image.key(self.hw.soc()).ok_or(EINVAL)?;
                self.detach(id, &k);
            }
            Ok(Reply::Drain(cookie))
        } else {
            self.unlink(cookie).map(Reply::Destroyed).ok_or(ENOENT)
        }
    }
    fn settle(&mut self) {
        if !self.state.serial.pending() || self.state.phase != Phase::Running {
            return;
        }
        if let Ok(Some((slot, delta))) = self.state.serial.finish(&self.hw) {
            // Any software reuse disarms pending work in forget(). Check
            // the actual hardware key too, before crediting a late result.
            if let Some(mut owner) = self.binding(self.state.owner[slot.i()]) {
                owner.account(slot, Read::Late(delta));
            }
        }
    }
    fn stats(&mut self, id: u32, next: Slot, left: u16) -> Result<Reply> {
        self.settle();
        Ok(self.binding(id).ok_or(ENOENT)?.stats(Some(next), left))
    }

    pub fn rx(&mut self, slot: Slot, pkt: &Packet<'_>) {
        let group = self.state.routes[region(slot.raw())];
        if self.state.phase != Phase::Running || (group.count == 0 && self.state.bridges == 0) {
            return;
        }
        let s = self.hw.soc();
        let Some(key) = self.hw.unbound(slot) else {
            return;
        };
        self.forget(slot);
        let routed = s
            .bucket(&key)
            .filter(|base| slot.raw() >= *base && slot.raw() < *base + u16::from(s.ways))
            .and_then(|_| match group.count {
                0 => None,
                1 => self
                    .rows
                    .at(group.ids)
                    .filter(|r| r.image.matches(s, &key))
                    .map(|r| (group.ids, r)),
                _ => self.lookup(&key),
            });
        let (id, mut image, child) = if let Some((id, r)) = routed {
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
            let Some((id, parent)) = self.lookup(&mac) else {
                return;
            };
            let Some(learned) = self.hw.snapshot(slot) else {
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
        self.settle();
        if self.state.serial.read(&self.hw, slot, false).is_err() {
            return;
        }
        let Some(mut owner) = self.binding(id) else {
            return;
        };
        let first = owner.row.active;
        let mut invalidated = false;
        if child {
            let info = Child {
                key,
                prev: 0,
                next: first,
                total: Counters::default(),
            };
            if owner.children.insert_at(slot, &info).is_err() {
                return;
            }
        } else if let Some(previous) = Slot::from_link(first) {
            // Moving one tuple to another way must not leave the old rule
            // live, even when both ways are in the same four-way set.
            owner.account(previous, Read::Port);
            invalidated = owner.invalidate(previous);
            if invalidated {
                owner.hw.fence();
            }
        }
        // Check the complete key *after* allocation and any serial wait.
        // Never publish over a different, STATIC or torn hardware entry.
        if !owner.hw.revalidate(slot, &key) {
            if child {
                owner.children.take(u32::from(slot.link()));
            }
            if invalidated {
                owner.hw.flush();
            }
            return;
        }
        if child {
            if let Some(next) = owner.children.at_mut(u32::from(first)) {
                next.prev = slot.link();
            }
        } else {
            owner.row.stamp = (now & s.ts()) as u16;
        }
        owner.row.active = slot.link();
        owner.state.owner[slot.i()] = id;
        self.hw.publish(slot, &image);
        self.hw.flush();
    }
    pub fn debug(&mut self, slot: Slot, only_bound: bool) -> Option<(Image, Counters)> {
        if self.state.phase != Phase::Running {
            return None;
        }
        let img = self.hw.snapshot(slot)?;
        if img.state() == crate::wire::INVALID || (only_bound && img.state() != BOUND) {
            return None;
        }
        self.settle();
        let counts = self
            .binding(self.state.owner[slot.i()])
            .map(|mut owner| owner.account(slot, Read::Debug(&img)).0)
            .unwrap_or_default();
        Some((img, counts))
    }
}

/// TC serializes all cookie mutations per Ethernet device. RX and debugfs
/// never take the sleeping lock and never call WED under an engine lock.
pub fn command(req: &Request<'_>, cmd: u32, cookie: u64, fallback: i32) -> Result<()> {
    if !matches!(cmd, 0..=2) {
        return Err(EOPNOTSUPP);
    }
    // A cookie is global to all three possible engines. Linux discards
    // absent/empty engines before taking a BH lock or hashing a cookie.
    for i in 0..3 {
        let Some(mut dev) = req.device(i, true) else {
            continue;
        };
        let found = dev.with(|l| l.dispatch(cmd, cookie));
        if let Some(result) = found {
            let mut reply = result?;
            loop {
                match reply {
                    Reply::Drain(cursor) => {
                        reply = dev.with(|l| l.destroy(cursor, false))?;
                    }
                    Reply::Destroyed(wed) => {
                        Wed::release(wed);
                        return Ok(());
                    }
                    Reply::Report(stats) => {
                        req.report(stats);
                        return Ok(());
                    }
                    Reply::More { id, next, left } => {
                        reply = dev.with(|l| l.stats(id, next, left))?;
                    }
                }
            }
        }
    }
    if cmd != 0 {
        return Err(ENOENT);
    }
    let s = req.soc()?;
    let plan = classifier::compile(req, s, fallback)?;
    let mut device = req.device(plan.engine, false).ok_or(ENODEV)?;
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
    let old = device.with(|l| {
        let result = l.admit(id, cookie, &key);
        if result.is_err() {
            l.rows.take(id);
        }
        result
    })?;
    lease.commit();
    if let Some(old) = old {
        while device.with(|l| l.revoke(old)) {}
    }
    Ok(())
}
