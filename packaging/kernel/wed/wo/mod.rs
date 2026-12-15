// SPDX-License-Identifier: GPL-2.0-only
//! Host driver for the WED offload processor (WO). Firmware, descriptors and
//! CCIF registers follow OpenWrt's Linux 6.12.112 MediaTek interface.
//! The MCU mutex covers one whole command including its reply. Only the tasklet
//! recycles RX descriptors. The IRQ top half only masks and schedules.

mod platform;
mod protocol;

use core::{
    ffi::CStr,
    sync::atomic::{AtomicU32, Ordering},
};
use platform::{Bus, Fragments, Payload, RxRing, State, TxRing};
use protocol::{Event, FRAME, HEADER, Image, MODULE_WO, Sequence};

const EIO: i32 = -5;
const ENOMEM: i32 = -12;
const ENODEV: i32 = -19;
const EINVAL: i32 = -22;
const ETIMEDOUT: i32 = -110;
const EHWPOISON: i32 = -133;

// AP to WO CCIF registers. DUMMY registers are local, SHADOW registers are
// the peer's view. The controller uses a 32-byte stride and 8-bit indices.
const BUSY: u32 = 0x004;
const TCHNUM: u32 = 0x00c;
const RCHNUM: u32 = 0x010;
const ACK: u32 = 0x014;
const IRQ_MASK: u32 = 0x018;
const TX_BASE: u32 = 0x020;
const TX_DMA_IDX: u32 = 0x03c;
const RX_BASE: u32 = 0x050;
const RING_SIZE: u32 = 4;
const CPU_IDX: u32 = 8;
const RX_INT: u32 = 1 << 1;
const EXCEPTION_INT: u32 = 1 << 7;
const ALL_INT: u32 = RX_INT | EXCEPTION_INT;
const LAST: u32 = 1 << 30;
const DONE: u32 = 1 << 31;
const LEN_MASK: u32 = 0x3fff;
const SLOTS: usize = 256;
// On arm64 a 32 KiB fragment page holds 21 aligned frames. Pack the
// remainder (256 % 21) with RX. After a trim the other slots then fill
// at most 12 such pages, even with a guarded slot on a previous page.
// This only influences allocation order. Smaller pages remain valid.
const BASE_TX: u8 = 4;
const _: () = assert!(SLOTS == 1 << u8::BITS);

// WO CPU boot syscon. MT7986 shares one syscon between WM and WA. MT7981
// has WM only and MT7988 has a dedicated syscon for each WO processor.
const MCCR_CLR: u32 = 0x01c;
const CPU_RESET: u32 = 0x050;
const WM_BOOT: u32 = 0x060;
const WA_BOOT: u32 = 0x064;
const WM_RSTB: u32 = 1 << 5;
const WA_RSTB: u32 = 1;

// All WED attachments run under hw_lock and use one shared WO data window.
// Never overwrite running firmware's data when attaching another radio.
static LOADED_DATA: AtomicU32 = AtomicU32::new(0);

struct Target {
    image: &'static CStr,
    index: u32,
    reset: u32,
    entry: u32,
    requires_data: bool,
}

impl Target {
    fn identify(bus: &Bus) -> Result<Self, i32> {
        let (version, index, mt7981) = bus.target();
        let image = match (version, index, mt7981) {
            (2, 0, true) => c"mediatek/mt7981_wo.bin",
            (2, 0, false) => c"mediatek/mt7986_wo_0.bin",
            (2, 1, false) => c"mediatek/mt7986_wo_1.bin",
            (3, 0, _) => c"mediatek/mt7988/mt7988_wo_0.bin",
            (3, 1 | 2, _) => c"mediatek/mt7988/mt7988_wo_1.bin",
            _ => return Err(EINVAL),
        };
        let (reset, entry) = if version == 2 && index == 1 {
            (WA_RSTB, WA_BOOT)
        } else {
            (WM_RSTB, WM_BOOT)
        };
        Ok(Self {
            image,
            index,
            reset,
            entry,
            requires_data: version == 2,
        })
    }

    fn boot(&self, state: &State) -> Result<(), i32> {
        let bus = state.bus();
        let ilm = bus.window(c"mediatek,wo-ilm", false)?;
        let emi = bus.window(c"wo-emi", true)?;
        let data = bus.window(c"wo-data", true)?;
        if emi.region().start & 0xffff != 0 || data.region().start == 0 {
            return Err(EINVAL);
        }
        bus.scratch(self.index + 1)?;
        let fw = bus.firmware(self.image)?;
        let bytes =
            Image::decode(fw.bytes(), ilm.region(), emi.region(), data.region()).ok_or(EINVAL)?;
        if self.requires_data && bytes.data.is_none() {
            return Err(EINVAL);
        }
        bus.log_firmware(bytes.trailer);
        ilm.download(bytes.ilm)?;
        emi.download(bytes.emi)?;
        if let Some(section) = bytes.data {
            match LOADED_DATA.load(Ordering::Relaxed) {
                0 => {
                    data.download(section)?;
                    LOADED_DATA.store(data.region().start, Ordering::Relaxed);
                }
                addr if addr == data.region().start => {}
                _ => return Err(EINVAL),
            }
        }
        bus.boot_write(self.entry, emi.region().start >> 16)?;
        bus.boot_write(MCCR_CLR, 0xc00)?;
        let old = bus.boot_read(CPU_RESET)?;
        // From the first attempt to release reset, even an I/O error requires
        // a verified stop before any DMA mapping can be returned to Linux.
        state.mark_running(self.reset);
        bus.boot_write(CPU_RESET, old | self.reset)?;
        drop(fw);
        bus.wait_scratch(100, 4_000_000)
    }
}

fn program(bus: &Bus, base: u32, addr: u32) -> Result<(), i32> {
    bus.write(base + CPU_IDX, 0)?;
    bus.write(base, addr)?;
    bus.write(base + RING_SIZE, SLOTS as u32)
}

fn stop_cpu(state: &State) -> bool {
    state.stop_commands();
    let mask = state.reset_mask();
    if mask == 0 {
        return true;
    }
    let bus = state.bus();
    let Ok(old) = bus.boot_read(CPU_RESET) else {
        return false;
    };
    // The C reset pulse ends with CPU_RSTB low. A failed high write must
    // never prevent the low write, even when CHANGE_STATE could not be sent.
    let _ = bus.boot_write(CPU_RESET, old | mask);
    if bus.boot_write(CPU_RESET, old & !mask).is_err()
        || !bus.boot_read(CPU_RESET).is_ok_and(|v| v & mask == 0)
    {
        return false;
    }
    state.mark_stopped();
    true
}

/// TX and RX counters are u8 so the ring cannot be indexed out of range.
/// Slot `tail` is a guard. The device may report its currently consumed index,
/// so only a later advance proves that a guard's mapping can be reused. The
/// following `depth` slots hold outstanding commands and reusable mappings.
/// Rotate the retired guard to the end of that pool. Freeing partial batches
/// can strand one live fragment per compound page and grow far beyond the ring.
struct Tx {
    ring: TxRing,
    cache: Fragments,
    head: u8,
    tail: u8,
    /// Mappings after the guarded slot, including outstanding descriptors.
    depth: u8,
    /// Keep the initial fragments packed with RX across later bursts.
    initial: [u8; BASE_TX as usize],
    seq: Sequence,
    fault: bool,
}

impl Tx {
    fn prime(&mut self, bus: &Bus) -> Result<(), i32> {
        for i in 0..BASE_TX {
            self.ring.ensure(bus, &mut self.cache, i, SLOTS)?;
            self.initial[usize::from(i)] = i;
        }
        self.depth = BASE_TX - 1;
        Ok(())
    }

    fn swap(&mut self, from: u8, to: u8) {
        self.ring.swap(from, to);
        for slot in &mut self.initial {
            if *slot == from {
                *slot = to;
            } else if *slot == to {
                *slot = from;
            }
        }
    }

    fn trim(&mut self, bus: &Bus, next: u8) {
        // Move the initial fragments to the front of the free pool,
        // except when one already guards the device's current descriptor.
        // An extra page may remain pinned by the guard until the following
        // completion. Preserve its other mappings and unused cache space to
        // avoid stranding a page on immediate resaturation.
        let mut keep = 0;
        for i in 0..self.initial.len() {
            let slot = self.initial[i];
            if slot != self.tail {
                self.swap(slot, next.wrapping_add(keep));
                keep += 1;
            }
        }
        let initial = keep;
        let extra = (initial == BASE_TX).then_some(self.tail);
        for i in initial..self.depth {
            let slot = next.wrapping_add(i);
            if extra.is_some() && self.ring.shares_page(self.tail, slot) {
                self.swap(slot, next.wrapping_add(keep));
                keep += 1;
            } else {
                self.ring.release(bus, slot);
            }
        }
        self.depth = keep;
        self.ring.trim_cache(&mut self.cache, extra);
    }

    fn reserve(&mut self, bus: &Bus) -> Result<u8, i32> {
        if self.fault {
            return Err(EIO);
        }
        let tail = u8::try_from(bus.read(TX_DMA_IDX)?).map_err(|_| EIO)?;
        if tail.wrapping_sub(self.tail) > self.head.wrapping_sub(self.tail) {
            return Err(EIO);
        }
        let next = self.head.wrapping_add(1);
        if tail == next {
            return Err(ENOMEM);
        }
        bus.consume();
        while self.tail != tail {
            let retired = self.tail;
            self.tail = self.tail.wrapping_add(1);
            // Keep the device's newly reported index untouched. Its mapping
            // can be in use until a later index advance. The preceding guard
            // is now safe to rotate to the end of the outstanding pool.
            let spare = self.tail.wrapping_add(self.depth);
            self.swap(retired, spare);
        }
        if tail == self.head && self.depth >= BASE_TX {
            self.trim(bus, next);
        }
        if self.head.wrapping_sub(tail) == self.depth {
            self.ring.ensure(
                bus,
                &mut self.cache,
                next,
                usize::from(u8::MAX - self.depth),
            )?;
            // At most 255 descriptors can be outstanding. The full condition
            // above therefore keeps this count within the u8 range.
            self.depth += 1;
        }
        Ok(next)
    }

    fn send(
        &mut self,
        state: &State,
        id: i32,
        cmd: i32,
        data: Payload<'_>,
        wait: bool,
    ) -> Result<(), i32> {
        let bus = state.bus();
        let seq = self.seq.issue(wait);
        let size = data.len() + HEADER;
        let old = self.depth;
        let next = self.reserve(bus)?;
        if old != self.depth {
            state.record_capacity(u16::from(self.depth) + 1);
        }
        let header = protocol::header(id, cmd as u8, seq, size as u16);
        self.ring.fill_tx(bus, next, &header, data)?;
        if wait {
            state.arm(seq, cmd as u8);
        }
        self.head = next;
        bus.publish();
        let result = bus
            .write(TX_BASE + CPU_IDX, u32::from(next))
            .and_then(|()| bus.write(BUSY, 1))
            .and_then(|()| bus.write(TCHNUM, 0));
        // A partial kick leaves the MCU's view uncertain. Do not reuse the
        // published buffer until reset, and force the caller into recovery.
        if result.is_err() {
            self.fault = true;
        }
        if !wait {
            return result;
        }
        let received = result.is_ok() && bus.wait(20);
        state.finish_reply(received);
        result?;
        if !received {
            bus.timeout(cmd, seq);
            return Err(ETIMEDOUT);
        }
        Ok(())
    }
}

struct Rx {
    ring: RxRing,
    tail: u8,
    mask: u32,
}

impl Rx {
    fn drain(&mut self, state: &State) -> Result<(), i32> {
        let bus = state.bus();
        let mut any = false;
        for _ in 0..SLOTS {
            let next = self.tail.wrapping_add(1);
            let ctrl = self.ring.control(next);
            if ctrl & DONE == 0 {
                break;
            }
            bus.consume();
            let len = ((ctrl >> 16) & LEN_MASK) as usize;
            if (HEADER..=FRAME).contains(&len) {
                self.ring
                    .read_rx(bus, next, len, |bytes| match protocol::parse(bytes) {
                        Some(Event::Response(seq, payload)) => state.respond(seq, payload),
                        Some(Event::Log(bytes)) => bus.log(bytes),
                        Some(Event::Profile(bytes)) => {
                            for record in protocol::profiles(bytes) {
                                bus.profile(record);
                            }
                        }
                        Some(Event::RxStats(bytes)) => state.unsolicited_stats(bytes),
                        None => {}
                    });
            }
            self.ring.post_rx(next);
            self.tail = next;
            any = true;
        }
        if any {
            bus.publish();
            // C promotes the 16-bit head before (head - 1) % 256. At the
            // wrap boundary the observable register value is 0xffffffff.
            bus.write(RX_BASE + CPU_IDX, u32::from(self.tail).wrapping_sub(1))?;
        }
        Ok(())
    }

    fn interrupt(&mut self, state: &State) -> Result<(), i32> {
        let bus = state.bus();
        bus.write(IRQ_MASK, 0)?;
        let pending = bus.read(RCHNUM)? & self.mask;
        // Match the original exception policy: mask the channel, do not ACK
        // a firmware exception as if it were an ordinary RX completion.
        self.mask &= !pending;
        bus.write(IRQ_MASK, self.mask)?;
        if pending & RX_INT != 0 {
            self.drain(state)?;
            bus.write(ACK, RX_INT)?;
            self.mask |= RX_INT;
            state.schedule();
        } else if self.ring.control(self.tail.wrapping_add(1)) & DONE != 0 {
            // The peer may have published another completion before the ACK
            // cleared the shared status bit. RX is unmasked now. Consume that
            // descriptor without ACKing any subsequent notification.
            self.drain(state)?;
        }
        Ok(())
    }
}
