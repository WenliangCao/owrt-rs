// SPDX-License-Identifier: GPL-2.0-only
//! WO's Linux boundary. The hardware owner publishes one pinned State. Linux
//! owns the mutex, completion, BH spin lock, tasklet, and IRQ.
//! Rust owns the command, mappings, and descriptor lifetime up to reset.

use super::{
    ALL_INT, CPU_IDX, DONE, EHWPOISON, EINVAL, EIO, ENODEV, ENOMEM, FRAME, HEADER, IRQ_MASK, LAST,
    MODULE_WO, RX_BASE, Rx, SLOTS, TX_BASE, Target, Tx, program, protocol, stop_cpu,
};
use core::{
    cell::UnsafeCell,
    ffi::{CStr, c_char, c_void},
    marker::PhantomData,
    ptr::{self, null, null_mut},
    slice,
    sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering},
};
use protocol::{Reply, Window};

type Handle = *mut c_void;

unsafe extern "C" {
    fn wed_wo_zalloc(size: usize) -> Handle;
    fn wed_wo_free(ptr: Handle);
    fn wed_wo_context(hw: Handle, wo: Handle) -> Handle;
    fn wed_wo_publish(hw: Handle, wo: Handle);
    fn wed_wo_current(hw: Handle) -> Handle;
    fn wed_wo_rx_capable(dev: Handle) -> bool;
    fn wed_wo_get(dev: Handle) -> Handle;
    fn wed_wo_regs(c: Handle) -> i32;
    fn wed_wo_irq_request(c: Handle) -> i32;
    fn wed_wo_irq_release(c: Handle);
    fn wed_wo_schedule(c: Handle);
    fn wed_wo_read(c: Handle, boot: bool, reg: u32, val: *mut u32) -> i32;
    fn wed_wo_write(c: Handle, boot: bool, reg: u32, val: u32) -> i32;
    fn wed_wo_wmb();
    fn wed_wo_rmb();
    fn wed_wo_coherent(c: Handle, addr: *mut u64) -> *mut u32;
    fn wed_wo_free_coherent(c: Handle, ptr: *mut u32, addr: u64);
    fn wed_wo_page(large: bool, slots: *mut u8) -> *mut u8;
    fn wed_wo_put(ptr: *const u8);
    fn wed_wo_same_page(a: *const u8, b: *const u8) -> bool;
    fn wed_wo_map(c: Handle, rx: bool, ptr: *mut u8, addr: *mut u64) -> i32;
    fn wed_wo_unmap(c: Handle, rx: bool, ptr: *mut u8, addr: u64);
    fn wed_wo_sync(c: Handle, rx: bool, addr: u64, cpu: bool);
    fn wed_wo_tx_lock(c: Handle);
    fn wed_wo_tx_unlock(c: Handle);
    fn wed_wo_reply_lock(c: Handle);
    fn wed_wo_reply_unlock(c: Handle);
    fn wed_wo_reinit(c: Handle);
    fn wed_wo_complete(c: Handle);
    fn wed_wo_wait(c: Handle, seconds: u32) -> bool;
    fn wed_wo_timeout(c: Handle, cmd: i32, seq: u16);
    fn wed_wo_stats(c: Handle, bytes: *const u8);
    fn wed_wo_log(c: Handle, bytes: *const u8, len: i32);
    fn wed_wo_profile(c: Handle, sn: u32, total: u32, rro: u32, module: u32);
    fn wed_wo_target(c: Handle, version: *mut u32, index: *mut u32, mt7981: *mut bool);
    fn wed_wo_region(c: Handle, name: *const c_char, reserved: bool, out: *mut Window) -> i32;
    fn wed_wo_download(start: u32, src: *const u8, len: usize) -> i32;
    fn wed_wo_request(
        c: Handle,
        name: *const c_char,
        fw: *mut *const c_void,
        bytes: *mut *const u8,
        len: *mut usize,
    ) -> i32;
    fn wed_wo_release(fw: *const c_void);
    fn wed_wo_fw_log(c: Handle, trailer: *const u8);
    fn wed_wo_scratch(c: Handle, value: u32) -> i32;
    fn wed_wo_wait_scratch(c: Handle, interval: u32, timeout: u32) -> i32;
}

fn status(ret: i32) -> Result<(), i32> {
    match ret {
        0 => Ok(()),
        n if n < 0 => Err(n),
        _ => Err(EIO),
    }
}

/// Owns request_firmware's reference until the final register write.
pub(super) struct Firmware {
    handle: *const c_void,
    bytes: *const u8,
    len: usize,
}

impl Firmware {
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: request_firmware returns immutable linear data valid until
        // release_firmware. The constructor checked the pointer and length.
        unsafe { slice::from_raw_parts(self.bytes, self.len) }
    }
}

impl Drop for Firmware {
    fn drop(&mut self) {
        // SAFETY: sole owner, paired with the successful request.
        unsafe { wed_wo_release(self.handle) };
    }
}

/// A device tree window plus a private capability to map exactly its range.
pub(super) struct Resource(Window);
impl Resource {
    pub fn region(&self) -> Window {
        self.0
    }

    pub fn download(&self, bytes: &[u8]) -> Result<(), i32> {
        if bytes.is_empty() || bytes.len() > self.0.size as usize {
            return Err(EINVAL);
        }
        // SAFETY: the platform only constructs a Resource from the WO device
        // tree. The image may supply data, never an arbitrary I/O address.
        status(unsafe { wed_wo_download(self.0.start, bytes.as_ptr(), bytes.len()) })
    }
}

pub(super) struct Bus(Handle);

impl Bus {
    pub fn target(&self) -> (u32, u32, bool) {
        let (mut version, mut index, mut mt7981) = (0, 0, false);
        // SAFETY: the attached hardware and its referenced node outlive Bus.
        unsafe { wed_wo_target(self.0, &mut version, &mut index, &mut mt7981) };
        (version, index, mt7981)
    }

    pub fn window(&self, name: &CStr, reserved: bool) -> Result<Resource, i32> {
        let mut window = Window { start: 0, size: 0 };
        // SAFETY: valid name, checked device tree resource and writable output.
        status(unsafe { wed_wo_region(self.0, name.as_ptr(), reserved, &mut window) })?;
        Ok(Resource(window))
    }

    pub fn scratch(&self, value: u32) -> Result<(), i32> {
        // SAFETY: the WED register map is pinned by the attachment.
        status(unsafe { wed_wo_scratch(self.0, value) })
    }

    pub fn wait_scratch(&self, interval: u32, timeout: u32) -> Result<(), i32> {
        // SAFETY: the only caller is an attach in sleepable context.
        status(unsafe { wed_wo_wait_scratch(self.0, interval, timeout) })
    }

    pub fn firmware(&self, name: &'static CStr) -> Result<Firmware, i32> {
        let mut fw = Firmware {
            handle: null(),
            bytes: null(),
            len: 0,
        };
        // SAFETY: C takes a NUL-terminated firmware name and writes disjoint
        // outputs on success. release_firmware(NULL) is allowed on failure.
        status(unsafe {
            wed_wo_request(
                self.0,
                name.as_ptr(),
                &mut fw.handle,
                &mut fw.bytes,
                &mut fw.len,
            )
        })?;
        if fw.bytes.is_null() || fw.len > isize::MAX as usize {
            return Err(EINVAL);
        }
        Ok(fw)
    }

    pub fn log_firmware(&self, trailer: &[u8; 36]) {
        // SAFETY: the bounded fields printed by Linux are within this trailer.
        unsafe { wed_wo_fw_log(self.0, trailer.as_ptr()) };
    }

    fn reg(&self, boot: bool, offset: u32) -> Result<u32, i32> {
        let mut value = 0;
        // SAFETY: setup validated both syscon handles. Linux owns the lock.
        status(unsafe { wed_wo_read(self.0, boot, offset, &mut value) })?;
        Ok(value)
    }
    pub fn read(&self, offset: u32) -> Result<u32, i32> {
        self.reg(false, offset)
    }
    pub fn boot_read(&self, offset: u32) -> Result<u32, i32> {
        self.reg(true, offset)
    }
    pub fn write(&self, offset: u32, value: u32) -> Result<(), i32> {
        // SAFETY: as for reg, targeting the CCIF syscon.
        status(unsafe { wed_wo_write(self.0, false, offset, value) })
    }
    pub fn boot_write(&self, offset: u32, value: u32) -> Result<(), i32> {
        // SAFETY: as for reg, targeting the boot syscon.
        status(unsafe { wed_wo_write(self.0, true, offset, value) })
    }
    pub fn publish(&self) {
        // SAFETY: Linux write barrier, no pointer arguments.
        unsafe { wed_wo_wmb() };
    }
    pub fn consume(&self) {
        // SAFETY: Linux coherent DMA read barrier.
        unsafe { wed_wo_rmb() };
    }
    pub fn wait(&self, seconds: u32) -> bool {
        // SAFETY: initialized completion, sole waiter owns the TX mutex.
        unsafe { wed_wo_wait(self.0, seconds) }
    }
    pub fn timeout(&self, cmd: i32, seq: u16) {
        // SAFETY: diagnostic contains only scalars.
        unsafe { wed_wo_timeout(self.0, cmd, seq) };
    }
    pub fn log(&self, bytes: &[u8]) {
        if !bytes.is_empty() && bytes.len() <= FRAME {
            // SAFETY: precision limits the read to the actual message.
            unsafe { wed_wo_log(self.0, bytes.as_ptr(), bytes.len() as i32) };
        }
    }
    pub fn profile(&self, [sn, total, rro, module]: [u32; 4]) {
        // SAFETY: only scalars, printed synchronously.
        unsafe { wed_wo_profile(self.0, sn, total, rro, module) };
    }
    fn stats(&self, payload: &[u8]) {
        for entry in protocol::stats(payload) {
            // SAFETY: C copies one complete record to aligned stack storage.
            // mt76's RCU callback consumes it synchronously, including from BH.
            unsafe { wed_wo_stats(self.0, entry.as_ptr()) };
        }
    }
}

/// The caller's message is read only by the copy into the selected TX buffer.
pub(super) struct Payload<'a> {
    data: *const u8,
    len: usize,
    borrow: PhantomData<&'a [u8]>,
}

impl Payload<'_> {
    pub fn len(&self) -> usize {
        self.len
    }
}

// Direction is part of the type for the entire mapping lifetime. In
// particular, only RX can borrow a device-written fragment as a byte slice.
pub(super) type TxRing = Ring<false>;
pub(super) type RxRing = Ring<true>;

// 32 KiB compound pages hold 21 cache-line-aligned frames on arm64. With
// 16 or more free slots, eight 4 KiB pages cannot use less memory. A mapping owns
// one extra page reference, independent of this cursor's reference.
const STRIDE: usize = 1536;
pub(super) struct Fragments {
    next: *mut u8,
    left: u8,
}

impl Fragments {
    fn clear(&mut self) {
        if !self.next.is_null() {
            // SAFETY: next points into the cache's own direct-mapped page.
            unsafe { wed_wo_put(self.next) };
            self.next = null_mut();
            self.left = 0;
        }
    }

    fn map<const RX: bool>(&mut self, bus: &Bus, remaining: usize) -> Result<(*mut u8, u32), i32> {
        let new = self.next.is_null();
        if new {
            // SAFETY: Linux returns a zeroed page and the number of disjoint
            // aligned STRIDE-byte ranges it can hold. Exclusive access here.
            self.next = unsafe { wed_wo_page(remaining >= 16, &mut self.left) };
            if self.next.is_null() {
                return Err(ENOMEM);
            }
        }
        let ptr = self.next;
        let mut addr = 0;
        // SAFETY: this range has not been used. One page reference for the
        // mapping is taken only on success. Failed maps consume no slots.
        let result = status(unsafe { wed_wo_map(bus.0, RX, ptr, &mut addr) });
        let error = match result {
            Err(error) => Some(error),
            Ok(()) if addr > (1u64 << 32) - STRIDE as u64 => {
                // SAFETY: not published, same direction, pointer and full address.
                unsafe { wed_wo_unmap(bus.0, RX, ptr, addr) };
                Some(EINVAL)
            }
            Ok(()) => None,
        };
        if let Some(error) = error {
            if new {
                self.clear();
            }
            return Err(error);
        }
        if self.left > 1 {
            // SAFETY: one whole stride remains in this allocation. Advance
            // only after the kernel accepted the previous range for DMA.
            self.next = unsafe { ptr.add(STRIDE) };
            self.left -= 1;
        } else {
            self.clear();
        }
        Ok((ptr, addr as u32))
    }
}

/// Parallel arrays avoid per-slot padding. A non-null pointer owns one mapped
/// fragment. DMA addresses are checked on allocation before narrowing to u32.
pub(super) struct Ring<const RX: bool> {
    desc: *mut u32,
    bus: u32,
    fragments: [*mut u8; SLOTS],
    addresses: [u32; SLOTS],
}

impl<const RX: bool> Ring<RX> {
    fn allocate(&mut self, bus: &Bus) -> Result<(), i32> {
        let mut addr = 0;
        // SAFETY: the bridge allocates SLOTS zeroed, coherent 32-byte descriptors.
        let desc = unsafe { wed_wo_coherent(bus.0, &mut addr) };
        if desc.is_null() {
            return Err(ENOMEM);
        }
        if addr > (1u64 << 32) - (SLOTS * 32) as u64 || addr & 31 != 0 {
            // SAFETY: the new ring was never published.
            unsafe { wed_wo_free_coherent(bus.0, desc, addr) };
            return Err(EINVAL);
        }
        self.desc = desc;
        self.bus = addr as u32;
        Ok(())
    }

    pub(super) fn ensure(
        &mut self,
        bus: &Bus,
        cache: &mut Fragments,
        slot: u8,
        remaining: usize,
    ) -> Result<(), i32> {
        let i = usize::from(slot);
        if self.fragments[i].is_null() {
            (self.fragments[i], self.addresses[i]) = cache.map::<RX>(bus, remaining)?;
        }
        Ok(())
    }

    pub(super) fn release(&mut self, bus: &Bus, slot: u8) {
        let i = usize::from(slot);
        let ptr = self.fragments[i];
        if !ptr.is_null() {
            // SAFETY: TX completion or a verified stop transferred ownership
            // back to Linux. The original direction and length are preserved.
            unsafe {
                wed_wo_unmap(bus.0, RX, ptr, u64::from(self.addresses[i]));
            }
            self.fragments[i] = null_mut();
        }
    }

    fn destroy(&mut self, bus: &Bus) {
        if self.desc.is_null() {
            return;
        }
        for slot in 0..=u8::MAX {
            self.release(bus, slot);
        }
        // SAFETY: attach failed before CPU start or boot reset was confirmed,
        // all IRQ and tasklet callbacks have returned, and no mappings remain.
        unsafe {
            wed_wo_free_coherent(bus.0, self.desc, u64::from(self.bus));
        }
        self.desc = null_mut();
    }

    fn post(&mut self, slot: u8, ctrl: u32) {
        let i = usize::from(slot);
        // SAFETY: attach, completion, or checked TX space owns this slot.
        // Never construct a Rust reference to the hardware descriptor itself.
        unsafe {
            let desc = self.desc.add(i * 8);
            desc.write_volatile(self.addresses[i].to_le());
            desc.add(1).write_volatile(ctrl.to_le());
        }
    }
}

impl TxRing {
    pub fn shares_page(&self, a: u8, b: u8) -> bool {
        // SAFETY: the TX owner holds references to both direct-map pages.
        // Linux compares the page metadata without accessing either frame.
        unsafe {
            wed_wo_same_page(
                self.fragments[usize::from(a)],
                self.fragments[usize::from(b)],
            )
        }
    }

    pub fn trim_cache(&self, cache: &mut Fragments, guard: Option<u8>) {
        let retained = guard.map_or(null(), |i| self.fragments[usize::from(i)]);
        // SAFETY: the TX mutex pins both pages. Either pointer may be null.
        if !unsafe { wed_wo_same_page(retained, cache.next) } {
            cache.clear();
        }
    }

    pub fn swap(&mut self, from: u8, to: u8) {
        self.fragments.swap(usize::from(from), usize::from(to));
        self.addresses.swap(usize::from(from), usize::from(to));
    }

    pub fn fill_tx(
        &mut self,
        bus: &Bus,
        slot: u8,
        header: &[u8; HEADER],
        data: Payload<'_>,
    ) -> Result<(), i32> {
        let i = usize::from(slot);
        let ptr = self.fragments[i];
        if ptr.is_null() || data.len > FRAME - HEADER {
            return Err(EINVAL);
        }
        let addr = u64::from(self.addresses[i]);
        // SAFETY: SHADOW4 released the fragment or this is its first use.
        // The caller's bytes are separate from this private mapping. Do not
        // create a slice over C padding or retain the source after the copy.
        unsafe {
            wed_wo_sync(bus.0, false, addr, true);
            ptr::copy_nonoverlapping(header.as_ptr(), ptr, HEADER);
            if data.len != 0 {
                ptr::copy_nonoverlapping(data.data, ptr.add(HEADER), data.len);
            }
            wed_wo_sync(bus.0, false, addr, false);
        }
        self.post(slot, DONE | LAST | (((data.len + HEADER) as u32) << 16));
        Ok(())
    }
}

impl RxRing {
    pub fn control(&self, slot: u8) -> u32 {
        // SAFETY: live coherent ring, one naturally aligned 32-bit read in
        // bounds. Linux and WO may both access this DMA completion word.
        unsafe {
            self.desc
                .add(usize::from(slot) * 8 + 1)
                .read_volatile()
                .to_le()
        }
    }

    pub fn post_rx(&mut self, slot: u8) {
        self.post(slot, LAST | ((FRAME as u32) << 16));
    }

    pub fn read_rx(&mut self, bus: &Bus, slot: u8, len: usize, f: impl FnOnce(&[u8])) {
        let i = usize::from(slot);
        let ptr = self.fragments[i];
        if ptr.is_null() || len > FRAME {
            return;
        }
        let addr = u64::from(self.addresses[i]);
        // SAFETY: WO set DMA_DONE. After the read barrier and DMA API sync
        // the CPU owns this initialized fragment until the matching device
        // sync. The borrowed frame cannot escape the synchronous visitor.
        unsafe {
            wed_wo_sync(bus.0, true, addr, true);
            f(slice::from_raw_parts(ptr, len));
            wed_wo_sync(bus.0, true, addr, false);
        }
    }
}

// All fields have valid all-zero representations. No in-place construction on
// the kernel stack. The sole allocation fits the 8 KiB size class on arm64.
pub(super) struct State {
    bus: Bus,
    tx: UnsafeCell<Tx>,       // Linux mutex, process context
    rx: UnsafeCell<Rx>,       // tasklet after IRQ registration
    reply: UnsafeCell<Reply>, // shared only under spin_lock_bh
    // Sole writer is attach or the TX mutex owner. Readers never wait for WO.
    tx_count: AtomicU16,
    tx_peak: AtomicU16,
    active: AtomicBool,
    registered: AtomicBool,
    stopping: AtomicBool,
    reset: AtomicU32,
}
const _: () = assert!(size_of::<State>() <= 8192 && align_of::<State>() <= 8);

impl State {
    pub fn bus(&self) -> &Bus {
        &self.bus
    }
    pub fn mark_running(&self, mask: u32) {
        self.reset.store(mask, Ordering::Release);
    }
    pub fn mark_stopped(&self) {
        self.reset.store(0, Ordering::Release);
    }
    pub fn reset_mask(&self) -> u32 {
        self.reset.load(Ordering::Acquire)
    }

    /// All mutation before publication requires exclusive access. No borrow
    /// into either ring survives the first possible IRQ callback.
    fn prepare(&mut self) -> Result<Target, i32> {
        let target = Target::identify(&self.bus)?;
        let tx = self.tx.get_mut();
        let rx = self.rx.get_mut();
        tx.ring.allocate(&self.bus)?;
        rx.ring.allocate(&self.bus)?;
        // Reserve the initial TX mappings before boot so a serialized command
        // and its guard have no allocation dependency under memory pressure.
        tx.prime(&self.bus)?;
        *self.tx_count.get_mut() = u16::from(tx.depth) + 1;
        *self.tx_peak.get_mut() = u16::from(tx.depth) + 1;
        for i in 0..=u8::MAX {
            rx.ring
                .ensure(&self.bus, &mut tx.cache, i, SLOTS - usize::from(i))?;
            rx.ring.post_rx(i);
        }
        tx.cache.clear();
        rx.mask = ALL_INT;
        self.active.store(true, Ordering::Release);
        self.bus.publish();
        program(&self.bus, TX_BASE, tx.ring.bus)?;
        program(&self.bus, RX_BASE, rx.ring.bus)?;
        Ok(target)
    }

    fn start(&self, target: Target) -> Result<(), i32> {
        // SAFETY: IRQ handler receives a pinned, initialized context. Free is
        // paired only after registration succeeds, including boot failures.
        status(unsafe { wed_wo_irq_request(self.bus.0) })?;
        self.registered.store(true, Ordering::Release);
        self.bus.write(IRQ_MASK, ALL_INT)?;
        target.boot(self)
    }

    pub fn schedule(&self) {
        if !self.stopping.load(Ordering::Acquire) {
            // SAFETY: called only from hardirq/tasklet. Both are synchronized
            // in shutdown before destroying the pinned Linux context.
            unsafe { wed_wo_schedule(self.bus.0) };
        }
    }

    pub fn record_capacity(&self, count: u16) {
        if count > self.tx_peak.load(Ordering::Relaxed) {
            self.tx_peak.store(count, Ordering::Relaxed);
        }
        // A reader that sees the new count must also see at least this peak.
        self.tx_count.store(count, Ordering::Release);
    }

    pub fn stop_commands(&self) {
        // SAFETY: process context. The outer owner excludes new senders.
        // Leave IRQ delivery enabled while an in-progress command is waiting.
        unsafe {
            wed_wo_tx_lock(self.bus.0);
            self.stopping.store(true, Ordering::Release);
            (*self.tx.get()).cache.clear();
            wed_wo_tx_unlock(self.bus.0);
        }
    }

    fn silence(&self) {
        if self.registered.load(Ordering::Acquire) {
            self.registered.store(false, Ordering::Release);
            self.stopping.store(true, Ordering::Release);
            let _ = self.bus.write(IRQ_MASK, 0);
            // SAFETY: free_irq waits for hard IRQs, tasklet_kill drains all
            // scheduled invocations. No callback can rearm after this point.
            unsafe { wed_wo_irq_release(self.bus.0) };
            let _ = self.bus.write(IRQ_MASK, 0);
        }
    }

    fn shutdown(&self) -> bool {
        self.silence();
        if self.reset_mask() != 0 {
            return false;
        }
        if self.active.load(Ordering::Acquire) {
            self.active.store(false, Ordering::Release);
            let _ = self.bus.write(TX_BASE + CPU_IDX, 0);
            let _ = self.bus.write(RX_BASE + CPU_IDX, 0);
        }
        // SAFETY: all three asynchronous users (IRQ, tasklet, CPU) have
        // stopped and the hardware owner has excluded process callbacks.
        unsafe {
            (*self.tx.get()).ring.destroy(&self.bus);
            (*self.rx.get()).ring.destroy(&self.bus);
            (*self.tx.get()).cache.clear();
        }
        true
    }

    pub fn arm(&self, seq: u16, cmd: u8) {
        // SAFETY: lock serializes completion reuse with even a late response
        // arriving after the previous command timed out. Sole TX waiter.
        unsafe {
            wed_wo_reply_lock(self.bus.0);
            wed_wo_reinit(self.bus.0);
            (*self.reply.get()).arm(seq, cmd);
            wed_wo_reply_unlock(self.bus.0);
        }
    }

    pub fn respond(&self, seq: u16, bytes: &[u8]) {
        // SAFETY: no sleeping operation in the critical section. The reply
        // owns its copy before returning this buffer to DMA.
        unsafe {
            wed_wo_reply_lock(self.bus.0);
            if (*self.reply.get()).accept(seq, bytes) {
                wed_wo_complete(self.bus.0);
            }
            wed_wo_reply_unlock(self.bus.0);
        }
    }

    pub fn unsolicited_stats(&self, payload: &[u8]) {
        // SAFETY: mt7915 updates per-peer counters under RCU. Serialize our
        // two sources of updates, both using the softirq-safe callback.
        unsafe {
            wed_wo_reply_lock(self.bus.0);
            self.bus.stats(payload);
            wed_wo_reply_unlock(self.bus.0);
        }
    }

    pub fn finish_reply(&self, received: bool) {
        // SAFETY: serialize disarm with response delivery. mt76 receives
        // aligned copies and its update callback is also softirq-safe.
        unsafe {
            wed_wo_reply_lock(self.bus.0);
            let payload = (*self.reply.get()).finish();
            if received {
                self.bus.stats(payload);
            }
            wed_wo_reply_unlock(self.bus.0);
        }
    }

    fn send(&self, id: i32, cmd: i32, payload: Payload<'_>, wait: bool) -> Result<(), i32> {
        // SAFETY: Linux mutex excludes other TX accesses, never taken from
        // hardirq or tasklet. Unlock follows all Result return paths.
        unsafe {
            wed_wo_tx_lock(self.bus.0);
            let result = if self.stopping.load(Ordering::Acquire) {
                Err(ENODEV)
            } else {
                (*self.tx.get()).send(self, id, cmd, payload, wait)
            };
            wed_wo_tx_unlock(self.bus.0);
            result
        }
    }
}

/// # Safety
/// Called under the hardware lock on an attached device in process context.
/// The parent must quarantine the attachment on an error with a retained WO.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_wed_wo_init(hw: Handle) -> i32 {
    // SAFETY: sole attach owner. Linux kzalloc returns valid alignment, and
    // every field of State admits zero including bools and atomic integers.
    let raw = unsafe { wed_wo_zalloc(size_of::<State>()) }.cast::<State>();
    if raw.is_null() {
        return ENOMEM;
    }
    // SAFETY: context initialization only stores the opaque owner pointer.
    // It cannot call into Rust until request_irq after ring preparation.
    let context = unsafe { wed_wo_context(hw, raw.cast()) };
    if context.is_null() {
        // SAFETY: object is still unpublished, no dependent allocations.
        unsafe { wed_wo_free(raw.cast()) };
        return ENOMEM;
    }
    // SAFETY: unpublished and exclusively owned through ring construction.
    // In particular, the IRQ cannot observe a partially initialized queue.
    let target = unsafe {
        (*raw).bus = Bus(context);
        status(wed_wo_regs(context)).and_then(|()| (*raw).prepare())
    };
    // SAFETY: no exclusive borrow remains when the IRQ can first run. Linux
    // pins this allocation until the handler and tasklet have both drained.
    let state = unsafe { &*raw };
    let init = target.and_then(|target| state.start(target));
    if let Err(error) = init {
        if state.reset_mask() != 0 {
            stop_cpu(state);
        }
        if state.shutdown() {
            // SAFETY: no asynchronous users left, mappings already returned.
            unsafe {
                wed_wo_free(context);
                wed_wo_free(raw.cast());
            }
            return error;
        }
        // SAFETY: quarantine preserves all storage on an unconfirmed stop.
        unsafe { wed_wo_publish(hw, raw.cast()) };
        return EHWPOISON;
    }
    // SAFETY: fully initialized pinned state, owned by hardware until deinit.
    unsafe { wed_wo_publish(hw, raw.cast()) };
    0
}

/// # Safety
/// hw_lock or equivalent external exclusion pins hw and its WO object.
#[unsafe(no_mangle)]
unsafe extern "C" fn wed_wo_tx_count(hw: Handle) -> u32 {
    // SAFETY: the caller excludes unpublication and destruction. The TX mutex
    // protects the queue itself. Only its independently published count is read.
    let state = unsafe { wed_wo_current(hw).cast::<State>().as_ref() };
    state.map_or(0, |s| u32::from(s.tx_count.load(Ordering::Acquire)))
}

/// # Safety
/// Same pinning contract as wed_wo_tx_count, throughout both calls.
#[unsafe(no_mangle)]
unsafe extern "C" fn wed_wo_tx_peak(hw: Handle) -> u32 {
    // SAFETY: no queue fields are read and the same hardware owner is pinned.
    let state = unsafe { wed_wo_current(hw).cast::<State>().as_ref() };
    state.map_or(0, |s| u32::from(s.tx_peak.load(Ordering::Relaxed)))
}

/// # Safety
/// The parent serializes stop with attachment and new transmissions.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_wed_wo_stop_cpu(wo: Handle) -> bool {
    // SAFETY: the hardware owner pins the state throughout the operation.
    let Some(state) = (unsafe { wo.cast::<State>().as_ref() }) else {
        return false;
    };
    let stopped = stop_cpu(state);
    // Even failed stops must bar callbacks into mt76 before unclaim.
    state.silence();
    stopped
}

/// # Safety
/// Hardware lock held, no new senders, stop_cpu already attempted.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_wed_wo_deinit(hw: Handle) {
    // SAFETY: parent serializes mutation of the published pointer.
    let raw = unsafe { wed_wo_current(hw) };
    // SAFETY: when non-null this pointer is the pinned object created by init.
    let Some(state) = (unsafe { raw.cast::<State>().as_ref() }) else {
        return;
    };
    if state.shutdown() {
        // SAFETY: no more callbacks or DMA and no stale hardware pointer.
        unsafe {
            wed_wo_publish(hw, null_mut());
            wed_wo_free(state.bus.0);
            wed_wo_free(raw);
        }
    }
}

/// # Safety
/// WO and its hardware remain live for the entire process-context call. For
/// positive lengths data points at least len readable bytes outside WO memory.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_wed_mcu_send_msg(
    wo: Handle,
    id: i32,
    cmd: i32,
    data: *const c_void,
    len: i32,
    wait: bool,
) -> i32 {
    // SAFETY: the parent holds the attachment across the synchronous call.
    let Some(state) = (unsafe { wo.cast::<State>().as_ref() }) else {
        return ENODEV;
    };
    if len < 0 || (data.is_null() && len != 0) {
        return EINVAL;
    }
    if len as usize > FRAME - HEADER {
        return ENOMEM;
    }
    let payload = Payload {
        data: data.cast(),
        len: len as usize,
        borrow: PhantomData,
    };
    state.send(id, cmd, payload, wait).err().unwrap_or(0)
}

/// # Safety
/// The mt76 caller pins dev and its message through the synchronous request.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_wed_mcu_msg_update(dev: Handle, id: i32, data: Handle, len: i32) -> i32 {
    // SAFETY: the callback is installed only for an attached device. RX
    // capability is checked before dereferencing the optional WO pointer.
    unsafe {
        if !wed_wo_rx_capable(dev) {
            return 0;
        }
        mtk_wed_mcu_send_msg(wed_wo_get(dev), MODULE_WO, id, data, len, true)
    }
}

/// # Safety
/// Linux pins the registered callback owner until free_irq returns.
#[unsafe(no_mangle)]
unsafe extern "C" fn wed_wo_irq(wo: Handle) {
    // SAFETY: this callback only receives the registered pinned state.
    let state = unsafe { &*wo.cast::<State>() };
    let _ = state.bus.write(IRQ_MASK, 0);
    state.schedule();
}

/// # Safety
/// Linux serializes tasklet invocations and pins the owner until tasklet_kill.
#[unsafe(no_mangle)]
unsafe extern "C" fn wed_wo_tasklet(wo: Handle) {
    // SAFETY: registration occurs after ring setup and MCU lock initialization.
    let state = unsafe { &*wo.cast::<State>() };
    if !state.stopping.load(Ordering::Acquire) {
        // SAFETY: this tasklet is the sole RX ring accessor while registered.
        if unsafe { (*state.rx.get()).interrupt(state) }.is_err() {
            let _ = state.bus.write(IRQ_MASK, 0);
        }
    }
}
