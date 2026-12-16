// SPDX-License-Identifier: GPL-2.0-only
//! Sole unsafe boundary. Linux owns cookies' call frames, lock primitives,
//! XArray storage and DMA addresses. No reference into hardware is created.
use crate::classifier::{Action, Match, Output};
use crate::debug::Line;
use crate::engine::{self, Reg};
use crate::flow::{self, Child, Row, Slot, State, Stats};
use crate::wire::{DOT1Q, Image, Key, Soc};
use crate::{EINVAL, ENOMEM, ENTRIES, Result};
use core::{ffi::c_void, marker::PhantomData};

type Raw = *mut c_void;
unsafe extern "C" {
    fn ppe_os_alloc(p: Raw, size: usize, foe: usize, mib: usize) -> i32;
    fn ppe_os_lock(p: Raw) -> Raw;
    fn ppe_os_unlock(p: Raw);
    fn ppe_os_load(p: Raw, children: u32, id: u32) -> Raw;
    fn ppe_os_new(p: Raw, children: u32, id: u32, size: usize, allocated: *mut u32) -> Raw;
    fn ppe_os_take(p: Raw, children: u32, id: u32) -> Raw;
    fn ppe_os_free(mem: Raw);
    fn ppe_os_hash(p: Raw, bytes: *const u8, len: usize) -> u32;
    fn ppe_os_soc(p: Raw) -> Soc;
    fn ppe_os_read(p: Raw, reg: u32) -> u32;
    fn ppe_os_write(p: Raw, reg: u32, value: u32);
    fn ppe_os_poll(p: Raw, serial: u32) -> i32;
    fn ppe_os_sleep();
    fn ppe_os_now(p: Raw) -> u32;
    fn ppe_os_dma(p: Raw, mib: u32) -> u32;
    fn ppe_os_fence();
    fn ppe_os_clear(p: Raw);
    fn ppe_os_header(p: Raw, slot: u16, value: u32);
    fn ppe_os_ib1(p: Raw, slot: u16) -> u32;
    fn ppe_os_body(p: Raw, slot: u16, out: *mut Image, words: u32) -> u32;
    fn ppe_os_publish(p: Raw, slot: u16, img: *const Image);
    fn ppe_os_mac(skb: Raw, frame: *mut Frame) -> i32;
    fn ppe_os_device(eth: Raw, id: u8) -> Raw;
    fn ppe_os_match(eth: Raw, cls: Raw, m: *mut Match) -> i32;
    fn ppe_os_action(cls: Raw, index: u32, out: *mut Action) -> i32;
    fn ppe_os_path(eth: Raw, cls: Raw, index: u32, dst: *const u8, out: *mut Output) -> i32;
    fn ppe_os_report(cls: Raw, stats: *const Stats);
    fn ppe_os_acquire(index: u8) -> i32;
    fn ppe_os_release(lease: i32);
    fn ppe_os_line(file: Raw, slot: u16, line: *const Line) -> i32;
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
        // in put(). The borrow prevents any remove or write until released.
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
    fn put(&mut self, id: u32, value: T) -> Result<u32> {
        const {
            assert!(align_of::<T>() <= 8 && size_of::<T>() > 0 && !core::mem::needs_drop::<T>());
        }
        let mut assigned = 0;
        // SAFETY: Linux allocates at least size_of::<T>() aligned bytes or
        // returns NULL without publishing. No observers until lock release.
        let mem = unsafe { ppe_os_new(self.p, self.kind, id, size_of::<T>(), &mut assigned) };
        if mem.is_null() {
            return Err(ENOMEM);
        }
        // SAFETY: above allocation is fresh, exclusive and precisely T-sized.
        unsafe {
            mem.cast::<T>().write(value);
        }
        Ok(assigned)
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
        // SAFETY: p was allocated by ppe_os_new, moved out exactly once.
        unsafe {
            ppe_os_free(p);
        }
        Some(v)
    }
}
impl Arena<'_, Row> {
    pub fn insert(&mut self, r: Row) -> Result<u32> {
        self.put(0, r)
    }
}
impl Arena<'_, Child> {
    pub fn insert_at(&mut self, id: u32, c: Child) -> Result<()> {
        self.put(id, c).map(|_| ())
    }
}

pub struct Locked<'a> {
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
        let state = unsafe { &mut *ppe_os_lock(self.p).cast::<State>() };
        let _guard = Guard(self.p);
        f(&mut Locked {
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
        // SAFETY: p is live. Mode 1 never sleeps under the BH lock.
        unsafe { ppe_os_poll(self.p, 1) == 0 }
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
    pub fn snapshot(&self, slot: Slot, all: bool) -> Option<Image> {
        // SAFETY: Slot checks the way. C reads a coherent word with READ_ONCE.
        let first = unsafe { ppe_os_ib1(self.p, slot.raw()) };
        let mut img = Image::default();
        img.0[0] = first;
        if first & crate::wire::STATE == 0 {
            return Some(img);
        }
        let words = if all {
            usize::from(self.soc.stride) / 4
        } else {
            self.soc.kind(first)?.key_words()
        };
        if !(1..=32).contains(&words) {
            return None;
        }
        // SAFETY: bounded by validated hardware stride and Image's 32 words.
        // Copies into a private image across DMA barriers; no references to
        // DMA memory escape. A changing header makes the sample unusable.
        let second = unsafe { ppe_os_body(self.p, slot.raw(), &mut img, words as u32) };
        // The FE updates timestamps in place. A live TCP flow may be
        // sampled across a tick even during teardown. Losing its owner
        // here would leave a forwarding rule after TC destroyed it.
        if first != second
            && (img.state() != crate::wire::BOUND || (first ^ second) & !self.soc.ts() != 0)
        {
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
    pub fn device(&self, id: u8) -> Option<Device<'d>> {
        // SAFETY: lookup validates id and returns NULL or a pinned engine.
        let p = unsafe { ppe_os_device(self.eth, id) };
        (!p.is_null()).then_some(Device {
            p,
            _live: PhantomData,
        })
    }
    pub fn soc(&self) -> Result<Soc> {
        Ok(self.device(0).ok_or(crate::ENODEV)?.hw().soc)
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
        assert!(align_of::<State>() <= 8);
    }
    // SAFETY: validated size, no externally published callbacks yet.
    unsafe { ppe_os_alloc(p, size_of::<State>(), a, b) }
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
unsafe extern "C" fn owrt_ppe_rx(p: Raw, skb: Raw, idx: u16, tick: u16, interval: u16) {
    let Some(slot) = Slot::new(idx) else {
        return;
    };
    let mut dev = Device {
        p,
        _live: PhantomData,
    };
    dev.with(|l| {
        l.rx(
            slot,
            &Packet {
                skb,
                _live: PhantomData,
            },
            tick,
            interval,
        )
    });
}
#[unsafe(no_mangle)]
unsafe extern "C" fn owrt_ppe_dump(p: Raw, file: Raw, bound: u32) -> i32 {
    let mut dev = Device {
        p,
        _live: PhantomData,
    };
    let soc = dev.hw().soc;
    for idx in 0..ENTRIES as u16 {
        let Some(slot) = Slot::new(idx) else {
            break;
        };
        let Some((img, acct)) = dev.with(|l| l.debug(slot, bound != 0)) else {
            continue;
        };
        let line = Line::from_snapshot(soc, &img, acct);
        // SAFETY: stable snapshot; seq_file is borrowed only here, after
        // unlocking. On overflow seq_file will retry with a larger buffer.
        if unsafe { ppe_os_line(file, idx, &line) } != 0 {
            break;
        }
    }
    0
}

const _: () = {
    assert!(size_of::<Frame>() == 16);
    assert!(size_of::<Stats>() == 24);
    assert!(size_of::<Soc>() == 8);
};
