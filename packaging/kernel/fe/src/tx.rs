// SPDX-License-Identifier: GPL-2.0-only
//! Shared TX descriptor publication/reclaim for QDMA and PDMA.
use crate::Ptr;
use core::{
    ffi::c_void,
    mem::MaybeUninit,
    ptr::{null_mut, read_volatile, write_volatile},
};

const GSO: u32 = 1;
const FRAGLIST: u32 = 2;
const TCP4: u32 = 4;
const TCP: u32 = 12;
const CSUM: u32 = 16;
const VLAN: u32 = 32;
const ENCAP: u32 = 64;
const LS0: u32 = 1 << 30;
const LS1: u32 = 1 << 14;
const OWN_CPU: u32 = 1 << 31;
const DUMMY: Ptr = 0xffff_ffffusize as Ptr;
const NOMEM: i32 = -12;
const BUSY: i32 = -16;
const BEGIN_LINEAR: u8 = 1;
const BEGIN_ADDR64: u8 = 2;
const BEGIN_DSA: u8 = 4;

#[repr(C)]
struct TxBegin {
    eth: Ptr,
    base: Ptr,
    buffers: *mut Slot,
    next_free: Ptr,
    last_free: Ptr,
    physical: u32,
    size: u32,
    max_len: u32,
    ctx: u32,
    queue: u32,
    head: u32,
    len: u32,
    flags: u32,
    shift: u16,
    len_shift: u16,
    version: u8,
    mac: u8,
    bits: u8,
    pad: u8,
}

#[repr(C)]
struct TxMap {
    addr: u64,
    ok: u32,
}

#[repr(C)]
struct TxPoll {
    base: Ptr,
    buffers: *mut Slot,
    physical: u32,
    size: u32,
    shift: u32,
    qdma: u32,
    producer: u32,
    cursor: u32,
    threshold: u32,
    pad: u32,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct ReclaimItem {
    skb: Ptr,
    addr: u64,
    len: u32,
    mac: u32,
}

#[repr(C)]
struct BqlState {
    queue: Ptr,
    bql_pkts: u32,
    bql_bytes: u32,
    total_pkts: u32,
    total_bytes: u32,
}

const RECLAIM_BATCH: usize = 16;

const _: () = {
    assert!(core::mem::size_of::<TxBegin>() == 80);
    assert!(core::mem::size_of::<TxMap>() == 16);
    assert!(core::mem::size_of::<TxPoll>() == 48);
    assert!(core::mem::size_of::<ReclaimItem>() == 24);
    assert!(core::mem::size_of::<BqlState>() == 24);
};

#[repr(C)]
struct Ring {
    base: Ptr,
    pdma: Ptr,
    buffers: *mut Slot,
    physical: u64,
    size: u32,
    shift: u32,
    max_len: u32,
    len_shift: u32,
    version: u32,
    qdma: u32,
    address64: u32,
    ctx: u32,
    crx: u32,
    drx: u32,
    threshold: u32,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Packet {
    next: Ptr,
    children: Ptr,
    head: u32,
    count: u32,
    queue: u32,
    flags: u32,
    vlan: u32,
    len: u32,
}

// The Linux layout is checked by field offset, size and alignment in tx.c.
// Metadata is exclusively CPU-owned: producer before DMA publication, NAPI
// following device completion, or teardown after both sides quiesce.
#[repr(C)]
struct Slot {
    kind: u32,
    mac: u16,
    padding: u16,
    data: Ptr,
    address: [u64; 2],
    length: [u32; 2],
}

impl Slot {
    const EMPTY: Self = Self {
        kind: 0,
        mac: 0,
        padding: 0,
        data: null_mut(),
        address: [0; 2],
        length: [0; 2],
    };
}

#[repr(C, align(8))]
struct Bulk([MaybeUninit<u8>; 256]);

unsafe extern "C" {
    fn mtk_w32(eth: Ptr, value: u32, reg: u32);
    fn fe_os_tx_xmit_begin(dev: Ptr, skb: Ptr, out: *mut TxBegin) -> bool;
    fn fe_os_tx_map_linear(eth: Ptr, skb: Ptr, len: u32) -> TxMap;
    fn fe_os_tx_linear_commit(
        eth: Ptr,
        dev: Ptr,
        skb: Ptr,
        queue: u32,
        len: u32,
        next_desc: Ptr,
        next_phys: u32,
        ctx_reg: u32,
    ) -> bool;
    fn fe_os_tx_poll_begin(eth: Ptr, out: *mut TxPoll);
    fn fe_os_tx_reclaim_skb(eth: Ptr, skb: Ptr, mac: u32, addr: u64, len: u32) -> Completion;
    fn fe_os_tx_reclaim_skb_batch(
        eth: Ptr,
        items: *const ReclaimItem,
        count: u32,
        state: *mut BqlState,
    );
    fn fe_os_tx_reclaim_finish_qdma(
        eth: Ptr,
        items: *const ReclaimItem,
        count: u32,
        last_free: Ptr,
        cursor: u32,
        reclaimed: u32,
        state: *mut BqlState,
    ) -> u32;
    fn fe_os_tx_poll_end_qdma(
        eth: Ptr,
        last_free: Ptr,
        bql_queue: Ptr,
        cursor: u32,
        reclaimed: u32,
        bql_pkts: u32,
        bql_bytes: u32,
        total_pkts_bytes: u64,
    ) -> u32;
    fn fe_os_tx_poll_end_pdma(
        eth: Ptr,
        last_free: Ptr,
        bql_queue: Ptr,
        cursor: u32,
        reclaimed: u32,
        bql_pkts: u32,
        bql_bytes: u32,
        total_pkts_bytes: u64,
    ) -> u32;
    fn fe_os_tx_ring(eth: Ptr, ring: *mut Ring);
    fn fe_os_tx_packet(skb: Ptr, packet: *mut Packet);
    fn fe_os_tx_dev(dev: Ptr, eth: *mut Ptr, id: *mut u32, dsa: *mut u32, queues: *mut u32);
    fn fe_os_tx_frag_size(skb: Ptr, i: u32) -> u32;
    fn fe_os_tx_lock(eth: Ptr);
    fn fe_os_tx_unlock(eth: Ptr);
    fn fe_os_tx_active(eth: Ptr, mac: u32) -> bool;
    fn fe_os_tx_space(eth: Ptr) -> u32;
    fn fe_os_tx_stop(dev: Ptr);
    fn fe_os_tx_vlan_needs_push(skb: Ptr) -> bool;
    fn fe_os_tx_vlan_push(skb: Ptr) -> Ptr;
    fn fe_os_tx_drop(dev: Ptr, skb: Ptr);
    fn fe_os_tx_tcp_headers(skb: Ptr) -> u32;
    fn fe_os_tx_page_len(skb: Ptr) -> u32;
    fn fe_os_tx_gso_size(skb: Ptr) -> u32;
    fn fe_os_tx_mss(skb: Ptr) -> bool;
    fn fe_os_tx_segment(dev: Ptr, skb: *mut Ptr) -> bool;
    fn fe_os_tx_linearize(skb: Ptr) -> bool;
    fn fe_os_tx_unlink(skb: Ptr);
    fn fe_os_tx_queue(skb: Ptr) -> u32;
    fn fe_os_tx_full_log(eth: Ptr, dev: Ptr);
    fn fe_os_tx_gso_log(eth: Ptr, dev: Ptr);
    fn fe_os_tx_next(eth: Ptr) -> Ptr;
    fn fe_os_tx_last(eth: Ptr) -> Ptr;
    fn fe_os_tx_release_map(eth: Ptr, address: u64, length: u32);
    fn fe_os_tx_return_skb(skb: Ptr, napi: bool);
    fn fe_os_tx_return_xdp(frame: Ptr, bulk: Ptr);
    fn fe_os_tx_map_skb(
        eth: Ptr,
        skb: Ptr,
        frag: i32,
        offset: i32,
        len: u32,
        addr: *mut u64,
    ) -> bool;
    fn fe_os_tx_publish(eth: Ptr, next: Ptr, count: u32);
    fn fe_os_tx_sent(dev: Ptr, skb: Ptr, queue: u32, len: u32) -> bool;
    fn fe_os_tx_rewrite_head(skb: Ptr, curr: Ptr, header: u32, v4: bool) -> bool;
    fn fe_os_tx_rewrite_length(skb: Ptr, v4: bool);
    fn fe_os_tx_xdp_count(f: Ptr) -> u32;
    fn fe_os_tx_xdp_size(f: Ptr, frag: i32) -> u32;
    fn fe_os_tx_map_xdp(
        eth: Ptr,
        f: Ptr,
        frag: i32,
        len: u32,
        new_map: bool,
        addr: *mut u64,
    ) -> bool;
    fn fe_os_tx_xdp_stats(dev: Ptr, done: i32, failed: i32);
    fn fe_os_tx_bulk_init(b: Ptr);
    fn fe_os_tx_bulk_flush(b: Ptr);
    fn fe_os_tx_bql(q: Ptr, count: u32, bytes: u32);
    fn fe_os_tx_netdev(eth: Ptr, index: u32) -> Ptr;
    fn fe_os_tx_wake(dev: Ptr);
}

/// An index always addresses an entry within the software TX ring.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Index(u32);

impl Ring {
    fn index(&self, offset: usize) -> Option<Index> {
        let n = offset >> self.shift;
        if offset & ((1 << self.shift) - 1) != 0 || n >= self.size as usize {
            return None;
        }
        Some(Index(n as u32))
    }
    fn at(&self, idx: Index) -> Ptr {
        self.base.wrapping_byte_add((idx.0 as usize) << self.shift)
    }
    fn physical_index(&self, addr: u32) -> Option<Index> {
        self.index(addr.wrapping_sub(self.physical as u32) as usize)
    }
    fn pointer_index(&self, p: Ptr) -> Option<Index> {
        self.index((p as usize).wrapping_sub(self.base as usize))
    }
    fn advance(&self, idx: Index) -> Index {
        Index(if idx.0 + 1 == self.size { 0 } else { idx.0 + 1 })
    }
    // SAFETY: base/index identify a live coherent descriptor; w is a word in its stride.
    unsafe fn read(&self, idx: Index, w: usize) -> u32 {
        unsafe { read_volatile(self.at(idx).cast::<u32>().add(w)) }
    }
    // SAFETY: caller owns this slot, which has not been published to DMA.
    unsafe fn write(&self, idx: Index, w: usize, v: u32) {
        unsafe { write_volatile(self.at(idx).cast::<u32>().add(w), v) }
    }
    // SAFETY: the PDMA shadow ring has 16-byte entries and exists only when qdma == 0.
    unsafe fn pdma_word(&self, idx: Index, w: usize) -> *mut u32 {
        unsafe { self.pdma.cast::<u32>().add(idx.0 as usize * 4 + w) }
    }
}

fn descriptor(
    ring: &Ring,
    mac: u32,
    dsa: bool,
    queue: u32,
    addr: u64,
    len: u32,
    flags: u32,
    last: bool,
) -> [u32; 6] {
    let count = (len & ring.max_len) << ring.len_shift;
    let end = if last { LS0 } else { 0 };
    if ring.version <= 1 {
        return [
            count | end | 1 << 14 | (queue & 15),
            ((mac + 1) << 25)
                | if flags & GSO != 0 { 1 << 28 } else { 0 }
                | if flags & CSUM != 0 { 7 << 29 } else { 0 }
                | if flags & VLAN != 0 {
                    (1 << 16) | (flags >> 16)
                } else {
                    0
                },
            0,
            0,
            0,
            0,
        ];
    }
    let port = if mac == 2 { 15 } else { mac + 1 };
    [
        count
            | end
            | if ring.address64 != 0 {
                (addr >> 32) as u32 & 15
            } else {
                0
            },
        (port << 8) | (1 << 30) | ((queue & 63) << 16),
        (if flags & GSO != 0 { 1 << 31 } else { 0 })
            | if flags & CSUM != 0 { 7 << 28 } else { 0 }
            | if dsa && ring.version > 2 && flags & 128 != 0 {
                1 << 27
            } else {
                0
            },
        if flags & VLAN != 0 {
            (1 << 16) | (flags >> 16)
        } else {
            0
        },
        0,
        0,
    ]
}

struct Dev {
    eth: Ptr,
    mac: u32,
    dsa: bool,
    queues: u32,
}
impl Dev {
    // SAFETY: dev is a live net_device registered by this driver.
    unsafe fn from(dev: Ptr) -> Self {
        let (mut eth, mut mac, mut dsa, mut queues) = (null_mut(), 0, 0, 0);
        unsafe { fe_os_tx_dev(dev, &mut eth, &mut mac, &mut dsa, &mut queues) };
        Self {
            eth,
            mac,
            dsa: dsa != 0,
            queues,
        }
    }
}

unsafe fn ring(eth: Ptr) -> Ring {
    let mut r = MaybeUninit::uninit();
    // SAFETY: the C snapshot fully initializes r for the live Ethernet device.
    unsafe {
        fe_os_tx_ring(eth, r.as_mut_ptr());
        r.assume_init()
    }
}
unsafe fn packet(skb: Ptr) -> Packet {
    let mut p = MaybeUninit::uninit();
    // SAFETY: the C snapshot fully initializes p from a live skb.
    unsafe {
        fe_os_tx_packet(skb, p.as_mut_ptr());
        p.assume_init()
    }
}
struct Lock(Ptr);
impl Lock {
    unsafe fn acquire(eth: Ptr) -> Self {
        // SAFETY: eth is live and no caller already holds page_lock.
        unsafe { fe_os_tx_lock(eth) };
        Self(eth)
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: exactly balances acquire on the same thread.
        unsafe { fe_os_tx_unlock(self.0) };
    }
}

// SAFETY: index points to a CPU-owned, reserved entry in the live ring.
#[inline]
unsafe fn program(
    r: &Ring,
    index: Index,
    dev: &Dev,
    queue: u32,
    addr: u64,
    len: u32,
    flags: u32,
    last: bool,
) {
    unsafe {
        r.write(index, 0, addr as u32);
        let d = descriptor(r, dev.mac, dev.dsa, queue, addr, len, flags, last);
        r.write(index, 2, d[0]);
        r.write(index, 3, d[1]);
        if r.version > 1 {
            r.write(index, 4, d[2]);
            r.write(index, 5, d[3]);
            r.write(index, 6, d[4]);
            r.write(index, 7, d[5]);
        }
    }
}

// One QDMA descriptor can own a complete linear skb. Validate the entire
// reservation before mapping; there is no fallible step after mapping, so
// neither an initialized transaction nor rollback metadata is needed.
#[inline]
unsafe fn submit_linear(skb: Ptr, ndev: Ptr, dev: &Dev, r: &Ring, p: Packet) -> Option<()> {
    // SAFETY: page_lock and the active admission check keep the ring live;
    // the original packet remains owned by the caller until final publication.
    unsafe {
        let index = r.pointer_index(fe_os_tx_next(dev.eth))?;
        if r.at(index) == fe_os_tx_last(dev.eth) {
            return None;
        }
        let next_phys = r.read(index, 1);
        let next = r.physical_index(next_phys)?;
        if next == index {
            return None;
        }
        let mut addr = 0;
        if !fe_os_tx_map_skb(dev.eth, skb, -1, 0, p.head, &mut addr) {
            return None;
        }
        let flags = 128 | (p.flags & (CSUM | VLAN)) | (p.vlan << 16);
        program(r, index, dev, p.queue, addr, p.head, flags, true);
        r.buffers.add(index.0 as usize).write(Slot {
            data: skb,
            kind: 0,
            mac: dev.mac as u16,
            padding: 0,
            address: [addr, 0],
            length: [p.head, 0],
        });
        let kick = fe_os_tx_sent(ndev, skb, p.queue, p.len);
        fe_os_tx_publish(dev.eth, r.at(next), 1);
        if kick {
            mtk_w32(dev.eth, next_phys, r.ctx);
        }
        Some(())
    }
}

struct Transaction<'a> {
    eth: Ptr,
    r: &'a Ring,
    start: Index,
    tail: Index,
    buf: *mut Slot,
    descriptors: u32,
    part: u8,
    committed: bool,
}
impl<'a> Transaction<'a> {
    // SAFETY: TX lock held and ring initialized; no descriptor is published until commit.
    unsafe fn new(eth: Ptr, r: &'a Ring) -> Option<Self> {
        unsafe {
            let start = r.pointer_index(fe_os_tx_next(eth))?;
            if r.at(start) == fe_os_tx_last(eth) {
                return None;
            }
            let buf = r.buffers.add(start.0 as usize);
            buf.write(Slot::EMPTY);
            Some(Self {
                eth,
                r,
                start,
                tail: start,
                buf,
                descriptors: 1,
                part: 0,
                committed: false,
            })
        }
    }

    // Reserve the destination before mapping so any failed reservation owns no new DMA map.
    unsafe fn reserve(&mut self) -> Option<()> {
        if self.part < if self.r.qdma != 0 { 1 } else { 2 } {
            return Some(());
        }
        unsafe {
            let next = self.r.physical_index(self.r.read(self.tail, 1))?;
            if next == self.tail
                || next == self.start
                || self.r.at(next) == fe_os_tx_last(self.eth)
                || self.descriptors >= self.r.size - 1
            {
                return None;
            }
            self.tail = next;
            self.buf = self.r.buffers.add(next.0 as usize);
            self.buf.write(Slot::EMPTY);
            self.descriptors += 1;
            self.part = 0;
            Some(())
        }
    }

    unsafe fn add(
        &mut self,
        dev: &Dev,
        queue: u32,
        addr: u64,
        len: u32,
        flags: u32,
        last: bool,
        mapped: bool,
    ) {
        // SAFETY: reserve gave this transaction exclusive ownership of the tail.
        unsafe {
            program(self.r, self.tail, dev, queue, addr, len, flags, last);
            if self.r.qdma == 0 {
                let w = self.r.pdma_word(self.tail, 1);
                if self.part == 0 {
                    write_volatile(self.r.pdma_word(self.tail, 0), addr as u32);
                    write_volatile(
                        w,
                        ((len & self.r.max_len) << self.r.len_shift) | if last { LS0 } else { 0 },
                    );
                } else {
                    write_volatile(self.r.pdma_word(self.tail, 2), addr as u32);
                    write_volatile(
                        w,
                        read_volatile(w) | (len & self.r.max_len) | if last { LS1 } else { 0 },
                    );
                }
            }
            if mapped {
                let part = usize::from(self.part != 0);
                (*self.buf).address[part] = addr;
                (*self.buf).length[part] = len;
            }
            (*self.buf).data = DUMMY;
            self.part += 1;
            if last && self.r.qdma == 0 {
                self.part = 2;
            }
        }
    }

    // The packet/frame changes owners only after we have validated the next head.
    unsafe fn commit(
        &mut self,
        dev: &Dev,
        ndev: Ptr,
        data: Ptr,
        kind: u32,
        q: u32,
        bytes: u32,
    ) -> Option<()> {
        unsafe {
            let next_phys = self.r.read(self.tail, 1);
            let next = self.r.physical_index(next_phys)?;
            if self.part == 0 || next == self.tail || next == self.start {
                return None;
            }
            (*self.buf).data = data;
            (*self.buf).kind = kind;
            (*self.buf).mac = dev.mac as u16;
            let kick = kind != 0 || fe_os_tx_sent(ndev, data, q, bytes);
            fe_os_tx_publish(self.eth, self.r.at(next), self.descriptors);
            self.committed = true;
            if self.r.qdma == 0 {
                mtk_w32(self.eth, self.r.advance(self.tail).0, self.r.ctx);
            } else if kick {
                mtk_w32(self.eth, next_phys, self.r.ctx);
            }
            Some(())
        }
    }
}

impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        let mut i = self.start;
        // SAFETY: these slots were acquired and never published. Include failing tail.
        unsafe {
            for _ in 0..self.descriptors {
                unmap(
                    self.eth,
                    self.r.buffers.add(i.0 as usize),
                    null_mut(),
                    false,
                );
                self.r.write(i, 2, LS0 | OWN_CPU);
                if self.r.qdma == 0 {
                    write_volatile(self.r.pdma_word(i, 1), LS0 | OWN_CPU);
                }
                if i == self.tail {
                    break;
                }
                let Some(next) = self.r.physical_index(self.r.read(i, 1)) else {
                    break;
                };
                i = next;
            }
        }
    }
}

// Linux bounds frags by MAX_SKB_FRAGS. Bound recursion separately so a rare
// nested frag_list cannot exhaust the kernel stack during admission.
unsafe fn inspect(skb: Ptr, r: &Ring, depth: u8, inspect_frag_sizes: bool) -> Option<(u32, bool)> {
    if depth == 8 {
        return None;
    }
    unsafe {
        let p = packet(skb);
        let mut count = 1u32;
        let mut small = p.head < 16;
        if inspect_frag_sizes || p.flags & GSO != 0 {
            for i in 0..p.count {
                let size = fe_os_tx_frag_size(skb, i);
                small |= size < 16;
                count = count.checked_add(if p.flags & GSO != 0 {
                    size.div_ceil(core::num::NonZeroU32::new(r.max_len)?.get())
                } else {
                    1
                })?;
            }
        } else {
            count += p.count;
        }
        let mut child = p.children;
        while !child.is_null() {
            let (n, has_small) = inspect(child, r, depth + 1, inspect_frag_sizes)?;
            count = count.checked_add(n + 1)?;
            if count > r.size {
                return None;
            }
            small |= has_small;
            child = packet(child).next;
        }
        Some((count, small))
    }
}

// SAFETY: owns skb, holds page_lock, valid initialized ring. On failure
// Transaction returns every successful mapping without consuming the skb.
unsafe fn submit_skb(
    skb: Ptr,
    ndev: Ptr,
    dev: &Dev,
    r: &Ring,
    tso: bool,
    header: u32,
) -> Option<()> {
    unsafe {
        let top = packet(skb);
        let fraglist = top.flags & FRAGLIST != 0;
        let v4 = top.flags & TCP4 != 0;
        let mut current = skb;
        let mut child = top.children;
        let mut t = Transaction::new(dev.eth, r)?;
        let mut p = top;
        loop {
            let mut size = p.head;
            let mut offset = 0i32;
            let mut flags = 0;
            if current == skb || fraglist {
                flags = 128 | (p.flags & CSUM) | (top.flags & VLAN) | (top.vlan << 16);
                if tso {
                    flags |= GSO | CSUM;
                }
                if current != skb {
                    if !fe_os_tx_rewrite_head(skb, current, header, v4) {
                        return None;
                    }
                    offset = -(header as i32);
                    size = size.checked_add(header)?;
                } else if !child.is_null() && fraglist {
                    fe_os_tx_rewrite_length(skb, v4);
                }
            }

            for frag in -1..p.count as i32 {
                if frag >= 0 {
                    size = fe_os_tx_frag_size(current, frag as u32);
                    offset = 0;
                    flags = 0;
                }
                while size != 0 {
                    t.reserve()?;
                    let len = size.min(r.max_len);
                    let mut addr = 0;
                    if !fe_os_tx_map_skb(dev.eth, current, frag, offset, len, &mut addr) {
                        return None;
                    }
                    size -= len;
                    offset += len as i32;
                    let last =
                        size == 0 && frag + 1 == p.count as i32 && (fraglist || child.is_null());
                    t.add(dev, top.queue, addr, len, flags, last, true);
                }
            }

            if child.is_null() {
                break;
            }
            current = child;
            p = packet(child);
            child = p.next;
        }
        t.commit(dev, ndev, skb, 0, top.queue, top.len)
    }
}

// xmit_more only promises another attempt, not another successful map.
// A stop, BUSY or failed last packet must publish any earlier deferrals.
// SAFETY: the producer holds page_lock and next_free denotes the head
// after the last *committed* packet. Every commit included its wmb().
#[cold]
unsafe fn drain(eth: Ptr, r: &Ring) {
    unsafe {
        if r.qdma != 0 {
            if let Some(next) = r.pointer_index(fe_os_tx_next(eth)) {
                mtk_w32(eth, (r.physical as u32).wrapping_add(next.0 << r.shift), r.ctx);
            }
        }
    }
}

#[cold]
unsafe fn drop_and_drain(eth: Ptr, ndev: Ptr, skb: Ptr, r: &Ring) {
    // SAFETY: packet wasn't submitted. Transaction rollback completed
    // before entry. Do not depend on another xmit to ring the doorbell.
    unsafe {
        drain(eth, r);
        fe_os_tx_drop(ndev, skb);
    }
}

#[cold]
unsafe fn stop_and_recheck(eth: Ptr, ndev: Ptr, r: &Ring, watermark: u32) -> bool {
    // SAFETY: page_lock excludes all other producers. Completion can
    // return credits concurrently; the stop helper has a full barrier
    // paired with completion's barrier before its stopped-bit test.
    unsafe {
        fe_os_tx_stop(ndev);
        drain(eth, r);
        if fe_os_tx_space(eth) > watermark {
            fe_os_tx_wake(ndev);
            return false;
        }
    }
    true
}

// Keep protocol-specific GSO and scatter/gather processing out of the
// common submit function's register allocation and stack frame.
#[inline(never)]
unsafe fn submit_skb_list(mut skb: Ptr, ndev: Ptr, dev: &Dev, r: &Ring, p: Packet) {
    // SAFETY: active and locked ring; this function takes ownership of the skb.
    unsafe {
        let mut tso = false;
        let mut header = 0;
        if p.flags & GSO != 0 {
            header = fe_os_tx_tcp_headers(skb);
            let small = r.version == 1 && inspect(skb, r, 0, true).is_none_or(|(_, s)| s);
            let invalid_fraglist = p.flags & FRAGLIST != 0
                && (p.flags & ENCAP != 0
                    || fe_os_tx_page_len(skb).checked_sub(header) != Some(fe_os_tx_gso_size(skb))
                    || p.head <= header);
            if small || invalid_fraglist {
                if !fe_os_tx_segment(ndev, &mut skb) {
                    drop_and_drain(dev.eth, ndev, skb, r);
                    return;
                }
            } else if p.flags & FRAGLIST == 0 && p.flags & TCP != 0 {
                tso = true;
                if !fe_os_tx_mss(skb) {
                    fe_os_tx_gso_log(dev.eth, ndev);
                    drop_and_drain(dev.eth, ndev, skb, r);
                    return;
                }
            }
        }
        while !skb.is_null() {
            let next = packet(skb).next;
            fe_os_tx_unlink(skb);
            let need_linear =
                r.version == 1 && inspect(skb, r, 0, true).is_none_or(|(_, small)| small);
            if (need_linear && !fe_os_tx_linearize(skb))
                || submit_skb(skb, ndev, dev, r, tso, header).is_none()
            {
                drop_and_drain(dev.eth, ndev, skb, r);
            }
            skb = next;
        }
    }
}

fn linear_eligible(p: Packet, r: &Ring) -> bool {
    r.qdma != 0
        && p.next.is_null()
        && p.children.is_null()
        && p.count == 0
        && p.flags & GSO == 0
        && p.head != 0
        && p.head <= r.max_len
        && (r.version > 1 || p.head >= 16)
}

#[inline(always)]
unsafe fn submit_linear_begin(skb: Ptr, ndev: Ptr, b: &TxBegin) -> Option<bool> {
    // SAFETY: fe_os_tx_xmit_begin holds page_lock and validated ring liveness.
    // Reservation is checked completely before DMA mapping; no partial state
    // escapes on any None return.
    unsafe {
        let shift = u32::from(b.shift);
        let align_mask = (1usize << shift) - 1;
        let off = (b.next_free as usize).wrapping_sub(b.base as usize);
        let idx = off >> shift;
        if off & align_mask != 0 || idx >= b.size as usize || b.next_free == b.last_free {
            return None;
        }
        let desc = b.base.wrapping_byte_add(idx << shift).cast::<u32>();
        let next_phys = read_volatile(desc.add(1));
        let next_off = next_phys.wrapping_sub(b.physical) as usize;
        let next_idx = next_off >> shift;
        if next_off & align_mask != 0 || next_idx >= b.size as usize || next_idx == idx {
            return None;
        }
        let mapped = fe_os_tx_map_linear(b.eth, skb, b.head);
        if mapped.ok == 0 {
            return None;
        }
        let addr = mapped.addr;
        let len = b.head;
        let flags = b.flags;
        let mac = u32::from(b.mac);
        let count = (len & b.max_len) << u32::from(b.len_shift);
        write_volatile(desc, addr as u32);
        if b.version > 1 {
            let port = if mac == 2 { 15 } else { mac + 1 };
            let d0 = count
                | LS0
                | if b.bits & BEGIN_ADDR64 != 0 {
                    (addr >> 32) as u32 & 15
                } else {
                    0
                };
            let d1 = (port << 8) | (1 << 30) | ((b.queue & 63) << 16);
            let d2 = if flags & CSUM != 0 { 7 << 28 } else { 0 }
                | if b.bits & BEGIN_DSA != 0 && b.version > 2 {
                    1 << 27
                } else {
                    0
                };
            let d3 = if flags & VLAN != 0 {
                (1 << 16) | (flags >> 16)
            } else {
                0
            };
            write_volatile(desc.add(2), d0);
            write_volatile(desc.add(3), d1);
            write_volatile(desc.add(4), d2);
            write_volatile(desc.add(5), d3);
            write_volatile(desc.add(6), 0);
            write_volatile(desc.add(7), 0);
        } else {
            let d0 = count | LS0 | (1 << 14) | (b.queue & 15);
            let d1 = ((mac + 1) << 25)
                | if flags & CSUM != 0 { 7 << 29 } else { 0 }
                | if flags & VLAN != 0 {
                    (1 << 16) | (flags >> 16)
                } else {
                    0
                };
            write_volatile(desc.add(2), d0);
            write_volatile(desc.add(3), d1);
        }
        b.buffers.add(idx).write(Slot {
            data: skb,
            kind: 0,
            mac: u16::from(b.mac),
            padding: 0,
            address: [addr, 0],
            length: [len, 0],
        });
        let next_desc = b.base.wrapping_byte_add(next_idx << shift);
        Some(fe_os_tx_linear_commit(
            b.eth, ndev, skb, b.queue, b.len, next_desc, next_phys, b.ctx,
        ))
    }
}

#[cold]
#[inline(never)]
unsafe fn stop_after_linear(eth: Ptr, ndev: Ptr) {
    // SAFETY: caller transferred ownership of page_lock.
    unsafe {
        let _guard = Lock(eth);
        let r = ring(eth);
        stop_and_recheck(eth, ndev, &r, r.threshold);
    }
}

#[cold]
#[inline(never)]
unsafe fn drop_after_linear(eth: Ptr, ndev: Ptr, skb: Ptr) {
    // SAFETY: caller transferred ownership of page_lock.
    unsafe {
        let _guard = Lock(eth);
        let r = ring(eth);
        drop_and_drain(eth, ndev, skb, &r);
    }
}

#[cold]
#[inline(never)]
unsafe fn start_xmit_slow(mut skb: Ptr, ndev: Ptr, eth: Ptr, mac: u32, dsa: bool) -> i32 {
    // SAFETY: fe_os_tx_xmit_begin holds page_lock and verified active/ring state.
    unsafe {
        let _guard = Lock(eth);
        let dev = Dev {
            eth,
            mac,
            dsa,
            queues: 0,
        };
        let r = ring(eth);
        let mut p = packet(skb);
        let required = if p.children.is_null() && p.flags & GSO == 0 {
            p.count + 1
        } else {
            let Some((required, _)) = inspect(skb, &r, 0, false) else {
                drop_and_drain(eth, ndev, skb, &r);
                return 0;
            };
            required
        };
        if fe_os_tx_space(eth) <= required && stop_and_recheck(eth, ndev, &r, required) {
            fe_os_tx_full_log(eth, ndev);
            return 16;
        }
        if p.flags & VLAN != 0 && fe_os_tx_vlan_needs_push(skb) {
            skb = fe_os_tx_vlan_push(skb);
            if skb.is_null() {
                drop_and_drain(eth, ndev, skb, &r);
                return 0;
            }
            p = packet(skb);
        }
        if linear_eligible(p, &r) {
            if submit_linear(skb, ndev, &dev, &r, p).is_none() {
                drop_and_drain(eth, ndev, skb, &r);
            }
        } else {
            submit_skb_list(skb, ndev, &dev, &r, p);
        }
        if fe_os_tx_space(eth) <= r.threshold {
            stop_and_recheck(eth, ndev, &r, r.threshold);
        }
        0
    }
}

/// # Safety
/// Linux supplies a live skb and registered netdev; successful return consumes skb,
/// while NETDEV_TX_BUSY leaves the original skb owned by the networking stack.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_start_xmit(skb: Ptr, ndev: Ptr) -> i32 {
    unsafe {
        let mut b = MaybeUninit::<TxBegin>::uninit();
        if !fe_os_tx_xmit_begin(ndev, skb, b.as_mut_ptr()) {
            return 0;
        }
        let b = b.assume_init_ref();
        if b.bits & BEGIN_LINEAR != 0 {
            match submit_linear_begin(skb, ndev, b) {
                Some(true) => return 0,
                Some(false) => {
                    stop_after_linear(b.eth, ndev);
                    return 0;
                }
                None => {
                    drop_after_linear(b.eth, ndev, skb);
                    return 0;
                }
            }
        }
        start_xmit_slow(skb, ndev, b.eth, u32::from(b.mac), b.bits & BEGIN_DSA != 0)
    }
}

/// # Safety
/// Linux supplies a registered device and a live, borrowed skb.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_select_queue(ndev: Ptr, skb: Ptr, _sub: Ptr) -> u16 {
    unsafe {
        let dev = Dev::from(ndev);
        let q = if dev.dsa {
            fe_os_tx_queue(skb) + 3
        } else {
            dev.mac
        };
        if q < dev.queues { q as u16 } else { 0 }
    }
}

/// # Safety
/// Frame remains live until ownership transfers. RX callers must supply frames
/// whose pages belong to this device's bidirectionally mapped page pool.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_xdp_submit_frame(
    eth: Ptr,
    frame: Ptr,
    ndev: Ptr,
    mapped: bool,
) -> i32 {
    unsafe {
        let dev = Dev::from(ndev);
        let count = fe_os_tx_xdp_count(frame);
        let _guard = Lock::acquire(eth);
        if !fe_os_tx_active(eth, dev.mac) {
            return BUSY;
        }
        let r = ring(eth);
        if r.size < 2 || fe_os_tx_space(eth) <= 1 + count {
            return BUSY;
        }
        let Some(mut t) = Transaction::new(eth, &r) else {
            return NOMEM;
        };
        for frag in -1..count as i32 {
            if t.reserve().is_none() {
                return NOMEM;
            }
            let len = fe_os_tx_xdp_size(frame, frag);
            let mut addr = 0;
            if len > r.max_len || !fe_os_tx_map_xdp(eth, frame, frag, len, mapped, &mut addr) {
                return NOMEM;
            }
            t.add(
                &dev,
                dev.mac,
                addr,
                len,
                if frag < 0 { 128 } else { 0 },
                frag + 1 == count as i32,
                mapped,
            );
        }
        if t.commit(&dev, ndev, frame, if mapped { 2 } else { 1 }, dev.mac, 0)
            .is_some()
        {
            0
        } else {
            NOMEM
        }
    }
}

/// # Safety
/// Linux provides num valid frame pointers in frames. Only the returned prefix
/// transfers to the driver.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_xdp_xmit(
    ndev: Ptr,
    num: i32,
    frames: *const Ptr,
    flags: u32,
) -> i32 {
    if flags & !1 != 0 || num < 0 {
        return -22;
    }
    unsafe {
        let dev = Dev::from(ndev);
        let mut done = 0;
        while done < num {
            if mtk_xdp_submit_frame(dev.eth, *frames.add(done as usize), ndev, true) != 0 {
                break;
            }
            done += 1;
        }
        fe_os_tx_xdp_stats(ndev, done, num - done);
        done
    }
}

/// # Safety
/// Slot is exclusively owned by caller: unpublished, reclaimed by TX NAPI, or
/// drained with DMA stopped. Bulk must be initialized whenever non-null.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_tx_unmap(eth: Ptr, buf: Ptr, bulk: Ptr, napi: bool) {
    // SAFETY: kernel caller supplies exclusive ownership of an initialized slot.
    unsafe { unmap(eth, buf.cast(), bulk, napi) };
}

#[inline]
unsafe fn unmap(eth: Ptr, buf: *mut Slot, bulk: Ptr, napi: bool) {
    // SAFETY: descriptor ownership excludes producer reuse up to the release;
    // teardown also joins both TX NAPI and hardware. No MMIO accesses here.
    unsafe {
        let s = &mut *buf;
        if s.length[0] != 0 {
            fe_os_tx_release_map(eth, s.address[0], s.length[0]);
            s.length[0] = 0;
        }
        if s.length[1] != 0 {
            fe_os_tx_release_map(eth, s.address[1], s.length[1]);
            s.length[1] = 0;
        }
        let data = s.data;
        s.data = null_mut();
        if !data.is_null() && data != DUMMY {
            if s.kind == 0 {
                fe_os_tx_return_skb(data, napi);
            } else {
                // TX NAPI is not the page pool's RX NAPI. The generic
                // bulk API checks locality before lockless recycling.
                fe_os_tx_return_xdp(data, bulk);
            }
        }
    }
}

#[repr(C)]
struct Completion {
    queue: Ptr,
    bytes: u32,
}

struct Completions {
    queue: Ptr,
    packets: u32,
    bytes: u32,
    total_packets: u32,
    total_bytes: u32,
}
impl Completions {
    #[inline(always)]
    unsafe fn record(&mut self, comp: Completion) {
        self.total_packets += 1;
        self.total_bytes = self.total_bytes.wrapping_add(comp.bytes);
        if comp.queue.is_null() {
            return;
        }
        if self.queue != comp.queue {
            if !self.queue.is_null() {
                // SAFETY: queue belongs to the live skb netdev and remains stable through the poll.
                unsafe { fe_os_tx_bql(self.queue, self.packets, self.bytes) };
            }
            self.queue = comp.queue;
            self.packets = 0;
            self.bytes = 0;
        }
        self.packets += 1;
        self.bytes = self.bytes.wrapping_add(comp.bytes);
    }

    #[inline(always)]
    fn total_packed(&self) -> u64 {
        (self.total_packets as u64) | ((self.total_bytes as u64) << 32)
    }
}

#[cold]
#[inline(never)]
unsafe fn wake_halted(eth: Ptr, halted: u32, threshold: u32) {
    // Only contend with TX submission on the uncommon wake edge.
    // Recheck admission under the same lock as the port close.
    unsafe {
        let _guard = Lock::acquire(eth);
        if fe_os_tx_space(eth) > threshold {
            for i in 0..3 {
                if halted & (1 << i) != 0 && fe_os_tx_active(eth, i) {
                    fe_os_tx_wake(fe_os_tx_netdev(eth, i));
                }
            }
        }
    }
}

#[inline(always)]
fn dma_read_barrier() {
    #[cfg(target_arch = "aarch64")]
    // SAFETY: ARM64 Linux dma_rmb() uses dmb oshld. No nomem option:
    // this is both the device-load barrier and a compiler memory barrier.
    unsafe {
        core::arch::asm!("dmb oshld", options(nostack, preserves_flags));
    }
    #[cfg(not(target_arch = "aarch64"))]
    core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire);
}

#[cold]
#[inline(never)]
unsafe fn poll_tx_pdma(eth: Ptr, mut budget: i32, p: &TxPoll) -> i32 {
    unsafe {
        let initial_budget = budget;
        let producer = p.producer;
        let mut cursor = p.cursor;
        let mut completion = Completions {
            queue: null_mut(),
            packets: 0,
            bytes: 0,
            total_packets: 0,
            total_bytes: 0,
        };
        let mut bulk = Bulk([MaybeUninit::uninit(); 256]);
        let bulk_ptr = (&mut bulk as *mut Bulk).cast::<c_void>();
        let mut bulk_initialized = false;
        let mut last_free = null_mut();
        let mut reclaimed = 0u32;
        for _ in 0..p.size {
            if cursor == producer || budget <= 0 || cursor >= p.size {
                break;
            }
            let idx = cursor as usize;
            let next = if cursor + 1 == p.size { 0 } else { cursor + 1 };
            dma_read_barrier();
            let b = p.buffers.add(idx);
            let data = read_volatile(core::ptr::addr_of!((*b).data));
            if data.is_null() {
                break;
            }
            if data != DUMMY && (*b).kind == 0 {
                let len1 = (*b).length[1];
                if len1 != 0 {
                    fe_os_tx_release_map(eth, (*b).address[1], len1);
                    (*b).length[1] = 0;
                }
                let addr0 = (*b).address[0];
                let len0 = (*b).length[0];
                (*b).length[0] = 0;
                (*b).data = null_mut();
                let comp = fe_os_tx_reclaim_skb(eth, data, 0, addr0, len0);
                completion.record(comp);
                budget -= 1;
            } else {
                if data != DUMMY {
                    if !bulk_initialized {
                        fe_os_tx_bulk_init(bulk_ptr);
                        bulk_initialized = true;
                    }
                    budget -= 1;
                }
                unmap(eth, b, bulk_ptr, true);
            }
            last_free = p.base.wrapping_byte_add(idx << p.shift);
            reclaimed += 1;
            cursor = next;
        }
        if bulk_initialized {
            fe_os_tx_bulk_flush(bulk_ptr);
        }
        let halted = fe_os_tx_poll_end_pdma(
            eth,
            last_free,
            completion.queue,
            cursor,
            reclaimed,
            completion.packets,
            completion.bytes,
            completion.total_packed(),
        );
        if halted != 0 {
            wake_halted(eth, halted, p.threshold);
        }
        initial_budget - budget
    }
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
unsafe fn poll_tx_qdma_slow(
    eth: Ptr,
    p: &TxPoll,
    initial_budget: i32,
    mut budget: i32,
    mut cursor: u32,
    mut prev_opt: Option<usize>,
    mut last_free: Ptr,
    mut reclaimed: u32,
    bql: &BqlState,
) -> i32 {
    unsafe {
        let base = p.base;
        let buffers = p.buffers;
        let phys_base = p.physical;
        let size = p.size as usize;
        let shift = p.shift;
        let align_mask = (1usize << shift) - 1;
        let producer = p.producer;
        let mut completion = Completions {
            queue: bql.queue,
            packets: bql.bql_pkts,
            bytes: bql.bql_bytes,
            total_packets: bql.total_pkts,
            total_bytes: bql.total_bytes,
        };
        let mut bulk = Bulk([MaybeUninit::uninit(); 256]);
        let bulk_ptr = (&mut bulk as *mut Bulk).cast::<c_void>();
        let mut bulk_initialized = false;
        while reclaimed < p.size {
            if cursor == producer || budget <= 0 {
                break;
            }
            let Some(prev) = prev_opt else {
                break;
            };
            let next = read_volatile(base.wrapping_byte_add(prev << shift).cast::<u32>().add(1));
            let off = next.wrapping_sub(phys_base) as usize;
            let idx = off >> shift;
            if off & align_mask != 0 || idx >= size {
                break;
            }
            let desc = base.wrapping_byte_add(idx << shift);
            if read_volatile(desc.cast::<u32>().add(2)) & OWN_CPU == 0 {
                break;
            }
            dma_read_barrier();
            let b = buffers.add(idx);
            let data = read_volatile(core::ptr::addr_of!((*b).data));
            if data.is_null() {
                break;
            }
            if data != DUMMY && (*b).kind == 0 {
                let addr = (*b).address[0];
                let len = (*b).length[0];
                let mac = u32::from((*b).mac);
                (*b).length[0] = 0;
                (*b).data = null_mut();
                let comp = fe_os_tx_reclaim_skb(eth, data, mac, addr, len);
                completion.record(comp);
                budget -= 1;
            } else {
                if data != DUMMY {
                    if !bulk_initialized {
                        fe_os_tx_bulk_init(bulk_ptr);
                        bulk_initialized = true;
                    }
                    budget -= 1;
                }
                unmap(eth, b, bulk_ptr, true);
            }
            last_free = desc;
            reclaimed += 1;
            cursor = next;
            prev_opt = Some(idx);
        }
        if bulk_initialized {
            fe_os_tx_bulk_flush(bulk_ptr);
        }
        let halted = fe_os_tx_poll_end_qdma(
            eth,
            last_free,
            completion.queue,
            cursor,
            reclaimed,
            completion.packets,
            completion.bytes,
            completion.total_packed(),
        );
        if halted != 0 {
            wake_halted(eth, halted, p.threshold);
        }
        initial_budget - budget
    }
}

/// # Safety
/// Only the TX NAPI poller can reclaim a running ring; it shares descriptor
/// publication with the producer via device ownership and free-count ordering.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_poll_tx(eth: Ptr, budget: i32) -> i32 {
    unsafe {
        let mut snap = MaybeUninit::<TxPoll>::uninit();
        fe_os_tx_poll_begin(eth, snap.as_mut_ptr());
        let p = snap.assume_init_ref();
        if p.qdma == 0 {
            return poll_tx_pdma(eth, budget, p);
        }
        let initial_budget = budget;
        let mut remaining = budget;
        let base = p.base;
        let buffers = p.buffers;
        let phys_base = p.physical;
        let size = p.size as usize;
        let shift = p.shift;
        let align_mask = (1usize << shift) - 1;
        let producer = p.producer;
        let mut cursor = p.cursor;
        let mut prev_opt = {
            let off = cursor.wrapping_sub(phys_base) as usize;
            let n = off >> shift;
            if off & align_mask == 0 && n < size {
                Some(n)
            } else {
                None
            }
        };
        let mut last_free = null_mut();
        let mut reclaimed = 0u32;
        let mut bql = BqlState {
            queue: null_mut(),
            bql_pkts: 0,
            bql_bytes: 0,
            total_pkts: 0,
            total_bytes: 0,
        };
        let mut has_bql = false;
        let mut idxs = [MaybeUninit::<u32>::uninit(); RECLAIM_BATCH];
        let mut items = [MaybeUninit::<ReclaimItem>::uninit(); RECLAIM_BATCH];

        // Bound processed slots even if hardware reports an invalid/cyclic pointer.
        while cursor != producer && remaining > 0 && reclaimed < p.size {
            let cap = (remaining as usize)
                .min(RECLAIM_BATCH)
                .min((p.size - reclaimed) as usize);
            let mut scanned = 0usize;
            let mut scan_cursor = cursor;
            let mut scan_prev = prev_opt;
            while scanned < cap && scan_cursor != producer {
                let Some(prev) = scan_prev else {
                    break;
                };
                let next =
                    read_volatile(base.wrapping_byte_add(prev << shift).cast::<u32>().add(1));
                let off = next.wrapping_sub(phys_base) as usize;
                let idx = off >> shift;
                if off & align_mask != 0 || idx >= size {
                    break;
                }
                let desc = base.wrapping_byte_add(idx << shift);
                if read_volatile(desc.cast::<u32>().add(2)) & OWN_CPU == 0 {
                    break;
                }
                idxs.get_unchecked_mut(scanned).write(idx as u32);
                scanned += 1;
                scan_cursor = next;
                scan_prev = Some(idx);
            }
            if scanned == 0 {
                break;
            }
            // One acquire-load barrier orders all scanned OWN_CPU observations
            // before any CPU-owned Slot reads in this batch.
            dma_read_barrier();

            let mut n_skbs = 0usize;
            let mut stopped_early = false;
            for i in 0..scanned {
                let idx = idxs.get_unchecked(i).assume_init() as usize;
                let b = buffers.add(idx);
                let data = read_volatile(core::ptr::addr_of!((*b).data));
                if data.is_null() {
                    stopped_early = true;
                    break;
                }
                if data != DUMMY && (*b).kind == 0 {
                    let addr = (*b).address[0];
                    let len = (*b).length[0];
                    let mac = u32::from((*b).mac);
                    (*b).length[0] = 0;
                    (*b).data = null_mut();
                    items.get_unchecked_mut(n_skbs).write(ReclaimItem {
                        skb: data,
                        addr,
                        len,
                        mac,
                    });
                    n_skbs += 1;
                } else {
                    if n_skbs != 0 {
                        let last_idx = idxs.get_unchecked(n_skbs - 1).assume_init() as usize;
                        last_free = base.wrapping_byte_add(last_idx << shift);
                        reclaimed += n_skbs as u32;
                        cursor = phys_base.wrapping_add((last_idx as u32) << shift);
                        prev_opt = Some(last_idx);
                        remaining -= n_skbs as i32;
                        fe_os_tx_reclaim_skb_batch(
                            eth,
                            items.as_ptr().cast(),
                            n_skbs as u32,
                            &mut bql,
                        );
                    }
                    return poll_tx_qdma_slow(
                        eth,
                        p,
                        initial_budget,
                        remaining,
                        cursor,
                        prev_opt,
                        last_free,
                        reclaimed,
                        &bql,
                    );
                }
            }

            if n_skbs != 0 {
                let last_idx = idxs.get_unchecked(n_skbs - 1).assume_init() as usize;
                last_free = base.wrapping_byte_add(last_idx << shift);
                reclaimed += n_skbs as u32;
                cursor = phys_base.wrapping_add((last_idx as u32) << shift);
                prev_opt = Some(last_idx);
                remaining -= n_skbs as i32;
            }

            if stopped_early
                || cursor == producer
                || remaining <= 0
                || reclaimed >= p.size
                || scanned < cap
            {
                let halted = fe_os_tx_reclaim_finish_qdma(
                    eth,
                    items.as_ptr().cast(),
                    n_skbs as u32,
                    last_free,
                    cursor,
                    reclaimed,
                    if has_bql { &mut bql } else { null_mut() },
                );
                if halted != 0 {
                    wake_halted(eth, halted, p.threshold);
                }
                return initial_budget - remaining;
            }
            if n_skbs != 0 {
                fe_os_tx_reclaim_skb_batch(eth, items.as_ptr().cast(), n_skbs as u32, &mut bql);
                has_bql = true;
            }
        }

        let halted = fe_os_tx_reclaim_finish_qdma(
            eth,
            core::ptr::null(),
            0,
            last_free,
            cursor,
            reclaimed,
            if has_bql { &mut bql } else { null_mut() },
        );
        if halted != 0 {
            wake_halted(eth, halted, p.threshold);
        }
        // All logical packets consume this poll's budget, even when a
        // burst contains *only* XDP frames. SKB-only BQL/DIM accounting
        // must not accidentally complete NAPI with work left behind.
        initial_budget - remaining
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring_fixture(version: u32, qdma: bool) -> Ring {
        Ring {
            base: null_mut(),
            pdma: null_mut(),
            buffers: null_mut(),
            physical: 0xffff_ffc0,
            size: 8,
            shift: if version > 1 { 5 } else { 4 },
            max_len: if version > 1 { 0xffff } else { 0x3fff },
            len_shift: if version > 1 { 8 } else { 16 },
            version,
            qdma: qdma as u32,
            address64: (version > 2) as u32,
            ctx: 0,
            crx: 0,
            drx: 0,
            threshold: 0,
        }
    }

    #[test]
    fn address_validation_checks_width_alignment_and_index() {
        let r = ring_fixture(2, true);
        assert!(r.physical_index(0xffff_ffc0) == Some(Index(0)));
        assert!(r.physical_index(0xffff_ffdf).is_none());
        assert!(r.physical_index(0xffff_ffa0).is_none());
        assert!(r.physical_index(0) == Some(Index(2)));
        assert!(r.physical_index(0xc0).is_none());
        assert!(r.advance(Index(7)) == Index(0));
    }

    #[test]
    fn v1_descriptor_known_words() {
        let r = ring_fixture(1, false);
        assert_eq!(
            descriptor(
                &r,
                1,
                true,
                17,
                0xdeadbeef,
                1500,
                GSO | CSUM | VLAN | (0x1234 << 16),
                true
            ),
            [0x45dc4001, 0xf4011234, 0, 0, 0, 0],
        );
    }

    #[test]
    fn v2_and_v3_descriptor_known_words() {
        let r = ring_fixture(2, true);
        assert_eq!(
            descriptor(
                &r,
                0,
                true,
                18,
                0xdeadbeef,
                1500,
                128 | CSUM | VLAN | (0x321 << 16),
                false
            ),
            [0x0005dc00, 0x40120100, 0x70000000, 0x10321, 0, 0],
        );
        let r = ring_fixture(3, true);
        assert_eq!(
            descriptor(
                &r,
                2,
                true,
                63,
                0x000b_dead_beef,
                65535,
                128 | GSO | CSUM,
                true
            ),
            [0x40ffff0b, 0x403f0f00, 0xf8000000, 0, 0, 0],
        );
        assert_eq!(
            descriptor(&r, 2, true, 63, 0x000b_dead_beef, 1, 0, true),
            [0x4000010b, 0x403f0f00, 0, 0, 0, 0],
        );
    }
}

#[cfg(test)]
#[path = "../tests/tx-ownership.rs"]
mod ownership;

#[cfg(all(test, fe_tx_reference))]
mod reference {
    use super::*;
    unsafe extern "C" {
        fn tx_reference(
            out: *mut u32,
            version: u32,
            max_len: u32,
            len_shift: u32,
            address64: u32,
            mac: u32,
            dsa: u32,
            qid: u32,
            addr: u64,
            len: u32,
            flags: u32,
            last: u32,
        );
    }

    #[test]
    fn exact_stock_descriptor_encoders() {
        let mut random = 0x7d36_a98e_10c6_40a1u64;
        for version in 1..=3 {
            for _ in 0..8192 {
                random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
                let mac = ((random >> 60) % 3) as u32;
                let dsa = random >> 59 & 1 != 0;
                let qid = (random >> 52 & 63) as u32;
                let addr = random & 0x000f_ffff_ffff;
                let len = (random >> 16 & 0xffff) as u32;
                let flags = (random >> 32) as u32;
                let last = flags & 2 != 0;
                let flags = if flags & 128 != 0 {
                    flags
                } else {
                    flags & !(GSO | CSUM | VLAN)
                };
                let (max_len, len_shift) = if version == 1 {
                    (0x3fff, 16)
                } else {
                    (0xffff, 8)
                };
                let r = Ring {
                    base: null_mut(),
                    pdma: null_mut(),
                    buffers: null_mut(),
                    physical: 0,
                    size: 0,
                    shift: 0,
                    max_len,
                    len_shift,
                    version,
                    qdma: 1,
                    address64: (version == 3) as u32,
                    ctx: 0,
                    crx: 0,
                    drx: 0,
                    threshold: 0,
                };
                let mut expected = [0; 6];
                // SAFETY: reference writes exactly six initialized words into expected.
                unsafe {
                    tx_reference(
                        expected.as_mut_ptr(),
                        version,
                        max_len,
                        len_shift,
                        r.address64,
                        mac,
                        dsa as u32,
                        qid,
                        addr,
                        len,
                        flags,
                        last as u32,
                    );
                }
                assert_eq!(
                    descriptor(&r, mac, dsa, qid, addr, len, flags, last),
                    expected
                );
            }
        }
    }
}
