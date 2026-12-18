// SPDX-License-Identifier: GPL-2.0-only
//! Record the real Rust reset module's observable I/O and resource transfers.
#![forbid(unsafe_code)]

use std::{cell::Cell, ffi::CStr};

#[allow(non_snake_case, dead_code)]
mod regs;
mod reset;

struct Device<'a> {
    operation: &'a str,
    version: u32,
    rro: bool,
    present: u32,
    fail_poll: u64,
    fail_state: u32,
    fifo_at: u32,
    polls: Cell<u32>,
    reads: Cell<u32>,
    init: Cell<bool>,
    running: Cell<bool>,
}

impl Device<'_> {
    fn version(&self) -> u32 {
        self.version
    }
    fn index(&self) -> u32 {
        1
    }
    fn rx_capable(&self) -> bool {
        self.version == 2 || self.rro
    }
    fn hw_rro(&self) -> bool {
        self.rro
    }
    fn set_running(&self, run: bool) {
        self.running.set(run);
    }
    fn set_init_done(&self, init: bool) {
        self.init.set(init);
    }
    fn read(&self, reg: u32) -> u32 {
        println!("read {reg}");
        if reg == regs::MTK_WED_WDMA_GLO_CFG {
            return 0x12345678;
        }
        self.reads.set(self.reads.get() + 1);
        if self.reads.get() == self.fifo_at {
            0x400000
        } else {
            0x1000000
        }
    }
    fn write(&self, reg: u32, val: u32) {
        println!("write {reg} {val}");
    }
    fn write_reset(&self, mask: u32) -> Result<(), i32> {
        self.write(regs::MTK_WED_RESET, mask);
        if self.operation == "reject" {
            Err(-5)
        } else {
            Ok(())
        }
    }
    fn wdma_write(&self, reg: u32, val: u32) {
        println!("dwrite {reg} {val}");
    }
    fn mirror_write(&self, reg: u32, val: u32) {
        println!("mirror {reg} {val}");
    }
    fn set(&self, reg: u32, val: u32) {
        println!("set {reg} {val}");
    }
    fn clear(&self, reg: u32, val: u32) {
        println!("clear {reg} {val}");
    }
    fn wdma_clear(&self, reg: u32, val: u32) {
        println!("dclear {reg} {val}");
    }
    fn complete(&self) -> bool {
        let i = self.polls.get();
        self.polls.set(i + 1);
        self.fail_poll & (1 << i) == 0
    }
    fn poll(&self, r: u32, m: u32, value: u32, sleep: u32, timeout: u32) -> bool {
        println!("poll w {r} {m} {value} {sleep} {timeout}");
        self.complete()
    }
    fn wdma_poll(&self, r: u32, m: u32, value: u32, sleep: u32, timeout: u32) -> bool {
        println!("poll d {r} {m} {value} {sleep} {timeout}");
        self.complete()
    }
    fn warn(&self, _: &'static CStr) {}
    fn wo_send(&self, cmd: u32, bytes: &[u8], wait: bool) -> i32 {
        let [state] = *bytes else {
            panic!("invalid state payload")
        };
        println!("wo {cmd} {state} {}", u8::from(wait));
        if u32::from(state) == self.fail_state {
            -5
        } else {
            0
        }
    }
    fn wo_stop_cpu(&self) -> bool {
        println!("stop_cpu");
        self.fail_state != 255
    }
}

mod hw {
    use crate::Device;
    pub(crate) fn set_ext_int(_: &Device<'_>, en: bool) {
        println!("irq {}", u8::from(en));
    }
    pub(crate) fn set_512_support(_: &Device<'_>, en: bool) {
        println!("512 {}", u8::from(en));
    }
}

mod dma {
    use crate::Device;
    pub(crate) fn has_rx_wdma(d: &Device<'_>, i: u32) -> bool {
        d.present & (1 << i) != 0
    }
    pub(crate) fn reset_tx_rings(_: &Device<'_>) {
        println!("tx");
    }
    pub(crate) fn reset_rx_rings(_: &Device<'_>) {
        println!("rx");
    }
    pub(crate) fn free_rx_buffer(_: &Device<'_>) {
        println!("release");
    }
}

fn main() {
    let a: Vec<_> = std::env::args().collect();
    let d = Device {
        operation: &a[1],
        version: a[2].parse().unwrap(),
        rro: a[3] == "1",
        present: a[4].parse().unwrap(),
        fail_poll: a[5].parse().unwrap(),
        fail_state: a[6].parse().unwrap(),
        fifo_at: a[7].parse().unwrap(),
        polls: Cell::new(0),
        reads: Cell::new(0),
        init: Cell::new(true),
        running: Cell::new(true),
    };
    let result = match d.operation {
        "stop" => {
            reset::stop(&d);
            0
        }
        "deinit" => {
            reset::deinit(&d);
            0
        }
        "reset" => reset::reset_dma(&d).err().unwrap_or(0),
        "reject" => {
            assert!(!reset::reset(&d, regs::MTK_WED_RESET_WED));
            assert_eq!(d.polls.get(), 0);
            return;
        }
        "alone" => {
            if reset::wdma_rx_reset(&d) {
                0
            } else {
                -110
            }
        }
        "wo" => {
            if reset::wo_reset(&d) {
                0
            } else {
                -110
            }
        }
        _ => panic!("bad operation"),
    };
    if matches!(d.operation, "reset" | "stop" | "deinit") {
        assert!(!d.running.get());
    }
    println!("init {}", u8::from(d.init.get()));
    println!("{result}");
}
