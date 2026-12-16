// SPDX-License-Identifier: GPL-2.0-only
//! Tests the actual Rust poll transaction using a deterministic stand-in for
//! DMA descriptor completion and the Linux allocation/delivery boundaries.
use super::*;

struct Model {
    rings: Vec<Vec<u32>>,
    consumed: [usize; 4],
    drops: usize,
    delivered: usize,
    alloc_fails_at: u32,
    dirty: u32,
    actual_done: u32,
    bytes: u32,
    redirect: bool,
    streaming: bool,
    map_failure: bool,
    skb_failure: bool,
    resource: Vec<&'static str>,
    publication: Vec<(usize, usize, bool)>,
}

struct Ring {
    eth: Ptr,
    n: usize,
}

unsafe fn model<'a>(p: Ptr) -> &'a mut Model {
    // SAFETY: fake engine points to a boxed Model stable for the whole test.
    unsafe { &mut *p.cast::<Model>() }
}

#[unsafe(export_name = "fe_os_rx_config")]
unsafe extern "C" fn config(eth: Ptr) -> Config {
    Config {
        rings: unsafe { model(eth) }.rings.len() as u32,
        max_macs: 3,
        schema: 3,
    }
}

#[unsafe(export_name = "fe_os_rx_ring")]
extern "C" fn ring(eth: Ptr, ring: u32) -> Ptr {
    Box::into_raw(Box::new(Ring {
        eth,
        n: ring as usize,
    }))
    .cast()
}

#[unsafe(export_name = "fe_os_rx_acquire")]
unsafe extern "C" fn acquire(eth: Ptr, ring: Ptr, out: &mut Slot) -> bool {
    // SAFETY: ring() boxed this token, and only the harness consumes it.
    let r = unsafe { &*ring.cast::<Ring>() };
    assert_eq!(r.eth, eth);
    let m = unsafe { model(eth) };
    let idx = m.consumed[r.n];
    let Some(&len) = m.rings[r.n].get(idx) else {
        drop(unsafe { Box::from_raw(ring.cast::<Ring>()) });
        return false;
    };
    *out = Slot {
        data: eth,
        pool: if m.streaming { ptr::null_mut() } else { eth },
        dma: len as u64,
        idx: idx as u32,
        length: len,
        capacity: 2048,
        frag_size: 4096,
        source: 2,
        ..Slot::default()
    };
    true
}

#[unsafe(export_name = "fe_os_rx_dev")]
extern "C" fn dev(eth: Ptr, mac: u32) -> Ptr {
    assert_eq!(mac, 1);
    eth
}

#[unsafe(export_name = "fe_os_rx_pool_alloc")]
unsafe extern "C" fn alloc(pool: Ptr, out: &mut Buffer) -> bool {
    let m = unsafe { model(pool) };
    let current = m.rings.iter().zip(m.consumed).find_map(|(r, n)| r.get(n));
    if current == Some(&m.alloc_fails_at) {
        return false;
    }
    *out = Buffer {
        data: pool,
        dma: 0x3000_0000_0000_0100,
    };
    true
}

#[unsafe(export_name = "fe_os_rx_frag_alloc")]
extern "C" fn frag(size: u32) -> Ptr {
    assert_eq!(size, 4096);
    ptr::without_provenance_mut(42)
}
#[unsafe(export_name = "fe_os_rx_map")]
unsafe extern "C" fn map(eth: Ptr, data: Ptr, len: u32, dma: &mut u64) -> bool {
    assert_eq!(data.addr(), 42);
    assert_eq!(len, 2048);
    let m = unsafe { model(eth) };
    m.resource.push("map");
    *dma = 0x3000_0000_0000_0100;
    !m.map_failure
}
#[unsafe(export_name = "fe_os_rx_unmap")]
unsafe extern "C" fn unmap(eth: Ptr, dma: u64, len: u32) {
    assert_eq!(dma, 100);
    assert_eq!(len, 2048);
    unsafe { model(eth) }.resource.push("unmap");
}
#[unsafe(export_name = "fe_os_rx_frag_free")]
unsafe extern "C" fn free(data: Ptr) {
    // The failed new mapping has a sentinel pointer, not a Model.
    if data.addr() != 42 {
        unsafe { model(data) }.resource.push("free old");
    }
}
#[unsafe(export_name = "fe_os_rx_skb")]
unsafe extern "C" fn skb(data: Ptr, size: u32, len: u32) -> Ptr {
    assert_eq!((size, len), (4096, 100));
    let m = unsafe { model(data) };
    m.resource.push("build skb");
    if m.skb_failure { ptr::null_mut() } else { data }
}

#[unsafe(export_name = "fe_os_rx_drop")]
unsafe extern "C" fn packet_drop(dev: Ptr) {
    unsafe { model(dev) }.drops += 1;
}

#[unsafe(export_name = "fe_os_rx_pool_ingest")]
extern "C" fn ingest(eth: Ptr, _: Ptr, slot: &Slot, _: Ptr, redirect: &mut bool) -> Ptr {
    *redirect = slot.length == 222;
    if *redirect { ptr::null_mut() } else { eth }
}

#[unsafe(export_name = "fe_os_rx_deliver")]
unsafe extern "C" fn deliver(_: Ptr, eth: Ptr, skb: Ptr, _: Ptr, _: u32, slot: &Slot) -> u32 {
    assert_eq!(skb, eth);
    unsafe { model(eth) }.delivered += 1;
    slot.length
}

#[unsafe(export_name = "fe_os_rx_commit")]
unsafe extern "C" fn commit(eth: Ptr, ring: Ptr, slot: &Slot, replacement: *const Buffer) {
    // SAFETY: acquire returned a live Box, replacement is live for this call.
    let r = unsafe { Box::from_raw(ring.cast::<Ring>()) };
    let m = unsafe { model(eth) };
    assert_eq!(m.consumed[r.n], slot.idx as usize);
    assert_eq!(m.dirty, 0, "doorbell before descriptor batch is complete");
    if let Some(b) = unsafe { replacement.as_ref() } {
        assert_eq!(b.dma, 0x3000_0000_0000_0100);
    }
    m.publication
        .push((r.n, slot.length as usize, !replacement.is_null()));
    m.consumed[r.n] += 1;
}

#[unsafe(export_name = "fe_os_rx_publish")]
unsafe extern "C" fn publish(eth: Ptr, dirty: u32) {
    unsafe { model(eth) }.dirty |= dirty;
}

#[unsafe(export_name = "fe_os_rx_finish")]
unsafe extern "C" fn finish(eth: Ptr, done: u32, bytes: u32, redirect: bool) {
    let m = unsafe { model(eth) };
    assert!(done == 0 || m.dirty != 0, "flush before returning slots");
    m.actual_done += done;
    m.bytes += bytes;
    m.redirect |= redirect;
}

#[test]
fn bounded_poll_reuses_unchanged_on_failure_and_batches_doorbells() {
    let mut m = Box::new(Model {
        rings: vec![vec![100, 8, 2050], vec![], vec![111, 222], vec![333]],
        consumed: [0; 4],
        drops: 0,
        delivered: 0,
        alloc_fails_at: 111,
        dirty: 0,
        actual_done: 0,
        bytes: 0,
        redirect: false,
        streaming: false,
        map_failure: false,
        skb_failure: false,
        resource: vec![],
        publication: vec![],
    });
    let p = ptr::from_mut(&mut *m).cast();
    assert_eq!(unsafe { mtk_poll_rx(ptr::null_mut(), 0, p) }, 0);
    assert_eq!(m.dirty, 0);
    assert_eq!(unsafe { mtk_poll_rx(ptr::null_mut(), 4, p) }, 4);
    assert_eq!(m.dirty, 0b0101);
    assert_eq!(m.drops, 3);
    assert_eq!(m.bytes, 100);
    assert!(!m.redirect);

    m.dirty = 0;
    assert_eq!(unsafe { mtk_poll_rx(ptr::null_mut(), 10, p) }, 2);
    assert_eq!(m.dirty, 0b1100);
    assert!(m.redirect);
    assert_eq!(m.actual_done, 6);
    assert_eq!(m.delivered, 2);
    assert_eq!(m.bytes, 433);
    assert_eq!(
        m.publication,
        [
            (0, 100, true),
            (0, 8, false),
            (0, 2050, false),
            (2, 111, false),
            (2, 222, true),
            (3, 333, true)
        ]
    );
}

#[test]
fn streaming_map_failures_never_unmap_old_slot_and_skb_failures_commit_new_slot() {
    for bits in 0..4 {
        let map_failure = bits & 1 != 0;
        let skb_failure = bits & 2 != 0;
        let mut m = Box::new(Model {
            rings: vec![vec![100]],
            consumed: [0; 4],
            drops: 0,
            delivered: 0,
            alloc_fails_at: 0,
            dirty: 0,
            actual_done: 0,
            bytes: 0,
            redirect: false,
            publication: vec![],
            streaming: true,
            map_failure,
            skb_failure,
            resource: vec![],
        });
        let p = ptr::from_mut(&mut *m).cast();
        assert_eq!(unsafe { mtk_poll_rx(ptr::null_mut(), 1, p) }, 1);
        assert_eq!(m.publication, [(0, 100, !map_failure)]);
        assert_eq!(m.drops, usize::from(map_failure || skb_failure));
        assert_eq!(m.delivered, usize::from(!(map_failure || skb_failure)));
        if map_failure {
            assert_eq!(m.resource, ["map"]);
        } else if skb_failure {
            assert_eq!(m.resource, ["map", "unmap", "build skb", "free old"]);
        } else {
            assert_eq!(m.resource, ["map", "unmap", "build skb"]);
        }
    }
}

#[derive(Default)]
struct XdpModel {
    reject: bool,
    no_frame: bool,
    redirects: u32,
    tx: u32,
    invalid: u32,
    exceptions: u32,
}

unsafe fn xdp_model<'a>(p: Ptr) -> &'a mut XdpModel {
    // SAFETY: this test supplies its alive XdpModel as the relevant pointer.
    unsafe { &mut *p.cast::<XdpModel>() }
}

#[unsafe(export_name = "fe_os_rx_redirect")]
unsafe extern "C" fn do_redirect(dev: Ptr, _: Ptr, _: Ptr) -> i32 {
    let m = unsafe { xdp_model(dev) };
    m.redirects += 1;
    -i32::from(m.reject)
}

#[unsafe(export_name = "fe_os_rx_frame")]
unsafe extern "C" fn frame(xdp: Ptr) -> Ptr {
    if unsafe { xdp_model(xdp) }.no_frame {
        ptr::null_mut()
    } else {
        xdp
    }
}

#[unsafe(export_name = "mtk_xdp_submit_frame")]
unsafe extern "C" fn xmit(eth: Ptr, frame: Ptr, dev: Ptr, map: bool) -> i32 {
    assert_eq!(frame, dev);
    assert!(!map, "same page-pool mapping is reused by local XDP_TX");
    let m = unsafe { xdp_model(eth) };
    m.tx += 1;
    -i32::from(m.reject)
}

#[unsafe(export_name = "fe_os_rx_bad_action")]
unsafe extern "C" fn bad(dev: Ptr, _: Ptr, _: u32) {
    unsafe { xdp_model(dev) }.invalid += 1;
}

#[unsafe(export_name = "fe_os_rx_exception")]
unsafe extern "C" fn exception(dev: Ptr, _: Ptr, _: u32) {
    unsafe { xdp_model(dev) }.exceptions += 1;
}

#[test]
fn xdp_ownership_changes_only_after_successful_handoffs() {
    for mode in 0..3 {
        let mut m = XdpModel {
            reject: mode == 1,
            no_frame: mode == 2,
            ..XdpModel::default()
        };
        let p = ptr::from_mut(&mut m).cast();
        let run = |act| unsafe { fe_rx_xdp_action(p, p, p, p, act) };
        assert_eq!(run(REDIRECT), if mode == 1 { DROP } else { REDIRECT });
        assert_eq!(run(TX), if mode == 0 { TX } else { TX_ERROR });
        assert_eq!(run(PASS), PASS);
        assert_eq!(run(DROP), DROP);
        assert_eq!(run(ABORTED), DROP);
        assert_eq!(run(u32::MAX), DROP);
        assert_eq!(
            (m.redirects, m.tx, m.invalid, m.exceptions),
            (1, u32::from(mode != 2), 1, 2)
        );
    }
}
