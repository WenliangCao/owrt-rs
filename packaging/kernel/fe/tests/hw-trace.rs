// SPDX-License-Identifier: GPL-2.0-only
//! Host-only Linux ABI doubles. The production monitor callback is the entry.
use crate::{
    Ptr,
    board::{Board, Registers},
};
use std::{cell::RefCell, io::BufRead};

#[derive(Default)]
struct Fixture {
    regs: Vec<(u32, u32)>,
    trace: Vec<u32>,
    last: u32,
    counts: [u8; 3],
    reset: bool,
    runs: u32,
    soc: *const Board,
}
thread_local! {
    static F: RefCell<Fixture> = RefCell::new(Fixture::default());
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_soc(_: Ptr) -> *const Board {
    F.with_borrow(|f| f.soc)
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_monitor_owner(p: Ptr) -> Ptr {
    p
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_resetting(_: Ptr) -> bool {
    false
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_monitor_start(_: Ptr) {
    F.with_borrow_mut(|f| f.runs += 1);
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_reset_request(_: Ptr) {
    F.with_borrow_mut(|f| f.reset = true);
}
#[unsafe(no_mangle)]
extern "C" fn mtk_r32(_: Ptr, address: u32) -> u32 {
    F.with_borrow_mut(|f| {
        f.trace.push(address);
        f.regs
            .iter()
            .rev()
            .find(|&(key, _)| *key == address)
            .map_or(0, |&(_, v)| v)
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_hang_read(_: Ptr, last: &mut u32, counts: *mut u8) {
    F.with_borrow(|f| {
        *last = f.last;
        // SAFETY: production callback passes a live [u8; 3] local.
        unsafe {
            counts.copy_from_nonoverlapping(f.counts.as_ptr(), 3);
        }
    });
}
#[unsafe(no_mangle)]
unsafe extern "C" fn fe_os_hang_write(_: Ptr, last: u32, counts: *const u8) {
    F.with_borrow_mut(|f| {
        f.last = last;
        // SAFETY: production callback passes a live [u8; 3] local.
        unsafe {
            f.counts.as_mut_ptr().copy_from_nonoverlapping(counts, 3);
        }
    });
}

#[test]
#[ignore = "requires generated stock corpus"]
fn hardware_reference_replay() {
    // All-zero is valid for this register layout (u32 fields only).
    let mut regs: Registers = unsafe { core::mem::zeroed() };
    regs.wdma[0] = 0x4800;
    regs.qtx = 0x4400;
    regs.adma_debug = 0x4238;
    regs.gdm1 = 0x1c00;
    regs.pse_output = 0x1a0;
    // SAFETY: Board is repr(C), first field the map pointer, other fields
    // are integers or bools. Zero is valid, then install the live map.
    let mut board: Board = unsafe { core::mem::zeroed() };
    unsafe {
        (&raw mut board)
            .cast::<*const Registers>()
            .write(&raw const regs);
    }
    board.version = 2;
    let input = std::fs::File::open(std::env::var_os("FE_HANG_CORPUS").unwrap()).unwrap();
    for line in std::io::BufReader::new(input).lines() {
        let line = line.unwrap();
        let mut words = line
            .split_whitespace()
            .map(|x| u32::from_str_radix(x, 16).unwrap());
        let last = words.next().unwrap();
        let counts = std::array::from_fn(|_| words.next().unwrap().try_into().unwrap());
        let regs = std::iter::from_fn(|| Some((words.next()?, words.next().unwrap()))).collect();
        F.with_borrow_mut(|f| {
            *f = Fixture {
                regs,
                last,
                counts,
                soc: &board,
                ..Fixture::default()
            }
        });
        // SAFETY: opaque work is ignored by the ABI doubles, MMIO is modeled,
        // and Board/Registers stay live through the synchronous callback.
        unsafe {
            crate::hw::mtk_hw_reset_monitor_work(core::ptr::null_mut());
        }
        F.with_borrow(|f| {
            assert_eq!(f.runs, 1);
            let [w, q, a] = f.counts;
            print!("{} {:x} {w:x} {q:x} {a:x} |", u8::from(f.reset), f.last);
            for address in &f.trace {
                print!(" {address:x}");
            }
            println!();
        });
    }
}
