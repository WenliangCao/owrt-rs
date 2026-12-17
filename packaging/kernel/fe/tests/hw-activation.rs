// SPDX-License-Identifier: GPL-2.0-only
//! Drive the real hardware lifecycle with deterministic, local ABI doubles.
#![allow(dead_code, reason = "unrelated driver callbacks are not linked here")]
#![deny(unsafe_op_in_unsafe_fn)]
use std::{cell::RefCell, collections::VecDeque, ffi::c_void, marker::PhantomData, ptr::null_mut};

type Ptr = *mut c_void;
mod hw;

const RESET: u32 = 0x34;
const FE: u32 = 1 << 6;
const LINES: u32 = 0xc080_0000;
const MASK: u32 = LINES | FE;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum E {
    Init(bool),
    Pm(bool),
    Clock(u32, bool),
    Update(u32, u32, u32),
    Read(u32),
    Write(u32, u32),
    WaitFe,
    Partial(u32),
    IrqInit,
    Recovery(i32),
    LegacyReset,
}

#[derive(Default)]
struct State {
    trace: Vec<E>,
    init: bool,
    pm: bool,
    clocks: u8,
    fail_pm: bool,
    fail_clock: Option<u32>,
    fail_config: bool,
    fail_legacy: bool,
    reads: VecDeque<(i32, u32)>,
}
thread_local! { static STATE: RefCell<State> = RefCell::new(State::default()); }
fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}
fn setup() {
    state(|s| *s = State::default());
}
fn trace() -> Vec<E> {
    state(|s| std::mem::take(&mut s.trace))
}
fn note(e: E) {
    state(|s| s.trace.push(e));
}
fn no_ownership() {
    state(|s| assert!(!s.init && !s.pm && s.clocks == 0));
}

mod board {
    use super::*;
    pub const CLOCKS: u32 = 4;
    pub const ETH_OVERHEAD: u32 = 18;
    pub struct Board {
        pub version: u8,
        pub ppes: u8,
        pub rx_done: u32,
    }
    impl Board {
        pub const fn legacy(&self) -> bool {
            self.version == 0
        }
        pub const fn qdma(&self) -> bool {
            self.version != 0
        }
        pub const fn reset_ppe1(&self) -> bool {
            true
        }
        pub const fn reset_ppe2(&self) -> bool {
            false
        }
        pub const fn esw(&self) -> bool {
            false
        }
    }
    pub struct Registers {
        pub pdma_group: u32,
        pub qdma_group: u32,
        pub gdm1: u32,
        pub wdma: [u32; 3],
        pub rx_ptr: u32,
        pub qrx_ptr: u32,
        pub qtx: u32,
        pub page: u32,
        pub ppe_base: u32,
        pub pse_output: u32,
        pub adma_debug: u32,
    }
    pub struct Engine<'a> {
        pub raw: Ptr,
        pub soc: &'a Board,
        pub regs: &'a Registers,
        pub life: PhantomData<&'a ()>,
    }
    impl Engine<'_> {
        pub fn new(legacy: bool) -> Self {
            static V2: Board = Board {
                version: 2,
                ppes: 2,
                rx_done: 1 << 16,
            };
            static LEGACY: Board = Board {
                version: 0,
                ppes: 0,
                rx_done: 1 << 16,
            };
            static REGS: Registers = Registers {
                pdma_group: 0,
                qdma_group: 0,
                gdm1: 0,
                wdma: [0; 3],
                rx_ptr: 0,
                qrx_ptr: 0,
                qtx: 0,
                page: 0,
                ppe_base: 0,
                pse_output: 0,
                adma_debug: 0,
            };
            Self {
                raw: null_mut(),
                soc: if legacy { &LEGACY } else { &V2 },
                regs: &REGS,
                life: PhantomData,
            }
        }
        pub unsafe fn borrow(_: Ptr) -> Self {
            unreachable!()
        }
        pub fn read(&self, _: u32) -> u32 {
            0
        }
        pub fn write(&self, _: u32, _: u32) {}
        pub fn update(&self, _: u32, _: u32, _: u32) {}
        pub fn ports(&self) -> impl Iterator<Item = (u32, Ptr)> {
            std::iter::empty()
        }
        pub fn ppes(&self) -> impl Iterator<Item = Ptr> {
            std::iter::empty()
        }
    }
    pub unsafe fn fe_os_mac(_: Ptr) -> Ptr {
        null_mut()
    }
    pub unsafe fn fe_os_hw(_: Ptr) -> Ptr {
        null_mut()
    }
    pub unsafe fn fe_os_mtu(_: Ptr) -> u32 {
        1500
    }
}
mod control {
    use crate::board::Engine;
    pub unsafe fn rtnl_lock() {
        unreachable!()
    }
    pub unsafe fn rtnl_unlock() {
        unreachable!()
    }
    pub fn pause(_: &Engine<'_>) -> u8 {
        unreachable!()
    }
    pub fn reap(_: &Engine<'_>) -> bool {
        true
    }
    pub fn resume(_: &Engine<'_>, _: u8, _: bool) {
        unreachable!()
    }
}
mod irq {
    use super::*;
    pub const TX_DONE: u32 = 1 << 28;
    pub fn initialize(_: &board::Engine<'_>) {
        note(E::IrqInit);
    }
}
mod link {
    use super::*;
    pub unsafe fn with_mdio_quiet<T>(_: Ptr, f: impl FnOnce() -> T) -> T {
        f()
    }
    pub unsafe fn mtk_mdio_config(_: Ptr) {}
    pub unsafe fn mtk_set_mcr_max_rx(_: Ptr, _: u32) {}
}

macro_rules! abi {
    ($name:ident($($arg:tt: $ty:ty),*) $(-> $ret:ty)? $body:block) => {
        #[unsafe(no_mangle)]
        extern "C" fn $name($($arg: $ty),*) $(-> $ret)? $body
    };
}
abi!(fe_os_init_bit(_: Ptr, set: bool) -> bool {
    state(|s| { s.trace.push(E::Init(set)); std::mem::replace(&mut s.init, set) })
});
abi!(fe_os_pm(_: Ptr, on: bool) -> i32 {
    state(|s| {
        s.trace.push(E::Pm(on));
        if on && s.fail_pm { return -5; }
        if s.pm == on { return -22; }
        s.pm = on;
        0
    })
});
abi!(fe_os_clock(_: Ptr, i: u32, enabled: bool) -> i32 {
    state(|s| {
        if !s.pm { s.trace.push(E::Clock(i, enabled)); return -22; }
        s.trace.push(E::Clock(i, enabled));
        if enabled && s.fail_clock == Some(i) { return -19; }
        if enabled {
            assert_eq!(s.clocks & (1 << i), 0);
            s.clocks |= 1 << i;
        } else {
            assert_ne!(s.clocks & (1 << i), 0);
            s.clocks &= !(1 << i);
        }
        0
    })
});
abi!(fe_os_recovery_result(_: Ptr, rc: i32) { note(E::Recovery(rc)); });
abi!(fe_os_coherent(_: Ptr) -> bool { true });
abi!(fe_os_ethsys(_: Ptr) -> Ptr { std::ptr::without_provenance_mut(1) });
abi!(fe_os_pins(_: Ptr) -> Ptr { null_mut() });
abi!(fe_os_device_reset(_: Ptr) -> i32 {
    note(E::LegacyReset);
    state(|s| if s.fail_legacy { -5 } else { 0 })
});
abi!(fe_os_update(_: Ptr, offset: u32, mask: u32, val: u32) -> i32 {
    note(E::Update(offset, mask, val));
    state(|s| if s.fail_config && offset != RESET { -5 } else { 0 })
});
abi!(fe_os_wait_reset(_: Ptr) -> i32 { note(E::WaitFe); 0 });
abi!(fe_os_reset_failed(_: Ptr, _: i32, val: u32, _: u32) { note(E::Partial(val)); });
abi!(fe_os_delay_us(_: u32) {});
abi!(fe_os_delay_ms(_: u32) {});
abi!(fe_os_usleep(_: u32, _: u32) {});
abi!(msleep(_: u32) {});
abi!(regmap_write(_: Ptr, reg: u32, val: u32) -> i32 { note(E::Write(reg, val)); 0 });
abi!(regmap_read(_: Ptr, reg: u32, value: &mut u32) -> i32 {
    state(|s| {
        s.trace.push(E::Read(reg));
        let (ret, val) = s.reads.pop_front().unwrap_or((-5, 0));
        *value = val; ret
    })
});

#[test]
fn failed_post_reset_coherence_is_latched_until_full_recovery() {
    setup();
    let e = board::Engine::new(false);
    for fail in [true, false] {
        state(|s| {
            s.fail_config = fail;
            s.reads = [(0, MASK), (0, 0)].into();
        });
        assert_eq!(hw::recover(&e), !fail);
        let t = trace();
        assert_eq!(t.contains(&E::IrqInit), !fail);
        assert_eq!(t.last(), Some(&E::Recovery(if fail { -5 } else { 0 })));
    }
}

#[test]
fn pm_failure_never_enables_clock_or_executes_mmio() {
    setup();
    state(|s| s.fail_pm = true);
    let e = board::Engine::new(false);
    assert_eq!(hw::activate(&e), Err(-5));
    no_ownership();
    hw::shutdown(&e);
    assert_eq!(
        trace(),
        [E::Init(true), E::Pm(true), E::Init(false), E::Init(false)]
    );
}

#[test]
fn every_failed_clock_releases_exactly_its_successful_prefix() {
    let e = board::Engine::new(false);
    for failure in 0..board::CLOCKS {
        setup();
        state(|s| s.fail_clock = Some(failure));
        assert_eq!(hw::activate(&e), Err(-19));
        no_ownership();
        hw::shutdown(&e);
        let mut expected = vec![E::Init(true), E::Pm(true)];
        expected.extend((0..=failure).map(|i| E::Clock(i, true)));
        expected.push(E::Init(false));
        expected.extend((0..failure).rev().map(|i| E::Clock(i, false)));
        expected.extend([E::Pm(false), E::Init(false)]);
        assert_eq!(trace(), expected);
    }
}

#[test]
fn configuration_failure_can_be_unwound_once() {
    setup();
    state(|s| s.fail_config = true);
    let e = board::Engine::new(false);
    assert_eq!(hw::activate(&e), Err(-5));
    hw::shutdown(&e); // Called by probe unwind, not a second acquisition.
    hw::shutdown(&e);
    no_ownership();
    let t = trace();
    assert_eq!(t.iter().filter(|x| **x == E::Pm(false)).count(), 1);
    assert!(!t.contains(&E::IrqInit));
}

#[test]
fn shutdown_and_repeated_activate_balance_linux_references() {
    setup();
    let e = board::Engine::new(false);
    state(|s| s.reads = [(0, MASK), (0, 0)].into());
    assert_eq!(hw::activate(&e), Ok(()));
    assert_eq!(hw::activate(&e), Ok(()));
    hw::shutdown(&e);
    hw::shutdown(&e);
    no_ownership();
    let t = trace();
    assert_eq!(t.iter().filter(|x| **x == E::IrqInit).count(), 1);
    assert_eq!(t.iter().filter(|x| **x == E::Pm(true)).count(), 1);
    assert_eq!(t.iter().filter(|x| **x == E::Pm(false)).count(), 1);
}

#[test]
fn partial_warm_assertion_falls_back_to_cold_readback() {
    setup();
    let e = board::Engine::new(false);
    let partial = 1 << 23;
    state(|s| s.reads = [(0, partial), (0, 0), (0, MASK), (0, 0)].into());
    assert_eq!(hw::test_warm_reset(&e), Ok(()));
    let t = trace();
    assert!(t.contains(&E::Partial(partial)), "{t:?}");
    assert!(t.contains(&E::Update(RESET, MASK, MASK)), "{t:?}");
    assert!(
        t.iter().filter(|x| **x == E::Read(RESET)).count() >= 4,
        "{t:?}"
    );
}

#[test]
fn partial_cold_assertion_cannot_be_a_recovery_witness() {
    setup();
    let e = board::Engine::new(false);
    state(|s| s.reads = [(0, FE), (0, 0)].into());
    assert!(hw::cold_reset(&e).is_err());
    let t = trace();
    assert!(t.contains(&E::Update(RESET, MASK, !MASK)), "{t:?}");
}

#[test]
fn reset_release_still_asserted_is_not_success() {
    setup();
    let e = board::Engine::new(false);
    state(|s| s.reads = [(0, MASK), (0, FE)].into());
    assert!(hw::cold_reset(&e).is_err());
}

#[test]
fn legacy_reset_failure_releases_power_and_clocks_on_probe_unwind() {
    setup();
    state(|s| s.fail_legacy = true);
    let e = board::Engine::new(true);
    assert_eq!(hw::activate(&e), Err(-5));
    hw::shutdown(&e);
    hw::shutdown(&e);
    no_ownership();
    let t = trace();
    assert_eq!(t.iter().filter(|x| **x == E::LegacyReset).count(), 1);
    assert_eq!(t.iter().filter(|x| **x == E::Pm(false)).count(), 1);
    assert!(!t.contains(&E::IrqInit));
}
