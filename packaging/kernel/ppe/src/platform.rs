// SPDX-License-Identifier: GPL-2.0-only
//! Sole unsafe boundary. Linux owns cookies' call frames, lock primitives,
//! XArray storage and DMA addresses. No reference into hardware is created.
use crate::classifier::{Action, Match, Output};
use crate::debug::Line;
use crate::engine::{self, Counters, Reg};
use crate::flow::{self, Child, Pace, Row, Slot, State, Stats};
use crate::wire::{BOUND, DOT1Q, FIN, Image, Key, Kind, STATE, STATIC, Soc, UNBOUND};
use crate::{EINVAL, ENOMEM, ENTRIES, ETIMEDOUT, Result};
use core::{ffi::c_void, marker::PhantomData};

type Raw = *mut c_void;
#[repr(C)]
struct Check {
    before: u32,
    after: u32,
    equal: u32,
}
#[repr(C)]
#[derive(Default)]
struct RawSample {
    ib1: u32,
    now: u32,
    mib: [u32; 4],
}
pub enum Observation {
    Changed,
    Stale,
    Live(u32),
}
pub enum Sample {
    Changed,
    Stale,
    Live {
        ib1: u32,
        counts: Counters,
        timed_out: bool,
        now: u32,
    },
}
unsafe extern "C" {
    fn ppe_os_alloc(p: Raw, size: usize, foe: usize, mib: usize) -> i32;
    fn ppe_os_lock(p: Raw) -> Raw;
    fn ppe_os_unlock(p: Raw);
    fn ppe_os_load(p: Raw, children: u32, id: u32) -> Raw;
    fn ppe_os_insert(p: Raw, slot: u32, value: *const c_void, size: usize) -> u32;
    fn ppe_os_prepare(p: Raw, value: *const c_void, size: usize, out_ptr: *mut Raw) -> u32;
    fn ppe_os_take(p: Raw, children: u32, id: u32) -> Raw;
    fn ppe_os_erase_free(p: Raw, children: u32, id: u32);
    fn ppe_os_free(mem: Raw);
    fn ppe_os_salt(p: Raw, out: *mut u64);
    fn ppe_os_soc(p: Raw) -> Soc;
    fn ppe_os_read(p: Raw, reg: u32) -> u32;
    fn ppe_os_write(p: Raw, reg: u32, value: u32);
    fn ppe_os_poll(p: Raw, serial_us: u32) -> i32;
    fn ppe_os_mib(p: Raw, slot: u16, serial_us: u32, read_words: u32, out: *mut u32) -> i32;
    fn ppe_os_flush(p: Raw);
    fn ppe_os_sleep();
    fn ppe_os_now(p: Raw) -> u32;
    fn ppe_os_dma(p: Raw, mib: u32) -> u32;
    fn ppe_os_fence();
    fn ppe_os_clear(p: Raw);
    fn ppe_os_header(p: Raw, slot: u16, value: u32);
    fn ppe_os_ib1(p: Raw, slot: u16) -> u32;
    fn ppe_os_find(p: Raw, start: u16, end: u16, mask: u32) -> u16;
    fn ppe_os_compare(p: Raw, slot: u16, key: *const u32, words: u32) -> Check;
    fn ppe_os_body(p: Raw, slot: u16, out: *mut u32, words: u32) -> u32;
    fn ppe_os_unbound(p: Raw, slot: u16, shift: u32, out: *mut u32, now_out: *mut u32) -> u32;
    fn ppe_os_commit(p: Raw, slot: u16, key: *const u32, words: u32, img: *const Image) -> i32;
    fn ppe_os_sample(p: Raw, slot: u16, key: *const u32, flags: u32, out: *mut RawSample) -> i32;
    fn ppe_os_invalidate(p: Raw, slot: u16, key: *const u32, words: u32, flush: u32) -> i32;
    fn ppe_os_publish(p: Raw, slot: u16, img: *const Image, flush: u32);
    fn ppe_os_mac(skb: Raw, frame: *mut Frame) -> i32;
    fn ppe_os_device(eth: Raw, id: u8, populated: u32) -> Raw;
    fn ppe_os_rule(eth: Raw, cls: Raw, m: *mut Match, actions: *mut Action, max: u32) -> i32;
    fn ppe_os_action(cls: Raw, index: u32, out: *mut Action) -> i32;
    fn ppe_os_path(eth: Raw, cls: Raw, index: u32, dst: *const u8, out: *mut Output) -> i32;
    fn ppe_os_acquire(index: u8) -> i32;
    fn ppe_os_release(lease: i32);
}

fn status(v: i32) -> Result<()> {
    if v < 0 { Err(v) } else { Ok(()) }
}
fn errno(result: Result<()>) -> i32 {
    result.err().unwrap_or(0)
}

/// Constructor private to with(). One distinct, exclusively locked XArray
/// per T. Only POD Row/Child are admitted; neither contains references.
pub struct Arena<'a, const KIND: u32, T> {
    p: Raw,
    _lock: PhantomData<&'a mut T>,
}
impl<const KIND: u32, T> Arena<'_, KIND, T> {
    #[inline(always)]
    pub fn at(&self, id: u32) -> Option<&T> {
        if id == 0 {
            return None;
        }
        // SAFETY: the C map only contains aligned T allocations initialized
        // before insertion. No remove or write can overlap the borrow.
        unsafe { ppe_os_load(self.p, KIND, id).cast::<T>().as_ref() }
    }
    #[inline(always)]
    pub fn at_mut(&mut self, id: u32) -> Option<&mut T> {
        if id == 0 {
            return None;
        }
        // SAFETY: same invariant as at; exclusive Arena borrow and engine
        // lock exclude all other readers, including debugfs and teardown.
        unsafe { ppe_os_load(self.p, KIND, id).cast::<T>().as_mut() }
    }
    pub fn take(&mut self, id: u32) -> Option<T> {
        if id == 0 {
            return None;
        }
        // SAFETY: this erases from our locked array before transferring
        // exclusive ownership. A missing key returns NULL, never ERR_PTR.
        let p = unsafe { ppe_os_take(self.p, KIND, id) };
        if p.is_null() {
            return None;
        }
        // SAFETY: p is an initialized T and not reachable by other readers.
        let v = unsafe { p.cast::<T>().read() };
        // SAFETY: p was allocated by ppe_os_insert, moved out exactly once.
        unsafe {
            ppe_os_free(p);
        }
        Some(v)
    }
    #[inline(always)]
    pub fn erase_free(&mut self, id: u32) {
        if id != 0 {
            // SAFETY: erases from our locked array and frees the allocation
            // without copying T back onto the Rust stack.
            unsafe { ppe_os_erase_free(self.p, KIND, id) }
        }
    }
}
impl Arena<'_, 1, Child> {
    pub fn insert_at(&mut self, slot: Slot, value: &Child) -> Result<()> {
        let index = 1 + u32::from(slot.raw());
        // SAFETY: index cannot be zero. Under the engine lock Linux copies
        // the complete POD child and never replaces an occupied slot.
        let id = unsafe {
            ppe_os_insert(
                self.p,
                index,
                core::ptr::from_ref(value).cast(),
                size_of::<Child>(),
            )
        };
        if id == 0 { Err(ENOMEM) } else { Ok(()) }
    }
}

// The pacing words are accessed concurrently. Never borrow Storage as
// a whole: only the disjoint directory field is exclusive under the lock.
#[repr(C)]
struct Storage {
    pace: Pace,
    state: State,
}

pub struct Locked<'a> {
    pub pace: &'a Pace,
    pub state: &'a mut State,
    pub rows: Arena<'a, 0, Row>,
    pub children: Arena<'a, 1, Child>,
    pub hw: Hw<'a>,
}
pub struct Device<'d> {
    p: Raw,
    _live: PhantomData<&'d c_void>,
}
impl<'d> Device<'d> {
    pub fn hw(&self) -> Hw<'d> {
        // SAFETY: Device is only constructed from a live kernel callback.
        let soc = unsafe { ppe_os_soc(self.p) };
        Hw {
            p: self.p,
            soc,
            _live: PhantomData,
        }
    }
    #[inline(always)]
    pub fn with<R>(&mut self, f: impl for<'lock> FnOnce(&mut Locked<'lock>) -> R) -> R {
        struct Guard(Raw);
        impl Drop for Guard {
            #[inline(always)]
            fn drop(&mut self) {
                // SAFETY: created after a successful lock, no early unlock.
                unsafe { ppe_os_unlock(self.0) }
            }
        }
        // SAFETY: successful probe allocated zero-valid State with page
        // alignment and populated state.soc/salt. Linux pins the allocation
        // until all users are drained; spin_lock_bh excludes competing
        // callbacks, including on this CPU.
        let storage = unsafe { ppe_os_lock(self.p).cast::<Storage>() };
        // SAFETY: the atomic-only pacing field and the locked state have
        // disjoint ranges. Neither borrow escapes the lock callback.
        let (pace, state) = unsafe { (&(*storage).pace, &mut (*storage).state) };
        let hw = Hw {
            p: self.p,
            soc: state.soc,
            _live: PhantomData,
        };
        let _guard = Guard(self.p);
        f(&mut Locked {
            pace,
            state,
            hw,
            rows: Arena {
                p: self.p,
                _lock: PhantomData,
            },
            children: Arena {
                p: self.p,
                _lock: PhantomData,
            },
        })
    }
}
pub struct Hw<'d> {
    p: Raw,
    soc: Soc,
    _live: PhantomData<&'d c_void>,
}
impl Hw<'_> {
    #[inline(always)]
    pub fn soc(&self) -> Soc {
        self.soc
    }
    pub fn read(&self, reg: Reg) -> u32 {
        // SAFETY: Reg is a closed set of aligned in-window MMIO offsets.
        unsafe { ppe_os_read(self.p, reg as u32) }
    }
    pub fn write(&self, reg: Reg, value: u32) {
        // SAFETY: same closed offsets, mapped device held by the callback.
        unsafe { ppe_os_write(self.p, reg as u32, value) }
    }
    pub fn mib(&self, slot: Slot, read_words: u32) -> Result<[u32; 4]> {
        // 50 nominal 20 us delays, not the FE's one-second idle wait.
        // On expiry the caller remembers the outstanding read-clear.
        const ATOMIC_BUDGET_US: u32 = 1_000;
        let mut out = [0u32; 4];
        // SAFETY: p is live, out has 4 initialized u32 slots, and a nonzero
        // budget selects only the atomic serial MIB read-clear poll.
        status(unsafe {
            ppe_os_mib(
                self.p,
                slot.raw(),
                ATOMIC_BUDGET_US,
                read_words,
                out.as_mut_ptr(),
            )
        })?;
        Ok(out)
    }
    pub fn flush_cache(&self) {
        // SAFETY: p is live; C toggles MTK_PPE_CACHE_CTL_CLEAR in one call.
        unsafe { ppe_os_flush(self.p) }
    }
    pub fn poll_idle(&self) -> bool {
        // SAFETY: device lifecycle callback, outside spin_lock_bh.
        unsafe { ppe_os_poll(self.p, 0) == 0 }
    }
    pub fn settle(&self) {
        // SAFETY: only called in the sleepable FE reset callback.
        unsafe { ppe_os_sleep() }
    }
    pub fn now(&self) -> u32 {
        // SAFETY: eth and the FE mapping outlive the PPE.
        unsafe { ppe_os_now(self.p) }
    }
    pub fn foe_dma(&self) -> u32 {
        // SAFETY: successful probe established a 32-bit DMA window.
        unsafe { ppe_os_dma(self.p, 0) }
    }
    pub fn mib_dma(&self) -> u32 {
        // SAFETY: metadata only; zero for no accounting.
        unsafe { ppe_os_dma(self.p, 1) }
    }
    pub fn fence(&self) {
        // SAFETY: kernel barrier, no user pointers or callbacks.
        unsafe { ppe_os_fence() }
    }
    pub fn zero_foe(&self) {
        // SAFETY: Linux owns the DMA allocation and uses its exact stride.
        unsafe { ppe_os_clear(self.p) }
    }
    pub fn header(&self, idx: u16, value: u32) {
        if usize::from(idx) < ENTRIES {
            // SAFETY: checked way index; C issues one aligned WRITE_ONCE.
            unsafe { ppe_os_header(self.p, idx, value) }
        }
    }
    fn ib1(&self, slot: Slot) -> u32 {
        // SAFETY: Slot checks the way. C reads a coherent word with READ_ONCE.
        unsafe { ppe_os_ib1(self.p, slot.raw()) }
    }
    #[inline(always)]
    pub fn unbound(&self, slot: Slot) -> Option<(Key, u32)> {
        let mut key = core::mem::MaybeUninit::<Key>::uninit();
        let mut now = 0u32;
        // SAFETY: C returns 0 without reading key when slot is not UNBOUND; when
        // non-zero it initializes words 1..10 of key and writes now.
        let first = unsafe {
            ppe_os_unbound(
                self.p,
                slot.raw(),
                self.soc.shift(),
                (*key.as_mut_ptr()).0.as_mut_ptr(),
                &mut now,
            )
        };
        if first == 0 {
            return None;
        }
        // SAFETY: words 1..10 were initialized by ppe_os_unbound; we initialize word 0 now.
        unsafe {
            (*key.as_mut_ptr()).0[0] = first & self.soc.identity();
            Some((key.assume_init(), now))
        }
    }
    #[inline(always)]
    pub fn commit_napt_v2(&self, slot: Slot, key: &Key, img: &[u32; 24]) -> Result<()> {
        if self.soc.stride > 96 {
            return Err(EINVAL);
        }
        // SAFETY: stride <= 96 so ppe_os_commit reads at most 96 bytes (24 u32s)
        // from img; key has 4 initialized key words for NAPT/Route4.
        status(unsafe {
            ppe_os_commit(
                self.p,
                slot.raw(),
                key.0.as_ptr(),
                4,
                img.as_ptr().cast::<Image>(),
            )
        })
    }
    #[inline(never)]
    #[cold]
    pub fn commit_kind(&self, slot: Slot, k: Kind, key: &Key, img: &Image) -> Result<()> {
        // SAFETY: key and img are initialized; C clears serial MIB, revalidates
        // key between DMA barriers, publishes FOE, and flushes PPE cache.
        status(unsafe {
            ppe_os_commit(
                self.p,
                slot.raw(),
                key.0.as_ptr(),
                k.key_words() as u32,
                img,
            )
        })
    }
    #[inline(always)]
    pub fn invalidate_kind(&self, slot: Slot, k: Kind, key: &[u32; 10], flush: bool) -> bool {
        let n = k.key_words();
        if !(1..=key.len()).contains(&n) {
            return false;
        }
        // SAFETY: key is initialized and bounded; C compares key between DMA
        // barriers, clears STATE if live, and optionally fences + flushes cache.
        unsafe {
            ppe_os_invalidate(self.p, slot.raw(), key.as_ptr(), n as u32, u32::from(flush)) != 0
        }
    }
    #[inline(always)]
    pub fn invalidate(&self, slot: Slot, key: &[u32; 10], flush: bool) -> bool {
        let Some(k) = self.soc.kind(key[0]) else {
            return false;
        };
        self.invalidate_kind(slot, k, key, flush)
    }
    #[inline(always)]
    pub fn sample(&self, slot: Slot, key: &[u32; 10], read_mib: bool, want_now: bool) -> Sample {
        let Some(k) = self.soc.kind(key[0]) else {
            return Sample::Stale;
        };
        let n = k.key_words();
        if !(1..=key.len()).contains(&n) {
            return Sample::Stale;
        }
        let do_mib = read_mib && self.soc.accounting != 0;
        let flags = (n as u32) | (u32::from(do_mib) << 8) | (u32::from(want_now) << 9);
        let mut raw = RawSample::default();
        // SAFETY: key and raw are initialized and bounded; C compares key
        // between DMA barriers and optionally performs one atomic MIB read.
        let rc = unsafe { ppe_os_sample(self.p, slot.raw(), key.as_ptr(), flags, &mut raw) };
        match rc {
            1 => Sample::Changed,
            2 => Sample::Stale,
            0 => Sample::Live {
                ib1: raw.ib1,
                counts: if do_mib {
                    Counters::decode(self.soc, raw.mib[0], raw.mib[1], raw.mib[2], raw.mib[3])
                } else {
                    Counters::default()
                },
                timed_out: false,
                now: raw.now,
            },
            _ => Sample::Live {
                ib1: raw.ib1,
                counts: Counters::default(),
                timed_out: rc == ETIMEDOUT,
                now: raw.now,
            },
        }
    }
    fn stable(&self, first: u32, second: u32) -> bool {
        // The FE updates timestamps and can move a live TCP entry to FIN.
        // Do not lose its owner if this happens across a teardown sample.
        first == second
            || (matches!((first & STATE) >> 28, BOUND | FIN)
                && matches!((second & STATE) >> 28, BOUND | FIN)
                && (first ^ second) & !(self.soc.ts() | STATE) == 0)
    }
    fn check(&self, slot: Slot, key: &[u32; 10]) -> Observation {
        let Some(k) = self.soc.kind(key[0]) else {
            return Observation::Stale;
        };
        let n = k.key_words();
        if !(1..=key.len()).contains(&n) {
            return Observation::Stale;
        }
        // SAFETY: n is bounded by the initialized key and the smallest
        // supported DMA stride. The checked slot and both allocations are
        // live during this call. Linux returns words, never a borrow.
        let check = unsafe { ppe_os_compare(self.p, slot.raw(), key.as_ptr(), n as u32) };
        if !self.stable(check.before, check.after) {
            Observation::Changed
        } else if check.equal == 0 || (check.after ^ key[0]) & self.soc.identity() != 0 {
            Observation::Stale
        } else {
            Observation::Live(check.after)
        }
    }
    pub fn compare(&self, slot: Slot, key: &[u32; 10]) -> Observation {
        match self.check(slot, key) {
            Observation::Live(ib1) if !matches!((ib1 & STATE) >> 28, BOUND | FIN) => {
                Observation::Stale
            }
            other => other,
        }
    }
    pub fn revalidate(&self, slot: Slot, key: &Key) -> bool {
        matches!(self.check(slot, &key.0), Observation::Live(ib1) if ib1 & (STATE | STATIC) == UNBOUND << 28)
    }
    pub fn snapshot(&self, slot: Slot) -> Option<Image> {
        let first = self.ib1(slot);
        let mut img = Image::default();
        img.0[0] = first;
        if first & STATE == 0 {
            return Some(img);
        }
        let words = usize::from(self.soc.stride) / 4;
        if !(1..=32).contains(&words) {
            return None;
        }
        // SAFETY: bounded by validated hardware stride and Image's 32 words.
        // Copies into a private image across DMA barriers; no references to
        // DMA memory escape. A changing header makes the sample unusable.
        let second = unsafe { ppe_os_body(self.p, slot.raw(), img.0.as_mut_ptr(), words as u32) };
        if !self.stable(first, second) {
            return None;
        }
        img.0[0] = second;
        Some(img)
    }
    pub fn publish_and_flush(&self, slot: Slot, img: &Image) {
        // SAFETY: one bounded, validated stride; C performs body/wmb/header/
        // dma_wmb/cache-flush and does not retain the pointer to this stack image.
        unsafe { ppe_os_publish(self.p, slot.raw(), img, 1) }
    }
}

#[repr(C)]
#[derive(Default)]
struct Frame {
    mac: [u8; 12],
    proto: u16,
    vid: u16,
}
pub struct Packet<'d> {
    skb: Raw,
    _live: PhantomData<&'d c_void>,
}
impl Packet<'_> {
    pub fn key(&self, s: Soc) -> Option<Key> {
        let mut frame = Frame::default();
        // SAFETY: borrowed RX skb, Linux bounds-checks the MAC/DSA/VLAN
        // access and copies only these initialized bytes. No pull or retain.
        status(unsafe { ppe_os_mac(self.skb, &mut frame) }).ok()?;
        let vid = if frame.proto == DOT1Q {
            frame.vid & 0xfff
        } else {
            0
        };
        Some(Key::bridge(s, &frame.mac, vid))
    }
}
pub struct Prepared<'d> {
    id: u32,
    ptr: *mut Row,
    _live: PhantomData<&'d mut Row>,
}
impl Prepared<'_> {
    pub fn id(&self) -> u32 {
        self.id
    }
    pub fn set_links(&mut self, next_cookie: u32, prev: u32, next: u32) {
        // SAFETY: Prepared uniquely owns the newly allocated Row under the TC
        // mutex until admission publishes its ID into the engine directory.
        let row = unsafe { &mut *self.ptr };
        row.set_links(next_cookie, prev, next);
    }
}
pub struct Request<'d> {
    eth: Raw,
    cls: Raw,
    dev0: Raw,
    stats: *mut Stats,
    _live: PhantomData<&'d mut c_void>,
}
impl<'d> Request<'d> {
    pub fn dev0(&self) -> Option<Device<'d>> {
        (!self.dev0.is_null()).then_some(Device {
            p: self.dev0,
            _live: PhantomData,
        })
    }
    pub fn device(&self, id: u8, populated: bool) -> Option<Device<'d>> {
        // SAFETY: lookup validates id and returns NULL or a pinned engine.
        let p = unsafe { ppe_os_device(self.eth, id, u32::from(populated)) };
        (!p.is_null()).then_some(Device {
            p,
            _live: PhantomData,
        })
    }
    pub fn prepare(&self, device: &mut Device<'d>, value: &Row) -> Result<Prepared<'d>> {
        let mut ptr: Raw = core::ptr::null_mut();
        // SAFETY: a Request exists only under the TC mutex. Linux copies
        // POD Row into a fresh, aligned allocation before xa_alloc makes
        // it visible. No engine directory references this new ID yet.
        let id = unsafe {
            ppe_os_prepare(
                device.p,
                core::ptr::from_ref(value).cast(),
                size_of::<Row>(),
                &mut ptr,
            )
        };
        if id == 0 || ptr.is_null() {
            Err(ENOMEM)
        } else {
            Ok(Prepared {
                id,
                ptr: ptr.cast::<Row>(),
                _live: PhantomData,
            })
        }
    }

    #[inline(always)]
    pub fn with_rule<R>(&self, f: impl FnOnce(&Match, &[Action]) -> Result<R>) -> Result<R> {
        let mut out = Match::default();
        let mut actions = [core::mem::MaybeUninit::<Action>::uninit(); 8];
        // SAFETY: live flower callback; Linux populates out and initializes
        // exactly n <= 8 entries of actions (all fields of each Action written).
        let n = unsafe {
            ppe_os_rule(
                self.eth,
                self.cls,
                &mut out,
                actions.as_mut_ptr().cast::<Action>(),
                actions.len() as u32,
            )
        };
        status(n)?;
        let count = (n as usize).min(actions.len());
        // SAFETY: ppe_os_rule initialized actions[..count] completely.
        let slice =
            unsafe { core::slice::from_raw_parts(actions.as_ptr().cast::<Action>(), count) };
        f(&out, slice)
    }
    pub fn action(&self, i: u32) -> Result<Action> {
        let mut a = Action::default();
        // SAFETY: C checks i against the immutable action count.
        status(unsafe { ppe_os_action(self.cls, i, &mut a) })?;
        Ok(a)
    }
    pub fn output(&self, i: u32, dst: &[u8; 6]) -> Result<Output> {
        let mut out = Output::default();
        // SAFETY: Linux revalidates the redirect and resolves under RCU;
        // exactly six initialized bytes are borrowed for this call.
        status(unsafe { ppe_os_path(self.eth, self.cls, i, dst.as_ptr(), &mut out) })?;
        Ok(out)
    }
    pub fn report(&self, stats: Stats) {
        if !self.stats.is_null() {
            // SAFETY: caller passed a live stack-allocated ppe_stats for PPE_STATS.
            unsafe { *self.stats = stats };
        }
    }
}

/// A successful acquisition is balanced even if XArray growth fails.
/// C maps a legacy zero-success return to the original index. A Rust WED
/// acquisition returns an opaque generation-bearing id, including zero.
pub struct Wed(i32);
impl Wed {
    pub fn reserve(index: Option<u8>) -> Result<Self> {
        let Some(index) = index else {
            return Ok(Self(-1));
        };
        if index >= 3 {
            return Err(EINVAL);
        }
        // SAFETY: valid WDMA range and outside bottom-half lock.
        let id = unsafe { ppe_os_acquire(index) };
        status(id)?;
        Ok(Self(id))
    }
    pub fn id(&self) -> i32 {
        self.0
    }
    pub fn commit(mut self) {
        self.0 = -1;
    }
    pub fn release(id: i32) {
        if id >= 0 {
            // SAFETY: opaque value validated by the active WED adapter;
            // in the legacy ABI the C adapter bounds-checks before indexing.
            unsafe { ppe_os_release(id) }
        }
    }
}
impl Drop for Wed {
    fn drop(&mut self) {
        Self::release(self.0);
    }
}

// All exported functions are private Rust items. C entry contract: pointers
// are non-null, live for the callback, of the indicated kernel type, and
// released only after debugfs, NAPI, TC and WED callers have been drained.
#[unsafe(no_mangle)]
unsafe extern "C" fn owrt_ppe_probe(p: Raw) -> i32 {
    // SAFETY: Linux initialized eth/dev/base before entering probe.
    let soc = unsafe { ppe_os_soc(p) };
    let (a, b) = match engine::storage(soc) {
        Ok(x) => x,
        Err(e) => return e,
    };
    const {
        assert!(align_of::<Storage>() <= 8);
        assert!(size_of::<Storage>() <= 128 * 1024);
        assert!(core::mem::offset_of!(Storage, pace) == 0);
        assert!(size_of::<Pace>() == ENTRIES * 2);
        assert!(align_of::<Pace>() == 2);
    }
    // SAFETY: validated size, no externally published callbacks yet.
    let err = unsafe { ppe_os_alloc(p, size_of::<Storage>(), a, b) };
    if err == 0 {
        let mut salt = [0u64; 2];
        // SAFETY: probe populated salt and allocated Storage; no concurrent callers yet.
        unsafe { ppe_os_salt(p, salt.as_mut_ptr()) };
        // SAFETY: probe holds exclusive lifetime before callbacks are published.
        let storage = unsafe { ppe_os_lock(p).cast::<Storage>() };
        // SAFETY: storage was allocated by ppe_os_alloc and is exclusively locked.
        unsafe {
            (*storage).state.soc = soc;
            (*storage).state.salt = salt;
            ppe_os_unlock(p);
        }
    }
    err
}
#[unsafe(no_mangle)]
unsafe extern "C" fn owrt_ppe_lifecycle(p: Raw, op: u32, mtu: i32) -> i32 {
    let mut dev = Device {
        p,
        _live: PhantomData,
    };
    match op {
        0 => errno(engine::start(&mut dev)),
        1 => errno(engine::stop(&mut dev)),
        2 => errno(engine::reset(&mut dev)),
        3 => {
            dev.hw().mtu(mtu);
            0
        }
        4 => {
            dev.remove();
            0
        }
        _ => EINVAL,
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn owrt_ppe_command(
    eth: Raw,
    cls: Raw,
    cmd: u32,
    cookie: u64,
    index: i32,
    dev0: Raw,
    stats: *mut Stats,
) -> i32 {
    errno(flow::command(
        &Request {
            eth,
            cls,
            dev0,
            stats,
            _live: PhantomData,
        },
        cmd,
        cookie,
        index,
    ))
}
#[unsafe(no_mangle)]
unsafe extern "C" fn owrt_ppe_receive(
    p: Raw,
    skb: Raw,
    idx: u16,
    tick: u16,
    interval: u16,
    storage: Raw,
) {
    // Don't spill a slow-path frame just to reject a rate-limited packet.
    #[inline(never)]
    fn inspect(mut dev: Device<'_>, slot: Slot, pkt: Packet<'_>) {
        dev.with(|l| l.rx(slot, &pkt));
    }
    let Some(slot) = Slot::new(idx) else {
        return;
    };
    if skb.is_null() {
        return;
    }
    // SAFETY: Linux passes p's immutable storage pointer, live until RX
    // drains. Borrow only Pace; its zero-valid words are atomic.
    let pace = unsafe { &(*storage.cast::<Storage>()).pace };
    if pace.admit(slot, tick, interval) {
        inspect(
            Device {
                p,
                _live: PhantomData,
            },
            slot,
            Packet {
                skb,
                _live: PhantomData,
            },
        );
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn owrt_ppe_next(p: Raw, start: u16, bound: u32, line: *mut Line) -> u16 {
    let mut dev = Device {
        p,
        _live: PhantomData,
    };
    let soc = dev.hw().soc;
    // FIN may pass the coarse BIND filter. debug() revalidates the
    // complete header with DMA barriers before returning any record.
    let mask = if bound != 0 { BOUND << 28 } else { STATE };
    let mut scan = start;
    while scan < ENTRIES as u16 {
        let end = (scan + 64).min(ENTRIES as u16);
        // At most 64 headers or one counter sample with BH disabled.
        // Lock even for an empty scan: reset may be zeroing the DMA table.
        let sample = dev.with(|l| {
            if l.state.phase != engine::Phase::Running {
                scan = ENTRIES as u16;
                return None;
            }
            while scan < end {
                // SAFETY: scan..end is a checked, nonempty subrange of
                // the mapped FOE table. No DMA pointer leaves Linux.
                let i = unsafe { ppe_os_find(p, scan, end, mask) };
                if i >= end {
                    scan = end;
                    break;
                }
                scan = i + 1;
                if let Some((img, counts)) = l.debug(Slot::new(i)?, bound != 0) {
                    return Some((i, img, counts));
                }
            }
            None
        });
        if let Some((i, img, counts)) = sample {
            // SAFETY: C supplies an exclusive, aligned ppe_line in the
            // open seq_file. No reference survives the callback.
            unsafe { line.write(Line::from_snapshot(soc, &img, counts)) };
            return i;
        }
    }
    ENTRIES as u16
}

const _: () = {
    assert!(align_of::<Row>() <= 8 && !core::mem::needs_drop::<Row>());
    assert!(align_of::<Child>() <= 8 && !core::mem::needs_drop::<Child>());
    assert!(size_of::<Check>() == 12);
    assert!(size_of::<Frame>() == 16);
    assert!(size_of::<Stats>() == 24);
    assert!(size_of::<Soc>() == 8);
};
