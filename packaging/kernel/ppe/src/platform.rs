// SPDX-License-Identifier: GPL-2.0-only
//! Sole unsafe boundary. Linux owns cookies' call frames, lock primitives,
//! XArray storage and DMA addresses. No reference into hardware is created.
use crate::classifier::{Action, Match, Output};
use crate::debug::Line;
use crate::engine::{self, Reg};
use crate::flow::{self, Child, Pace, Row, Slot, State, Stats};
use crate::wire::{BOUND, DOT1Q, FIN, Image, Key, Kind, STATE, STATIC, Soc, UNBOUND};
use crate::{EINVAL, ENOMEM, ENTRIES, Result};
use core::{ffi::c_void, marker::PhantomData};

type Raw = *mut c_void;
#[repr(C)]
struct Check {
    before: u32,
    after: u32,
    equal: u32,
}
pub enum Observation {
    Changed,
    Stale,
    Live(u32),
}
unsafe extern "C" {
    fn ppe_os_alloc(p: Raw, size: usize, foe: usize, mib: usize) -> i32;
    fn ppe_os_lock(p: Raw) -> Raw;
    fn ppe_os_unlock(p: Raw);
    fn ppe_os_load(p: Raw, children: u32, id: u32) -> Raw;
    fn ppe_os_insert(p: Raw, slot: u32, value: *const c_void, size: usize) -> u32;
    fn ppe_os_take(p: Raw, children: u32, id: u32) -> Raw;
    fn ppe_os_free(mem: Raw);
    fn ppe_os_hash(p: Raw, bytes: *const u8, len: usize) -> u32;
    fn ppe_os_soc(p: Raw) -> Soc;
    fn ppe_os_read(p: Raw, reg: u32) -> u32;
    fn ppe_os_write(p: Raw, reg: u32, value: u32);
    fn ppe_os_poll(p: Raw, serial_us: u32) -> i32;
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
    fn ppe_os_publish(p: Raw, slot: u16, img: *const Image);
    fn ppe_os_mac(skb: Raw, frame: *mut Frame) -> i32;
    fn ppe_os_device(eth: Raw, id: u8, populated: u32) -> Raw;
    fn ppe_os_match(eth: Raw, cls: Raw, m: *mut Match) -> i32;
    fn ppe_os_action(cls: Raw, index: u32, out: *mut Action) -> i32;
    fn ppe_os_path(eth: Raw, cls: Raw, index: u32, dst: *const u8, out: *mut Output) -> i32;
    fn ppe_os_report(cls: Raw, stats: *const Stats);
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
pub struct Arena<'a, T> {
    p: Raw,
    kind: u32,
    _lock: PhantomData<&'a mut T>,
}
impl<T> Arena<'_, T> {
    pub fn at(&self, id: u32) -> Option<&T> {
        if id == 0 {
            return None;
        }
        // SAFETY: the C map only contains aligned T allocations initialized
        // before insertion. No remove or write can overlap the borrow.
        unsafe { ppe_os_load(self.p, self.kind, id).cast::<T>().as_ref() }
    }
    pub fn at_mut(&mut self, id: u32) -> Option<&mut T> {
        if id == 0 {
            return None;
        }
        // SAFETY: same invariant as at; exclusive Arena borrow and engine
        // lock exclude all other readers, including debugfs and teardown.
        unsafe { ppe_os_load(self.p, self.kind, id).cast::<T>().as_mut() }
    }
    pub fn take(&mut self, id: u32) -> Option<T> {
        if id == 0 {
            return None;
        }
        // SAFETY: this erases from our locked array before transferring
        // exclusive ownership. A missing key returns NULL, never ERR_PTR.
        let p = unsafe { ppe_os_take(self.p, self.kind, id) };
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
}
impl Arena<'_, Child> {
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
    pub rows: Arena<'a, Row>,
    pub children: Arena<'a, Child>,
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
    pub fn with<R>(&mut self, f: impl for<'lock> FnOnce(&mut Locked<'lock>) -> R) -> R {
        struct Guard(Raw);
        impl Drop for Guard {
            fn drop(&mut self) {
                // SAFETY: created after a successful lock, no early unlock.
                unsafe { ppe_os_unlock(self.0) }
            }
        }
        let hw = self.hw();
        // SAFETY: successful probe allocated zero-valid State with page
        // alignment. Linux pins the allocation until all users are drained;
        // spin_lock_bh excludes competing callbacks, including on this CPU.
        let storage = unsafe { ppe_os_lock(self.p).cast::<Storage>() };
        // SAFETY: the atomic-only pacing field and the locked state have
        // disjoint ranges. Neither borrow escapes the lock callback.
        let (pace, state) = unsafe { (&(*storage).pace, &mut (*storage).state) };
        let _guard = Guard(self.p);
        f(&mut Locked {
            pace,
            state,
            hw,
            rows: Arena {
                p: self.p,
                kind: 0,
                _lock: PhantomData,
            },
            children: Arena {
                p: self.p,
                kind: 1,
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
    pub fn soc(&self) -> Soc {
        self.soc
    }
    pub fn cookie_hash(&self, cookie: u64) -> u32 {
        // SAFETY: fixed initialized 8-byte key, read only during this call.
        unsafe { ppe_os_hash(self.p, cookie.to_ne_bytes().as_ptr(), 8) }
    }
    pub fn key_hash(&self, k: &Key) -> u32 {
        let n = k.len(self.soc).min(10) * 4;
        // SAFETY: initialized u32 array, n never exceeds the 40-byte prefix.
        unsafe { ppe_os_hash(self.p, k.0.as_ptr().cast(), n) }
    }
    pub fn read(&self, reg: Reg) -> u32 {
        // SAFETY: Reg is a closed set of aligned in-window MMIO offsets.
        unsafe { ppe_os_read(self.p, reg as u32) }
    }
    pub fn write(&self, reg: Reg, value: u32) {
        // SAFETY: same closed offsets, mapped device held by the callback.
        unsafe { ppe_os_write(self.p, reg as u32, value) }
    }
    pub fn poll_mib(&self) -> bool {
        // 50 nominal 20 us delays, not the FE's one-second idle wait.
        // On expiry the caller remembers the outstanding read-clear.
        const ATOMIC_BUDGET_US: u32 = 1_000;
        // SAFETY: p is live. A nonzero budget selects only the atomic poll.
        unsafe { ppe_os_poll(self.p, ATOMIC_BUDGET_US) == 0 }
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
    pub fn unbound(&self, slot: Slot) -> Option<Key> {
        let first = self.ib1(slot);
        if first & (STATE | STATIC) != UNBOUND << 28 {
            return None;
        }
        let kind = self.soc.kind(first)?;
        let n = kind.key_words();
        let mut key = Key::default();
        if kind == Kind::Bridge || !(1..=key.0.len()).contains(&n) {
            return None;
        }
        key.0[0] = first & self.soc.identity();
        // SAFETY: n is no larger than the initialized key or any stride.
        // Linux copies only words 1..n across DMA barriers and rechecks IB1.
        let after = unsafe { ppe_os_body(self.p, slot.raw(), key.0.as_mut_ptr(), n as u32) };
        (after == first).then_some(key)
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
    pub fn publish(&self, slot: Slot, img: &Image) {
        // SAFETY: one bounded, validated stride; C performs body/wmb/header/
        // dma_wmb and does not retain the pointer to this stack image.
        unsafe { ppe_os_publish(self.p, slot.raw(), img) }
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
pub struct Request<'d> {
    eth: Raw,
    cls: Raw,
    _live: PhantomData<&'d mut c_void>,
}
impl<'d> Request<'d> {
    pub fn prepare(&self, device: &mut Device<'d>, value: &Row) -> Result<u32> {
        // SAFETY: a Request exists only under the TC mutex. Linux copies
        // POD Row into a fresh, aligned allocation before xa_alloc makes
        // it visible. No engine directory references this new ID yet.
        let id = unsafe {
            ppe_os_insert(
                device.p,
                0,
                core::ptr::from_ref(value).cast(),
                size_of::<Row>(),
            )
        };
        if id == 0 { Err(ENOMEM) } else { Ok(id) }
    }

    pub fn device(&self, id: u8, populated: bool) -> Option<Device<'d>> {
        // SAFETY: lookup validates id and returns NULL or a pinned engine.
        let p = unsafe { ppe_os_device(self.eth, id, u32::from(populated)) };
        (!p.is_null()).then_some(Device {
            p,
            _live: PhantomData,
        })
    }
    pub fn soc(&self) -> Result<Soc> {
        Ok(self.device(0, false).ok_or(crate::ENODEV)?.hw().soc)
    }
    pub fn keys(&self) -> Result<Match> {
        let mut out = Match::default();
        // SAFETY: live flower callback; Linux copies from present keys only.
        status(unsafe { ppe_os_match(self.eth, self.cls, &mut out) })?;
        Ok(out)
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
        // SAFETY: TC serializes the live stats reply; no retained pointer.
        unsafe { ppe_os_report(self.cls, &stats) }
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
    }
    // SAFETY: validated size, no externally published callbacks yet.
    unsafe { ppe_os_alloc(p, size_of::<Storage>(), a, b) }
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
) -> i32 {
    errno(flow::command(
        &Request {
            eth,
            cls,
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
