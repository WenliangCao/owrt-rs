// SPDX-License-Identifier: GPL-2.0-only
//! Exercise the real transaction (not a reimplementation of the algorithm)
//! against a single-threaded host ring with controllable mapping failures.
use super::*;

struct Fake {
    desc: [u32; 64],
    pdma: [[u32; 4]; 8],
    buf: [Slot; 8],
    next: Ptr,
    last: Ptr,
    unmaps: Vec<u64>,
    doorbells: Vec<(u32, u32)>,
    published: u32,
    maps: u32,
    fail_map: bool,
}
const BASE: u32 = 0x4000;
const FRAME: Ptr = 0x7000usize as Ptr;

impl Fake {
    fn build(qdma: bool) -> (Box<Self>, Ring) {
        let mut f = Box::new(Self {
            desc: [0; 64],
            pdma: [[0; 4]; 8],
            buf: core::array::from_fn(|_| Slot::EMPTY),
            next: null_mut(),
            last: null_mut(),
            unmaps: vec![],
            doorbells: vec![],
            published: 0,
            maps: 0,
            fail_map: false,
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
            buffers: f.buf.as_mut_ptr(),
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
            threshold: 4,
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
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_next(eth: Ptr) -> Ptr {
    unsafe { fake(eth).next }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_last(eth: Ptr) -> Ptr {
    unsafe { fake(eth).last }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_release_map(eth: Ptr, addr: u64, len: u32) {
    assert_ne!(len, 0);
    unsafe {
        fake(eth).unmaps.push(addr);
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
unsafe extern "C" fn fe_os_tx_sent(ndev: Ptr, skb: Ptr, queue: u32, len: u32) -> bool {
    assert!(!ndev.is_null() && skb == FRAME && queue == 1 && len == 64);
    true
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_map_skb(
    eth: Ptr,
    skb: Ptr,
    frag: i32,
    offset: i32,
    len: u32,
    addr: *mut u64,
) -> bool {
    assert!(skb == FRAME && frag == -1 && offset == 0 && len == 64);
    let f = unsafe { fake(eth) };
    f.maps += 1;
    if f.fail_map {
        return false;
    }
    unsafe {
        addr.write(0x8000);
    }
    true
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_map_linear(eth: Ptr, skb: Ptr, len: u32) -> TxMap {
    assert!(skb == FRAME && len == 64);
    let f = unsafe { fake(eth) };
    f.maps += 1;
    if f.fail_map {
        return TxMap { addr: 0, ok: 0 };
    }
    TxMap {
        addr: 0x8000,
        ok: 1,
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_tx_linear_commit(
    eth: Ptr,
    ndev: Ptr,
    skb: Ptr,
    queue: u32,
    len: u32,
    next_desc: Ptr,
    next_phys: u32,
    ctx_reg: u32,
) -> bool {
    assert!(!ndev.is_null() && skb == FRAME && queue == 1 && len == 64);
    let f = unsafe { fake(eth) };
    f.next = next_desc;
    f.published += 1;
    f.doorbells.push((next_phys, ctx_reg));
    true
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

#[test]
fn single_linear_publish_has_no_partial_dma_state() {
    for mode in 0..4 {
        let (mut f, ring) = Fake::build(true);
        let eth = f.ptr();
        let dev = Dev {
            eth,
            mac: 0,
            dsa: false,
            queues: 4,
        };
        let p = Packet {
            next: null_mut(),
            children: null_mut(),
            head: 64,
            count: 0,
            queue: 1,
            flags: CSUM,
            vlan: 0,
            len: 64,
        };
        match mode {
            0 => f.desc[1] = BASE + 1,
            1 => f.desc[1] = BASE,
            2 => f.fail_map = true,
            _ => (),
        }
        let before = f.desc;
        // SAFETY: exactly one live fake skb and an exclusively borrowed initialized ring.
        let result = unsafe { submit_linear(FRAME, eth, &dev, &ring, p) };
        if mode < 3 {
            assert!(result.is_none());
            assert_eq!(f.maps, u32::from(mode == 2));
            assert_eq!(f.published, 0);
            assert!(f.doorbells.is_empty() && f.unmaps.is_empty());
            assert_eq!(f.desc, before);
            assert!(f.buf.iter().all(|b| b.data.is_null() && b.length == [0; 2]));
        } else {
            assert_eq!(result, Some(()));
            assert_eq!(f.maps, 1);
            assert_eq!(f.published, 1);
            assert_eq!(f.buf[0].data, FRAME);
            assert_eq!(f.buf[0].length, [64, 0]);
            assert_eq!(f.doorbells, [(BASE + 32, 0x11)]);
        }
    }
}

#[test]
fn only_single_linear_qdma_packet_uses_specialization() {
    let (_, mut ring) = Fake::build(true);
    let p = Packet {
        next: null_mut(),
        children: null_mut(),
        head: 64,
        count: 0,
        queue: 1,
        flags: CSUM,
        vlan: 0,
        len: 64,
    };
    assert!(linear_eligible(p, &ring));
    for complex in [
        Packet { next: FRAME, ..p },
        Packet {
            children: FRAME,
            ..p
        },
        Packet { count: 1, ..p },
        Packet { flags: GSO, ..p },
        Packet { head: 0, ..p },
        Packet {
            head: ring.max_len + 1,
            ..p
        },
    ] {
        assert!(!linear_eligible(complex, &ring));
    }
    ring.version = 1;
    assert!(!linear_eligible(Packet { head: 15, ..p }, &ring));
    assert!(linear_eligible(Packet { head: 16, ..p }, &ring));
    ring.qdma = 0;
    assert!(!linear_eligible(p, &ring));
}

#[test]
fn single_linear_begin_publish_has_no_partial_dma_state() {
    for mode in 0..4 {
        let (mut f, ring) = Fake::build(true);
        let eth = f.ptr();
        let b = TxBegin {
            eth,
            base: ring.base,
            buffers: ring.buffers,
            next_free: f.next,
            last_free: f.last,
            physical: ring.physical as u32,
            size: ring.size,
            max_len: ring.max_len,
            ctx: ring.ctx,
            queue: 1,
            head: 64,
            len: 64,
            flags: 128 | CSUM,
            shift: ring.shift as u16,
            len_shift: ring.len_shift as u16,
            version: ring.version as u8,
            mac: 0,
            bits: BEGIN_LINEAR,
            pad: 0,
        };
        match mode {
            0 => f.desc[1] = BASE + 1,
            1 => f.desc[1] = BASE,
            2 => f.fail_map = true,
            _ => (),
        }
        let before = f.desc;
        // SAFETY: exactly one live fake skb and an exclusively borrowed initialized ring.
        let result = unsafe { submit_linear_begin(FRAME, eth, &b) };
        if mode < 3 {
            assert!(result.is_none());
            assert_eq!(f.maps, u32::from(mode == 2));
            assert_eq!(f.published, 0);
            assert!(f.doorbells.is_empty() && f.unmaps.is_empty());
            assert_eq!(f.desc, before);
            assert!(f.buf.iter().all(|s| s.data.is_null() && s.length == [0; 2]));
        } else {
            assert_eq!(result, Some(true));
            assert_eq!(f.maps, 1);
            assert_eq!(f.published, 1);
            assert_eq!(f.buf[0].data, FRAME);
            assert_eq!(f.buf[0].length, [64, 0]);
            assert_eq!(f.doorbells, [(BASE + 32, 0x11)]);
        }
    }
}
