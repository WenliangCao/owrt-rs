// SPDX-License-Identifier: GPL-2.0-only
//! A cookie owns a software rule. A learnt hardware *way*, not an entire
//! hash set, has at most one owner. A bridge may own many independent ways.
//! All links are ids, never retained pointers into the Linux XArrays.
#![forbid(unsafe_code)]
use crate::engine::{Counters, Phase, Serial};
use crate::platform::{
    Arena, Device, Hw, Locked, Observation, Packet, Prepared, Request, Sample, Wed,
};
use crate::wire::{BOUND, FIN, Image, Key, Kind, Soc, Template, UDP, UNBOUND};
use crate::{
    EBUSY, EEXIST, EINVAL, ENODEV, ENOENT, ENTRIES, EOPNOTSUPP, ETIMEDOUT, Result, classifier,
};
use core::sync::atomic::{AtomicU16, Ordering::Relaxed};

// Leave header space rather than touching a 33rd 4 KiB page.
// Multiply-high maps a 32-bit keyed hash to [0, HEADS).
const REGIONS: usize = ENTRIES / 16;
const HEADS: usize = 4096 - REGIONS - 6;
const HASH_C0: u64 = 0x243f_6a88_85a3_08d3;
const HASH_C1: u64 = 0x1319_8a2e_0370_7344;

#[inline(always)]
fn wymix(a: u64, b: u64) -> u64 {
    let m = u128::from(a).wrapping_mul(u128::from(b));
    (m as u64) ^ ((m >> 64) as u64)
}
#[inline(always)]
fn hash_cookie(cookie: u64, salt: [u64; 2]) -> u32 {
    let h = wymix(cookie ^ salt[0], salt[1] ^ HASH_C0);
    (h ^ (h >> 32)) as u32
}
#[inline(always)]
fn hash_words(s: Soc, w: &[u32; 10], salt: [u64; 2]) -> u32 {
    let mut w0 = w[0] & s.identity();
    let h = match s.kind(w0) {
        Some(Kind::Napt | Kind::Route4 | Kind::Dslite) => {
            let a = u64::from(w0) | (u64::from(w[1]) << 32);
            let b = u64::from(w[2]) | (u64::from(w[3]) << 32);
            let m = wymix(a ^ salt[0], b ^ salt[1]);
            wymix(m ^ HASH_C0, (a ^ b) ^ salt[0] ^ HASH_C1)
        }
        Some(Kind::Bridge) => {
            w0 &= !UDP;
            let a = u64::from(w0) | (u64::from(w[1]) << 32);
            let b = u64::from(w[2]) | (u64::from(w[3]) << 32);
            let c = u64::from(w[4] & 0xffff);
            let m = wymix(a ^ salt[0], b ^ salt[1]);
            wymix(m ^ c ^ HASH_C0, (a ^ b ^ c) ^ salt[1] ^ HASH_C1)
        }
        _ => {
            let mut h = wymix(
                (u64::from(w0) | (u64::from(w[1]) << 32)) ^ salt[0],
                (u64::from(w[2]) | (u64::from(w[3]) << 32)) ^ salt[1],
            );
            h = wymix(
                h ^ (u64::from(w[4]) | (u64::from(w[5]) << 32)) ^ salt[0],
                (u64::from(w[6]) | (u64::from(w[7]) << 32)) ^ salt[1],
            );
            wymix(
                h ^ HASH_C0,
                (u64::from(w[8]) | (u64::from(w[9]) << 32)) ^ salt[0] ^ HASH_C1,
            )
        }
    };
    (h ^ (h >> 32)) as u32
}

// A group of 16 slots contains complete 2-, 4- or 8-way sets. The xor
// recovers the only live ID in O(1), including after removal. Collisions
// always fall back to a keyed full-tuple comparison, not a physical list.
#[derive(Clone, Copy)]
struct Region {
    count: u32,
    ids: u32,
}
#[inline(always)]
fn region(slot: u16) -> usize {
    usize::from(slot >> 4) & (REGIONS - 1)
}
#[inline(always)]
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
    #[inline(always)]
    pub fn admit(&self, slot: Slot, tick: u16, interval: u16) -> bool {
        if interval == 0 {
            return true;
        }
        let clock = &self.0[slot.i()];
        let last = clock.load(Relaxed);
        if tick.wrapping_sub(last) >= interval {
            clock.store(tick, Relaxed);
            true
        } else {
            false
        }
    }
    fn clear(&self, slot: Slot) {
        self.0[slot.i()].store(0, Relaxed);
    }
}

/// All-zero bits form the initial, down, empty directory. XArray IDs
/// start at 1. Software admission is independent of hardware occupancy.
#[repr(C)]
pub struct State {
    pub salt: [u64; 2],
    owner: [u32; ENTRIES],
    routes: [Region; REGIONS],
    pending: [u32; HEADS],
    cookies: [u32; HEADS],
    pub soc: Soc,
    bridges: u32,
    pub phase: Phase,
    dup_routes: u8,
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
impl Row {
    pub fn set_links(&mut self, next_cookie: u32, prev: u32, next: u32) {
        self.next_cookie = next_cookie;
        self.pending = Links { prev, next };
    }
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
    children: &'a mut Arena<'lock, 1, Child>,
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
    fn invalidate(&mut self, slot: Slot, flush: bool) -> bool {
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
            if let Some(key) = key {
                dirty = self.hw.invalidate(slot, key, flush);
            }
        }
        self.forget(slot);
        dirty
    }

    /// The debug cursor and flower delta share one destructive port.
    /// A matching completion contributes to both exactly once. Return
    /// the next link even when expiring a child or skipping a torn read.
    fn account(&mut self, slot: Slot, read: Read<'_>, now: &mut Option<u32>) -> (Counters, u16) {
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
        let (ib1, delta) = match read {
            Read::Port => {
                let want_now = now.is_none();
                match self
                    .hw
                    .sample(slot, key, !self.state.serial.pending(), want_now)
                {
                    Sample::Changed => return (Counters::default(), next),
                    Sample::Stale => {
                        self.forget(slot);
                        return (Counters::default(), next);
                    }
                    Sample::Live {
                        ib1,
                        counts,
                        timed_out,
                        now: sampled_now,
                    } => {
                        if want_now {
                            *now = Some(sampled_now);
                        }
                        if timed_out {
                            self.state.serial = Serial::Pending(slot);
                        }
                        (ib1, counts)
                    }
                }
            }
            Read::Debug(img) => {
                if !matches!(img.state(), BOUND | FIN) || !img.matches(s, key) {
                    self.forget(slot);
                    return (Counters::default(), next);
                }
                let delta = self
                    .state
                    .serial
                    .read(self.hw, slot, true)
                    .unwrap_or_default();
                (img.0[0], delta)
            }
            Read::Late(counts) => match self.hw.compare(slot, key) {
                Observation::Changed => return (Counters::default(), next),
                Observation::Stale => {
                    self.forget(slot);
                    return (Counters::default(), next);
                }
                Observation::Live(ib1) => (ib1, counts),
            },
        };
        self.row.since_tc.add(delta);
        let stamp = (ib1 & s.ts()) as u16;
        let total = if let Some(c) = child {
            let t = *now.get_or_insert_with(|| self.hw.now());
            if s.age(t, u32::from(stamp)) < s.age(t, u32::from(self.row.stamp)) {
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
    #[inline(always)]
    fn stats(&mut self, from: Option<Slot>, left: u16) -> Reply {
        let s = self.hw.soc();
        if self.row.image.bridge(s) {
            return self.stats_bridge(from, left);
        }
        if self.state.phase != Phase::Running {
            return Reply::Report(Stats {
                delta: core::mem::take(&mut self.row.since_tc),
                idle: 0,
                reserved: 0,
            });
        }
        if let Some(slot) = Slot::from_link(self.row.active) {
            return self.stats_route_active(slot);
        }
        Reply::Report(Stats {
            delta: core::mem::take(&mut self.row.since_tc),
            idle: s.age(self.hw.now(), u32::from(self.row.stamp)),
            reserved: 0,
        })
    }

    #[inline(always)]
    fn stats_route_active(&mut self, slot: Slot) -> Reply {
        let s = self.hw.soc();
        let idle = if self.state.owner[slot.i()] == self.id {
            let read_mib = !self.state.serial.pending();
            match self.hw.sample(slot, self.row.image.words(), read_mib, true) {
                Sample::Live {
                    ib1,
                    counts,
                    timed_out,
                    now,
                } => {
                    if timed_out {
                        self.state.serial = Serial::Pending(slot);
                    } else {
                        self.row.since_tc.add(counts);
                        self.row.slot_total.add(counts);
                    }
                    self.row.stamp = (ib1 & s.ts()) as u16;
                    s.age(now, u32::from(self.row.stamp))
                }
                Sample::Changed => s.age(self.hw.now(), u32::from(self.row.stamp)),
                Sample::Stale => {
                    self.forget(slot);
                    s.age(self.hw.now(), u32::from(self.row.stamp))
                }
            }
        } else {
            s.age(self.hw.now(), u32::from(self.row.stamp))
        };
        Reply::Report(Stats {
            delta: core::mem::take(&mut self.row.since_tc),
            idle,
            reserved: 0,
        })
    }

    #[inline(never)]
    fn stats_bridge(&mut self, from: Option<Slot>, mut left: u16) -> Reply {
        let mut cursor = from.or_else(|| Slot::from_link(self.row.active));
        let running = self.state.phase == Phase::Running;
        let s = self.hw.soc();
        let mut now = None;
        if running {
            // Release BH between batches. RX can expire/reuse a link;
            // we verify ownership per slot. Even a reinserted same-slot
            // child cannot extend this pass beyond a full table.
            for _ in 0..16 {
                let Some(slot) = cursor else {
                    break;
                };
                if left == 0 || self.state.serial.pending() {
                    break;
                }
                if self.state.owner[slot.i()] != self.id {
                    cursor = None;
                    break;
                }
                let Some(child) = self.children.at_mut(u32::from(slot.link())) else {
                    cursor = None;
                    break;
                };
                let next = child.next;
                match self.hw.sample(slot, &child.key.0, true, false) {
                    Sample::Live {
                        ib1,
                        counts,
                        timed_out,
                        ..
                    } => {
                        let stamp = (ib1 & s.ts()) as u16;
                        if timed_out {
                            self.state.serial = Serial::Pending(slot);
                        } else {
                            self.row.since_tc.add(counts);
                            child.total.add(counts);
                        }
                        let t = *now.get_or_insert_with(|| self.hw.now());
                        if s.age(t, u32::from(stamp)) < s.age(t, u32::from(self.row.stamp)) {
                            self.row.stamp = stamp;
                        }
                    }
                    Sample::Changed => {}
                    Sample::Stale => {
                        self.forget(slot);
                    }
                }
                cursor = Slot::from_link(next);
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
            let t = now.unwrap_or_else(|| self.hw.now());
            s.age(t, u32::from(self.row.stamp))
        } else {
            0
        };
        Reply::Report(Stats {
            delta: core::mem::take(&mut self.row.since_tc),
            idle,
            reserved: 0,
        })
    }
    #[inline(always)]
    fn revoke_active(&mut self) -> bool {
        let k = self.hw.soc().kind(self.row.image.words()[0]);
        if k == Some(Kind::Bridge) {
            return self.revoke_bridge();
        }
        self.revoke_route_only(k)
    }
    #[inline(always)]
    fn revoke_route_only(&mut self, k: Option<Kind>) -> bool {
        if let Some(slot) = Slot::from_link(self.row.active)
            && self.state.owner[slot.i()] == self.id
        {
            if self.state.phase == Phase::Running
                && let Some(k) = k
            {
                self.hw
                    .invalidate_kind(slot, k, self.row.image.words(), true);
            }
            self.state.serial.cancel(slot);
            self.state.owner[slot.i()] = 0;
            self.row.active = 0;
            self.row.slot_total = Counters::default();
        }
        self.row.active != 0
    }
    #[inline(never)]
    fn revoke_bridge(&mut self) -> bool {
        let mut dirty = false;
        for _ in 0..64 {
            let Some(slot) = Slot::from_link(self.row.active) else {
                break;
            };
            if self.state.owner[slot.i()] != self.id {
                break;
            }
            dirty |= self.invalidate(slot, false);
        }
        if dirty {
            self.hw.fence();
            self.hw.flush();
        }
        self.row.active != 0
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
    #[inline(always)]
    fn cookie_bucket(&self, cookie: u64) -> usize {
        bucket(hash_cookie(cookie, self.state.salt))
    }
    #[inline(always)]
    fn pending_bucket_words(&self, words: &[u32; 10]) -> usize {
        bucket(hash_words(self.hw.soc(), words, self.state.salt))
    }
    #[inline(always)]
    fn pending_bucket(&self, k: &Key) -> usize {
        self.pending_bucket_words(&k.0)
    }
    fn finish_unlink(
        &mut self,
        cookie: Cookie,
        next_cookie: u32,
        links: Links,
        p_bucket: usize,
        base: Option<u16>,
        wed: i32,
    ) -> Option<i32> {
        self.rows.erase_free(cookie.id);
        if cookie.prev == 0 {
            *self.state.cookies.get_mut(cookie.bucket)? = next_cookie;
        } else {
            self.rows.at_mut(cookie.prev)?.next_cookie = next_cookie;
        }
        self.unindex_bucket(cookie.id, links, p_bucket);
        if let Some(base) = base {
            let group = &mut self.state.routes[region(base)];
            group.count -= 1;
            group.ids ^= cookie.id;
        } else {
            self.state.bridges -= 1;
        }
        Some(wed)
    }
    #[inline(always)]
    fn has_cookie(&self, cookie: u64) -> bool {
        let bucket = self.cookie_bucket(cookie);
        let mut id = self.state.cookies[bucket];
        while let Some(row) = self.rows.at(id) {
            if row.cookie == cookie {
                return true;
            }
            id = row.next_cookie;
        }
        false
    }
    #[inline(always)]
    fn dispatch_stats(&mut self, cookie: u64) -> Option<Reply> {
        if self.state.serial.pending() {
            self.settle();
        }
        let bucket = self.cookie_bucket(cookie);
        let mut id = self.state.cookies[bucket];
        while let Some(row) = self.rows.at_mut(id) {
            if row.cookie != cookie {
                id = row.next_cookie;
                continue;
            }
            return Some(
                Binding {
                    id,
                    row,
                    state: self.state,
                    children: &mut self.children,
                    hw: &self.hw,
                }
                .stats(None, ENTRIES as u16),
            );
        }
        None
    }
    #[inline(always)]
    fn dispatch_destroy(&mut self, cookie: u64) -> Option<Result<Reply>> {
        let bucket = self.cookie_bucket(cookie);
        let mut id = self.state.cookies[bucket];
        let mut prev = 0;
        let s = self.hw.soc();
        let salt = self.state.salt;
        while let Some(row) = self.rows.at_mut(id) {
            if row.cookie != cookie {
                prev = id;
                id = row.next_cookie;
                continue;
            }
            let k = s.kind(row.image.words()[0]);
            let more = if row.active != 0 {
                let mut b = Binding {
                    id,
                    row,
                    state: self.state,
                    children: &mut self.children,
                    hw: &self.hw,
                };
                if k == Some(Kind::Bridge) {
                    b.revoke_bridge()
                } else {
                    b.revoke_route_only(k)
                }
            } else {
                false
            };
            let links = row.pending;
            let p_bucket = if links.prev != id {
                self::bucket(hash_words(s, row.image.words(), salt))
            } else {
                0
            };
            return Some(if more {
                row.pending = Links { prev: id, next: 0 };
                self.unindex_bucket(id, links, p_bucket);
                Ok(Reply::Drain(Cookie { id, prev, bucket }))
            } else {
                let next_cookie = row.next_cookie;
                let wed = row.wed;
                let base = k.and_then(|k| s.bucket_kind(k, row.image.words()));
                self.finish_unlink(
                    Cookie { id, prev, bucket },
                    next_cookie,
                    links,
                    p_bucket,
                    base,
                    wed,
                )
                .map(Reply::Destroyed)
                .ok_or(ENOENT)
            });
        }
        None
    }
    fn lookup_words(&self, words: &[u32; 10]) -> Option<(u32, &Row)> {
        let mut i = self.state.pending[self.pending_bucket_words(words)];
        let s = self.hw.soc();
        while let Some(r) = self.rows.at(i) {
            if r.image.matches_words(s, words) {
                return Some((i, r));
            }
            i = r.pending.next;
        }
        None
    }
    fn lookup(&self, k: &Key) -> Option<(u32, &Row)> {
        self.lookup_words(&k.0)
    }
    fn unindex_bucket(&mut self, id: u32, links: Links, b: usize) {
        if links.prev == id {
            return;
        }
        if links.prev == 0 {
            if let Some(slot) = self.state.pending.get_mut(b) {
                *slot = links.next;
            }
        } else if let Some(r) = self.rows.at_mut(links.prev) {
            r.pending.next = links.next;
        }
        if let Some(r) = self.rows.at_mut(links.next) {
            r.pending.prev = links.prev;
        }
    }
    fn detach(&mut self, id: u32, b: usize) {
        if let Some(r) = self.rows.at_mut(id) {
            let links = core::mem::replace(&mut r.pending, Links { prev: id, next: 0 });
            self.unindex_bucket(id, links, b);
        }
    }
    fn unlink(&mut self, cookie: Cookie) -> Option<i32> {
        // The TC mutex pins both the predecessor and the victim. RX
        // cannot publish or remove a software rule.
        let id = cookie.id;
        let s = self.hw.soc();
        let salt = self.state.salt;
        let (next_cookie, links, wed, base, p_bucket) = {
            let row = self.rows.at(id)?;
            let w = row.image.words();
            let links = row.pending;
            (
                row.next_cookie,
                links,
                row.wed,
                s.bucket_words(w),
                if links.prev != id {
                    bucket(hash_words(s, w, salt))
                } else {
                    0
                },
            )
        };
        self.finish_unlink(cookie, next_cookie, links, p_bucket, base, wed)
    }
    fn index_bucket(&mut self, id: u32, b: usize) -> Result<()> {
        let head = *self.state.pending.get(b).ok_or(EINVAL)?;
        let row = self.rows.at_mut(id).ok_or(ENOENT)?;
        row.pending = Links {
            prev: 0,
            next: head,
        };
        if let Some(next) = self.rows.at_mut(head) {
            next.pending.prev = id;
        }
        if let Some(slot) = self.state.pending.get_mut(b) {
            *slot = id;
        }
        Ok(())
    }
    #[inline(always)]
    fn admit(
        &mut self,
        prepared: &mut Prepared<'_>,
        cookie: u64,
        k: Kind,
        words: &[u32; 10],
    ) -> Result<Option<u32>> {
        if self.state.phase == Phase::Removed {
            return Err(ENODEV);
        }
        if self.state.phase == Phase::Stuck {
            return Err(EBUSY);
        }
        let id = prepared.id();
        let s = self.hw.soc();
        let salt = self.state.salt;
        let base = s.bucket_kind(k, words);
        let c = self.cookie_bucket(cookie);
        // No keyed list for the first route in an empty region. Promote
        // it once on collision. A sole survivor after deletion can stay
        // in the keyed index: its direct ID is still the region XOR.
        let (old, index) = if let Some(base) = base {
            let group = self.state.routes[region(base)];
            if group.count == 1 {
                let r = self.rows.at(group.ids).ok_or(ENOENT)?;
                if r.image.matches_words(s, words) {
                    self.state.dup_routes = 1;
                }
                if r.pending.prev == group.ids {
                    let b = bucket(hash_words(s, r.image.words(), salt));
                    self.index_bucket(group.ids, b)?;
                }
            }
            (None, group.count != 0)
        } else {
            // Only bridges replace by key. Destroying the old cookie
            // must not remove or resurrect the replacement.
            (self.lookup_words(words).map(|(id, _)| id), true)
        };
        let p_bucket = if index {
            Some(self.pending_bucket_words(words))
        } else {
            None
        };
        let head = p_bucket
            .and_then(|b| self.state.pending.get(b).copied())
            .unwrap_or(0);
        if base.is_some() && head != 0 && self.state.dup_routes == 0 {
            let mut cur = head;
            while let Some(r) = self.rows.at(cur) {
                if r.image.matches_words(s, words) {
                    self.state.dup_routes = 1;
                    break;
                }
                cur = r.pending.next;
            }
        }
        let next_cookie = self.state.cookies[c];
        if let Some(b) = p_bucket {
            prepared.set_links(next_cookie, 0, head);
            if let Some(next) = self.rows.at_mut(head) {
                next.pending.prev = id;
            }
            if let Some(slot) = self.state.pending.get_mut(b) {
                *slot = id;
            }
        } else {
            prepared.set_links(next_cookie, id, 0);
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
            self.detach(
                old,
                p_bucket.unwrap_or_else(|| self.pending_bucket_words(words)),
            );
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
        owner.revoke_active()
    }

    fn destroy(&mut self, cookie: Cookie, first: bool) -> Result<Reply> {
        let id = cookie.id;
        if self.revoke(id) {
            if first {
                let row = self.rows.at(id).ok_or(ENOENT)?;
                let b = self.pending_bucket_words(row.image.words());
                self.detach(id, b);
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
                let mut now = None;
                owner.account(slot, Read::Late(delta), &mut now);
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
        let Some((key, now)) = self.hw.unbound(slot) else {
            return;
        };
        self.rx_bind(slot, pkt, group, &key, now);
    }

    #[inline(never)]
    fn rx_bind(&mut self, slot: Slot, pkt: &Packet<'_>, group: Region, key: &Key, now: u32) {
        let s = self.hw.soc();
        let Some(k) = s.kind(key.0[0]) else {
            return;
        };
        let old_owner = self.state.owner[slot.i()];
        // Fast path: relearning the exact routed rule already owning this slot
        // with no pending serial drain skips bucket hashing, forget() and lookup().
        // A live routed owner with active == slot.link() was already validated in
        // this slot's bucket when bound, so matching key guarantees bucket validity.
        if group.count != 0
            && old_owner != 0
            && !self.state.serial.pending()
            && k != Kind::Bridge
            && let Some(row) = self.rows.at_mut(old_owner)
        {
            let newest = self.state.dup_routes == 0
                || (group.count == 1 && group.ids == old_owner)
                || row.pending.prev == 0;
            if newest && row.active == slot.link() && row.image.matches_kind(s, k, &key.0) {
                self.state.owner[slot.i()] = 0;
                row.active = 0;
                row.slot_total = Counters::default();
                let rc = if matches!(k, Kind::Napt | Kind::Route4) && s.version != 3 {
                    let img = row.image.build_v2_napt(s, now);
                    self.hw.commit_napt_v2(slot, key, &img)
                } else {
                    let Some(img) = row.image.build_image_kind(s, k, now) else {
                        return;
                    };
                    self.hw.commit_kind(slot, k, key, &img)
                };
                match rc {
                    Ok(()) => {
                        row.stamp = (now & s.ts()) as u16;
                        row.active = slot.link();
                        self.state.owner[slot.i()] = old_owner;
                    }
                    Err(e) if e == ETIMEDOUT => {
                        self.state.serial = Serial::Drain;
                    }
                    Err(_) => {}
                }
                return;
            }
        }
        if old_owner != 0 {
            self.forget(slot);
        }
        let valid_bucket = s
            .bucket_kind(k, &key.0)
            .is_some_and(|base| slot.raw().wrapping_sub(base) < u16::from(s.ways));
        if valid_bucket && group.count != 0 {
            let mut id = if group.count == 1 {
                group.ids
            } else {
                self.state.pending[self.pending_bucket(key)]
            };
            let mut matched = None;
            while let Some(row) = self.rows.at_mut(id) {
                if row.image.matches_kind(s, k, &key.0) {
                    // Fast routed bind when this rule has no other active slot and no
                    // timed-out serial read to settle: single commit FFI + single Row borrow.
                    if row.active == 0 && !self.state.serial.pending() {
                        let rc = if matches!(k, Kind::Napt | Kind::Route4) && s.version != 3 {
                            let img = row.image.build_v2_napt(s, now);
                            self.hw.commit_napt_v2(slot, key, &img)
                        } else {
                            let Some(img) = row.image.build_image_kind(s, k, now) else {
                                return;
                            };
                            self.hw.commit_kind(slot, k, key, &img)
                        };
                        match rc {
                            Ok(()) => {
                                row.stamp = (now & s.ts()) as u16;
                                row.active = slot.link();
                                self.state.owner[slot.i()] = id;
                            }
                            Err(e) if e == ETIMEDOUT => {
                                self.state.serial = Serial::Drain;
                            }
                            Err(_) => {}
                        }
                        return;
                    }
                    let Some(image) = row.image.build_image_kind(s, k, now) else {
                        return;
                    };
                    matched = Some((id, image));
                    break;
                }
                if group.count == 1 {
                    break;
                }
                id = row.pending.next;
            }
            if let Some((id, image)) = matched {
                self.rx_move(slot, id, key, &image, now);
                return;
            }
        }
        if self.state.bridges == 0 {
            return;
        }
        self.rx_bridge(slot, pkt, key, now);
    }

    #[inline(never)]
    #[cold]
    fn rx_move(&mut self, slot: Slot, id: u32, key: &Key, image: &Image, now: u32) {
        let s = self.hw.soc();
        self.settle();
        if self.state.serial.read(&self.hw, slot, false).is_err() {
            return;
        }
        let Some(mut owner) = self.binding(id) else {
            return;
        };
        let mut invalidated = false;
        if let Some(previous) = Slot::from_link(owner.row.active) {
            // Moving one tuple to another way must not leave the old rule
            // live, even when both ways are in the same four-way set.
            let mut cached_now = Some(now);
            owner.account(previous, Read::Port, &mut cached_now);
            invalidated = owner.invalidate(previous, false);
            if invalidated {
                owner.hw.fence();
            }
        }
        if !owner.hw.revalidate(slot, key) {
            if invalidated {
                owner.hw.flush();
            }
            return;
        }
        owner.row.stamp = (now & s.ts()) as u16;
        owner.row.active = slot.link();
        owner.state.owner[slot.i()] = id;
        self.hw.publish_and_flush(slot, image);
    }

    #[inline(never)]
    #[cold]
    fn rx_bridge(&mut self, slot: Slot, pkt: &Packet<'_>, key: &Key, now: u32) {
        let s = self.hw.soc();
        let Some(mac) = pkt.key(s) else {
            return;
        };
        let Some((id, parent)) = self.lookup(&mac) else {
            return;
        };
        let Some(learned) = self.hw.snapshot(slot) else {
            return;
        };
        if learned.key(s) != Some(*key) || learned.state() != UNBOUND {
            return;
        }
        let Some(mut image) = learned.bridge_child(s, &parent.image) else {
            return;
        };
        if image.stamp(s, now).is_none() {
            return;
        }
        // Drain a previous generation before publishing the BIND bit.
        // On timeout leave software forwarding active for this packet.
        self.settle();
        if self.state.serial.read(&self.hw, slot, false).is_err() {
            return;
        }
        let Some(owner) = self.binding(id) else {
            return;
        };
        let first = owner.row.active;
        let info = Child {
            key: *key,
            prev: 0,
            next: first,
            total: Counters::default(),
        };
        if owner.children.insert_at(slot, &info).is_err() {
            return;
        }
        // Check the complete key *after* allocation and any serial wait.
        // Never publish over a different, STATIC or torn hardware entry.
        if !owner.hw.revalidate(slot, key) {
            owner.children.erase_free(u32::from(slot.link()));
            return;
        }
        if let Some(next) = owner.children.at_mut(u32::from(first)) {
            next.prev = slot.link();
        }
        owner.row.active = slot.link();
        owner.state.owner[slot.i()] = id;
        self.hw.publish_and_flush(slot, &image);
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
            .map(|mut owner| {
                let mut now = None;
                owner.account(slot, Read::Debug(&img), &mut now).0
            })
            .unwrap_or_default();
        Some((img, counts))
    }
}

/// TC serializes all cookie mutations per Ethernet device. RX and debugfs
/// never take the sleeping lock and never call WED under an engine lock.
pub fn command(req: &Request<'_>, cmd_flags: u32, cookie: u64, fallback: i32) -> Result<()> {
    let cmd = cmd_flags & 0xff;
    let dev0_pop = cmd_flags & (1 << 8) != 0;
    match cmd {
        2 => {
            if dev0_pop
                && let Some(mut dev0) = req.dev0()
                && let Some(reply) = dev0.with(|l| l.dispatch_stats(cookie))
            {
                return match reply {
                    Reply::Report(stats) => {
                        req.report(stats);
                        Ok(())
                    }
                    other => finish_reply(req, &mut dev0, other),
                };
            }
            command_stats_other(req, cookie)
        }
        1 => command_destroy(req, dev0_pop, cookie),
        0 => command_replace(req, dev0_pop, cmd_flags & (1 << 9) != 0, cookie, fallback),
        _ => Err(EOPNOTSUPP),
    }
}

#[inline(never)]
#[cold]
fn command_stats_other(req: &Request<'_>, cookie: u64) -> Result<()> {
    for i in 1..3u8 {
        let Some(mut dev) = req.device(i, true) else {
            continue;
        };
        if let Some(reply) = dev.with(|l| l.dispatch_stats(cookie)) {
            return finish_reply(req, &mut dev, reply);
        }
    }
    Err(ENOENT)
}

#[inline(never)]
fn command_destroy(req: &Request<'_>, dev0_pop: bool, cookie: u64) -> Result<()> {
    if dev0_pop
        && let Some(mut dev0) = req.dev0()
        && let Some(result) = dev0.with(|l| l.dispatch_destroy(cookie))
    {
        return match result? {
            Reply::Destroyed(wed) => {
                Wed::release(wed);
                Ok(())
            }
            other => finish_reply(req, &mut dev0, other),
        };
    }
    for i in 1..3u8 {
        let Some(mut dev) = req.device(i, true) else {
            continue;
        };
        if let Some(result) = dev.with(|l| l.dispatch_destroy(cookie)) {
            return finish_reply(req, &mut dev, result?);
        }
    }
    Err(ENOENT)
}

#[inline(never)]
fn finish_reply(req: &Request<'_>, dev: &mut Device<'_>, mut reply: Reply) -> Result<()> {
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

#[inline(never)]
fn command_replace(
    req: &Request<'_>,
    dev0_pop: bool,
    other_pop: bool,
    cookie: u64,
    fallback: i32,
) -> Result<()> {
    if dev0_pop
        && let Some(mut dev0) = req.dev0()
        && dev0.with(|l| l.has_cookie(cookie))
    {
        return Err(EEXIST);
    }
    if other_pop {
        for i in 1..3u8 {
            let Some(mut dev) = req.device(i, true) else {
                continue;
            };
            if dev.with(|l| l.has_cookie(cookie)) {
                return Err(EEXIST);
            }
        }
    }
    let dev0 = req.dev0().ok_or(ENODEV)?;
    let s = dev0.hw().soc();
    let mut row = Row {
        cookie,
        image: Template::default(),
        wed: -1,
        next_cookie: 0,
        pending: Links::default(),
        active: 0,
        stamp: 0,
        since_tc: Counters::default(),
        slot_total: Counters::default(),
    };
    let (k, engine, wed) = classifier::compile_into(req, s, fallback, &mut row.image)?;
    let mut device = if engine == 0 {
        dev0
    } else {
        req.device(engine, false).ok_or(ENODEV)?
    };
    let lease = Wed::reserve(wed)?;
    row.wed = lease.id();
    let mut prepared = req.prepare(&mut device, &row)?;
    let words = row.image.words();
    let old = device.with(|l| {
        let result = l.admit(&mut prepared, cookie, k, words);
        if result.is_err() {
            l.rows.erase_free(prepared.id());
        }
        result
    })?;
    lease.commit();
    if let Some(old) = old {
        while device.with(|l| l.revoke(old)) {}
    }
    Ok(())
}
