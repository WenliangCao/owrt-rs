// SPDX-License-Identifier: GPL-2.0-only
//! Run the actual Rust RX poll on RAM descriptors, substituting only Linux
//! ownership/allocator boundaries. This does not emulate DMA ordering.
use super::*;

struct Model {
    descriptors: [[u32; 64]; 4],
    data: [[Ptr; 8]; 4],
    ring: [Prefix; 4],
    state: usize,
    schema: u32,
    stride: usize,
    expected_mac: u32,
    expected_flags: u32,
    expected_foe: u32,
    dma32: bool,
    rings: u32,
    streaming: bool,
    map_failure: bool,
    skb_failure: bool,
    alloc_fails_at: u32,
    received: u32,
    next_len: u32,
    drops: u32,
    dirty: u32,
    done: u32,
    bytes: u32,
    redirect: bool,
    release: Vec<&'static str>,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            descriptors: [[0; 64]; 4],
            data: [[ptr::null_mut(); 8]; 4],
            ring: [Prefix {
                cursor: 7,
                frag_size: 4096,
                buf_size: 2048,
                dma_size: 8,
                ..Prefix::default()
            }; 4],
            state: 0,
            schema: 2,
            stride: 4,
            expected_mac: 0,
            expected_flags: HAS_FOE | CSUM | LEARN,
            expected_foe: 5,
            dma32: false,
            rings: 1,
            streaming: false,
            map_failure: false,
            skb_failure: false,
            alloc_fails_at: 0,
            received: 0,
            next_len: 0,
            drops: 0,
            dirty: 0,
            done: 0,
            bytes: 0,
            redirect: false,
            release: vec![],
        }
    }
}

impl Model {
    fn set(&mut self, r: usize, i: usize, length: u32, hi: u32) {
        self.descriptors[r][i * self.stride] = 100;
        self.descriptors[r][i * self.stride + 1] = DONE | (length << 16) | hi;
        // source1, learned + valid checksum, hashed entry
        self.descriptors[r][i * self.stride + 3] = 1 << 19 | 0xf << 14 | 5;
    }

    fn poll(&mut self, budget: i32) -> i32 {
        let p: Ptr = ptr::from_mut(self).cast();
        self.data = [[p; 8]; 4];
        self.dirty = 0;
        unsafe { mtk_poll_rx(ptr::null_mut(), budget, p) }
    }
}

#[unsafe(export_name = "fe_os_rx_begin")]
unsafe extern "C" fn begin(eth: Ptr, fast: *mut RxFast) -> bool {
    let m = eth.cast::<Model>();
    unsafe {
        if (*m).rings != 1 || (*m).schema != 2 || !(*m).dma32 || (*m).streaming {
            return false;
        }
        let desc_bytes = (*m).stride * 4;
        if !desc_bytes.is_power_of_two() {
            return false;
        }
        let p = &raw mut (*m).ring[0];
        (*p).desc = (&raw mut (*m).descriptors[0]).cast();
        (*p).data = (&raw mut (*m).data[0]).cast();
        (*p).pool = eth;
        let buf_size = u32::from((*p).buf_size);
        fast.write(RxFast {
            dma: (*p).desc,
            data: (*p).data,
            ring: p,
            dev: [eth, eth, eth],
            state: &raw mut (*m).state,
            length_mask: 0x3fff,
            csum_mask: 1,
            cap: buf_size.min(2048),
            arm: (buf_size & 0x3fff) << 16,
            mask: (*p).dma_size - 1,
            calc: (*p).cursor,
            desc_shift: desc_bytes.trailing_zeros() as u16,
            length_shift: 16,
        });
        true
    }
}

#[unsafe(export_name = "fe_os_rx_config")]
unsafe extern "C" fn config(eth: Ptr, out: *mut Config) {
    // Use raw field addresses; model pointers alias pieces of live state
    // owned by the poll. Adapters only touch unrelated fields concretely.
    let m = eth.cast::<Model>();
    unsafe {
        let rings = (*m).rings;
        let ring = core::array::from_fn(|i| {
            let p = &raw mut (*m).ring[i];
            (*p).desc = (&raw mut (*m).descriptors[i]).cast();
            (*p).data = (&raw mut (*m).data[i]).cast();
            (*p).pool = if (*m).streaming { ptr::null_mut() } else { eth };
            p
        });
        out.write(Config {
            state: &raw mut (*m).state,
            dev: [eth, eth, eth],
            rings,
            schema: (*m).schema,
            stride_words: (*m).stride as u32,
            length_mask: 0x3fff,
            length_shift: 16,
            csum_mask: 1,
            addr_mask: if (*m).dma32 { 0 } else { 15 },
            pool_limit: 2048,
            ring,
        });
    }
}

#[unsafe(export_name = "fe_os_rx_pool_batch")]
unsafe extern "C" fn pool_batch(
    napi: Ptr,
    eth: Ptr,
    ring: Ptr,
    items: *mut RxItem,
    count: u32,
    redirect: &mut bool,
) -> u32 {
    unsafe {
        let pool = (*ring.cast::<Prefix>()).pool;
        let m = eth.cast::<Model>();
        let mut bytes = 0u32;
        for i in 0..count as usize {
            let item = &mut *items.add(i);
            let dev = eth;
            let meta = item.slot.meta;
            let length = ((meta >> 32) & 0xffff) as u32;
            if length == (*m).alloc_fails_at {
                packet_drop(dev);
                item.data = ptr::null_mut();
                continue;
            }
            item.data = pool;
            item.slot = RxSlot { dma: 0xb_0000_0100 };
            (*m).next_len = length;
            if length == 222 {
                *redirect = true;
                continue;
            }
            let packet = Packet {
                foe: (meta & 0xffff) as u32,
                flags: ((meta >> 16) & 0xffff) as u32,
            };
            let mac = ((meta >> 48) & 0xff) as u32;
            bytes = bytes.wrapping_add(deliver(napi, eth, eth, dev, mac, packet));
        }
        bytes
    }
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
    let m = eth.cast::<Model>();
    unsafe {
        (*m).release.push("map");
    }
    *dma = 0xb_0000_0100;
    unsafe { !(*m).map_failure }
}

#[unsafe(export_name = "fe_os_rx_unmap")]
unsafe extern "C" fn unmap(eth: Ptr, dma: u64, len: u32) {
    assert_eq!(dma, 0x7_0000_0064);
    assert_eq!(len, 2048);
    unsafe {
        (*eth.cast::<Model>()).release.push("unmap");
    }
}

#[unsafe(export_name = "fe_os_rx_frag_free")]
unsafe extern "C" fn free(data: Ptr) {
    if data.addr() != 42 {
        unsafe {
            (*data.cast::<Model>()).release.push("free old");
        }
    }
}

#[unsafe(export_name = "fe_os_rx_skb")]
unsafe extern "C" fn skb(data: Ptr, size: u32, len: u32) -> Ptr {
    assert_eq!((size, len), (4096, 100));
    let m = data.cast::<Model>();
    unsafe {
        (*m).release.push("build skb");
        (*m).next_len = len;
        if (*m).skb_failure {
            ptr::null_mut()
        } else {
            data
        }
    }
}

#[unsafe(export_name = "fe_os_rx_drop")]
unsafe extern "C" fn packet_drop(dev: Ptr) {
    unsafe {
        (*dev.cast::<Model>()).drops += 1;
    }
}

#[unsafe(export_name = "fe_os_rx_deliver")]
unsafe extern "C" fn deliver(_: Ptr, eth: Ptr, skb: Ptr, _: Ptr, mac: u32, packet: Packet) -> u32 {
    assert_eq!(skb, eth);
    unsafe {
        let m = eth.cast::<Model>();
        assert_eq!(mac, (*m).expected_mac);
        assert_eq!(packet.flags, (*m).expected_flags);
        assert_eq!(packet.foe, (*m).expected_foe);
        (*m).received += 1;
        (*m).next_len
    }
}

unsafe fn publish(eth: Ptr, dirty: u32) {
    let m = eth.cast::<Model>();
    unsafe {
        for i in 0..(*m).rings as usize {
            if dirty & (1 << i) != 0 {
                let idx = (*m).ring[i].cursor as usize;
                assert_eq!((*m).descriptors[i][idx * (*m).stride + 1] & DONE, 0);
            }
        }
        (*m).dirty |= dirty;
    }
}

#[unsafe(export_name = "fe_os_rx_complete")]
unsafe extern "C" fn complete(eth: Ptr, dirty: u32, done: u32, bytes: u32, redirect: bool) {
    let m = eth.cast::<Model>();
    unsafe {
        publish(eth, dirty);
        assert!(done == 0 || (*m).dirty != 0, "flush before returning slots");
        (*m).done += done;
        (*m).bytes += bytes;
        (*m).redirect |= redirect;
    }
}

#[test]
fn bounded_poll_consumes_real_descriptors_reuses_on_failure_and_batches_doorbells() {
    let mut m = Model {
        rings: 4,
        alloc_fails_at: 111,
        ..Model::default()
    };
    m.set(0, 0, 100, 1);
    m.set(0, 1, 8, 2);
    m.set(0, 2, 2050, 3);
    m.set(2, 0, 111, 4);
    m.set(2, 1, 222, 5);
    m.set(3, 0, 333, 6);
    assert_eq!(m.poll(0), 0);
    assert_eq!(m.dirty, 0);
    assert_eq!(m.poll(4), 4);
    assert_eq!(
        (m.dirty, m.drops, m.bytes, m.redirect),
        (0b0101, 3, 100, false)
    );
    assert_eq!(m.ring.map(|x| x.cursor), [2, 7, 0, 7]);
    assert_eq!(m.descriptors[0][1] & 15, 11);
    assert_eq!(m.descriptors[0][5] & 15, 2);
    assert_eq!(m.descriptors[0][9] & 15, 3);
    assert_eq!(m.descriptors[2][1] & 15, 4);
    assert_eq!(m.poll(10), 2);
    assert_eq!(
        (m.dirty, m.redirect, m.done, m.received, m.bytes),
        (0b1100, true, 6, 2, 433)
    );
    assert_eq!(m.ring.map(|x| x.cursor), [2, 7, 1, 0]);
}

#[test]
fn streaming_map_failures_never_unmap_old_slot_and_skb_failures_commit_new_slot() {
    for bits in 0..4 {
        let map_failure = bits & 1 != 0;
        let skb_failure = bits & 2 != 0;
        let mut m = Model {
            streaming: true,
            map_failure,
            skb_failure,
            ..Model::default()
        };
        m.set(0, 0, 100, 7);
        assert_eq!(m.poll(1), 1);
        assert_eq!(m.descriptors[0][1] & 15, if map_failure { 7 } else { 11 });
        assert_eq!(m.drops, u32::from(map_failure || skb_failure));
        assert_eq!(m.received, u32::from(!(map_failure || skb_failure)));
        if map_failure {
            assert_eq!(m.release, ["map"]);
        } else if skb_failure {
            assert_eq!(m.release, ["map", "unmap", "build skb", "free old"]);
        } else {
            assert_eq!(m.release, ["map", "unmap", "build skb"]);
        }
    }
}

#[test]
fn reset_rearms_without_replacing_or_delivering() {
    let mut m = Model {
        state: RESETTING,
        ..Model::default()
    };
    m.set(0, 0, 100, 9);
    assert_eq!(m.poll(1), 1);
    assert_eq!((m.bytes, m.received, m.drops), (0, 0, 0));
    assert_eq!(m.descriptors[0][1] & 15, 9);
}

#[test]
fn single_ring_specialization_carries_cursor_through_wrap_and_executes_xdp() {
    let mut m = Model {
        dma32: true,
        ..Model::default()
    };
    m.ring[0].cursor = 6;
    m.set(0, 7, 100, 0);
    m.set(0, 0, 222, 0);
    m.set(0, 1, 1500, 0);
    assert_eq!(m.poll(4), 3);
    assert_eq!(
        (m.dirty, m.done, m.received, m.bytes, m.redirect),
        (1, 3, 2, 1600, true)
    );
    assert_eq!(m.ring[0].cursor, 1);
    assert_eq!(m.descriptors[0][31 - 2], 2048 << 16);
    assert_eq!(m.descriptors[0][1], 2048 << 16);
    assert_eq!(m.descriptors[0][5], 2048 << 16);
}

#[test]
fn metadata_packing_retains_legacy_dsa_and_v3_learning() {
    let mut legacy = Model {
        schema: 1,
        expected_flags: 5 << 8 | HAS_FOE | CSUM | DSA_VLAN,
        ..Model::default()
    };
    legacy.set(0, 0, 100, 0);
    legacy.descriptors[0][1] |= VLAN;
    legacy.descriptors[0][2] = 5 << 16;
    legacy.descriptors[0][3] = 7 << 19 | SPECIAL | 5;
    assert_eq!(legacy.poll(1), 1);
    assert_eq!((legacy.received, legacy.bytes), (1, 100));

    let mut v3 = Model {
        schema: 3,
        stride: 8,
        expected_flags: CSUM | LEARN,
        expected_mac: 2,
        expected_foe: 0x7fff,
        ..Model::default()
    };
    v3.set(0, 0, 100, 0);
    v3.descriptors[0][2] = 1;
    v3.descriptors[0][4] = 15 << 26 | 0xf << 18 | 0x7fff;
    assert_eq!(v3.poll(1), 1);
    assert_eq!((v3.received, v3.bytes), (1, 100));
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
