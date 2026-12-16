// SPDX-License-Identifier: GPL-2.0-only
//! Exercise the real transaction (not a reimplementation of the algorithm)
//! against a single-threaded host ring with controllable mapping failures.
use super::*;

struct Cell {
    data: Ptr,
    length: [u32; 2],
    map: [u64; 2],
}
const EMPTY: Cell = Cell {
    data: null_mut(),
    length: [0; 2],
    map: [0; 2],
};

struct Fake {
    desc: [u32; 64],
    pdma: [[u32; 4]; 8],
    buf: [Cell; 8],
    next: Ptr,
    last: Ptr,
    unmaps: Vec<u64>,
    doorbells: Vec<(u32, u32)>,
    published: u32,
}
const BASE: u32 = 0x4000;
const FRAME: Ptr = 0x7000usize as Ptr;

impl Fake {
    fn build(qdma: bool) -> (Box<Self>, Ring) {
        let mut f = Box::new(Self {
            desc: [0; 64],
            pdma: [[0; 4]; 8],
            buf: [EMPTY; 8],
            next: null_mut(),
            last: null_mut(),
            unmaps: vec![],
            doorbells: vec![],
            published: 0,
        });
        let shift = if qdma { 5 } else { 4 };
        let base: Ptr = f.desc.as_mut_ptr().cast();
        f.next = base;
        f.last = base.wrapping_byte_add(7 << shift);
        for i in 0..8 {
            f.desc[(i << (shift - 2)) + 1] = BASE + ((((i + 1) & 7) << shift) as u32);
        }
        let ring = Ring {
            base,
            pdma: f.pdma.as_mut_ptr().cast(),
            physical: BASE as u64,
            size: 8,
            shift,
            max_len: 0x3fff,
            len_shift: 16,
            version: if qdma { 2 } else { 1 },
            qdma: qdma as u32,
            address64: 0,
            ctx: 0x11,
            crx: 0x12,
            drx: 0x13,
        };
        (f, ring)
    }
    fn ptr(&mut self) -> Ptr {
        (&raw mut *self).cast()
    }
}

// All fixture externs receive pointers to a live, exclusively borrowed Fake
// or a slot belonging to it. No hardware accesses or process-global mutable state.
unsafe fn fake<'a>(eth: Ptr) -> &'a mut Fake {
    unsafe { &mut *eth.cast::<Fake>() }
}
unsafe fn cell<'a>(slot: Ptr) -> &'a mut Cell {
    unsafe { &mut *slot.cast::<Cell>() }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_next(eth: Ptr) -> Ptr {
    unsafe { fake(eth).next }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_last(eth: Ptr) -> Ptr {
    unsafe { fake(eth).last }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_buf(eth: Ptr, idx: u32) -> Ptr {
    unsafe { (&raw mut fake(eth).buf[idx as usize]).cast() }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_clear(slot: Ptr) {
    unsafe {
        *cell(slot) = EMPTY;
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_record(slot: Ptr, addr: u64, len: u32, second: bool) {
    let c = unsafe { cell(slot) };
    c.map[second as usize] = addr;
    c.length[second as usize] = len;
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_mark(slot: Ptr, data: Ptr, _: u32, _: u32) {
    unsafe {
        cell(slot).data = data;
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_slot(slot: Ptr, out: *mut Slot) {
    unsafe {
        out.write(Slot {
            data: cell(slot).data,
            kind: 0,
            mac: 0,
        });
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_release_map(eth: Ptr, slot: Ptr, second: bool) {
    let c = unsafe { cell(slot) };
    let i = second as usize;
    if c.length[i] != 0 {
        unsafe {
            fake(eth).unmaps.push(c.map[i]);
        }
        c.length[i] = 0;
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_publish(eth: Ptr, next: Ptr, count: u32) {
    let f = unsafe { fake(eth) };
    f.next = next;
    f.published += count;
}
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_w32(eth: Ptr, value: u32, reg: u32) {
    unsafe {
        fake(eth).doorbells.push((value, reg));
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_sent(_: Ptr, _: Ptr, _: u32, _: u32) -> bool {
    std::process::abort()
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_return_skb(_: Ptr, _: bool) {
    std::process::abort()
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_return_xdp(_: Ptr, _: Ptr) {
    std::process::abort()
}

#[test]
fn rollback_owns_every_reserved_slot_and_no_extra() {
    for qdma in [false, true] {
        let (mut f, ring) = Fake::build(qdma);
        let eth = f.ptr();
        let dev = Dev {
            eth,
            mac: 0,
            dsa: false,
            queues: 1,
        };
        for successful in 0..5 {
            // SAFETY: single-threaded live ring, no descriptors published.
            unsafe {
                let mut t = Transaction::new(eth, &ring).unwrap();
                for i in 0..successful {
                    t.reserve().unwrap();
                    t.add(&dev, 0, 0x8000 + i, 32, 0, false, true);
                }
                t.reserve().unwrap();
                drop(t); // Mapping fails after acquiring the tail.
            }
            assert_eq!(
                f.unmaps,
                (0..successful).map(|i| 0x8000 + i).collect::<Vec<_>>()
            );
            assert!(f.buf.iter().all(|b| b.data.is_null() && b.length == [0; 2]));
            assert!(f.doorbells.is_empty());
            assert_eq!(f.published, 0);
            f.unmaps.clear();
        }
    }
}

#[test]
fn malformed_link_refuses_publish_and_rolls_back() {
    let (mut f, r) = Fake::build(true);
    let eth = f.ptr();
    f.desc[1] = BASE + 1;
    let dev = Dev {
        eth,
        mac: 0,
        dsa: false,
        queues: 1,
    };
    // SAFETY: hardware link is deliberately invalid; all Rust descriptor
    // addresses still come from a valid, checked Index.
    unsafe {
        let mut t = Transaction::new(eth, &r).unwrap();
        t.add(&dev, 0, 0x8000, 64, 0, false, true);
        assert!(t.reserve().is_none());
        assert!(t.commit(&dev, null_mut(), FRAME, 2, 0, 0).is_none());
    }
    assert!(f.doorbells.is_empty());
    assert_eq!(f.unmaps, [0x8000]);
}

#[test]
fn multi_desc_xdp_owns_frame_only_at_tail() {
    let (mut f, r) = Fake::build(true);
    let eth = f.ptr();
    let dev = Dev {
        eth,
        mac: 0,
        dsa: false,
        queues: 1,
    };
    // SAFETY: valid DMA ring and exclusive producer.
    unsafe {
        let mut t = Transaction::new(eth, &r).unwrap();
        t.add(&dev, 0, 0x8000, 64, 0, false, false);
        t.reserve().unwrap();
        t.add(&dev, 0, 0x9000, 64, 0, true, false);
        t.commit(&dev, null_mut(), FRAME, 1, 0, 0).unwrap();
    }
    assert_eq!(f.buf[0].data, DUMMY);
    assert_eq!(f.buf[1].data, FRAME);
    assert!(f.buf.iter().all(|b| b.length == [0; 2]));
    assert_eq!(f.published, 2);
    assert_eq!(f.doorbells, [(BASE + 64, 0x11)]);
}
