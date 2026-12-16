// SPDX-License-Identifier: GPL-2.0-only
//! Real Rust interrupt and NAPI control logic; hardware and Linux NAPI seams.
#![allow(dead_code, reason = "unused Linux driver entry points")]
#![deny(unsafe_op_in_unsafe_fn)]
use std::{cell::RefCell, collections::VecDeque, ffi::c_void, marker::PhantomData, ptr::null_mut};

type Ptr = *mut c_void;
#[path = "../src/irq.rs"]
mod irq;

const TX: bool = true;
const RX: bool = false;
const TX_DONE: u32 = 1 << 28;
const RX_DONE: u32 = 1 << 16;
const TX_MASK: u32 = 1;
const RX_MASK: u32 = 2;
const TX_STATUS: u32 = 3;
const RX_STATUS: u32 = 4;
const PD_DELAY: u32 = 5;
const QD_DELAY: u32 = 6;
const STATS: u32 = 8;
const OTHER: u32 = 0x80;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum E {
    Event(bool),
    Prep(bool),
    Mask(bool, u32, bool),
    Suppressed(bool),
    Schedule(bool),
    Ack(u32, u32),
    Poll(bool, i32),
    Log(bool, i32),
    Complete(bool, i32),
    Stats,
    Rcu(bool),
    Running(bool),
    Napi(bool, bool),
    Drain,
    Flush(bool),
    DimLock(bool),
}

#[derive(Default)]
struct State {
    qdma: bool,
    shared: bool,
    running: bool,
    masks: [u32; 2],
    pending: [u32; 2],
    stats: u32,
    delay: [u32; 2],
    dim_lock: bool,
    enabled: [bool; 2],
    scheduled: [bool; 2],
    missed: [bool; 2],
    rcus: usize,
    close_at_complete: bool,
    script: VecDeque<(bool, i32, bool)>,
    trace: Vec<E>,
}

thread_local! { static STATE: RefCell<State> = RefCell::new(State::default()); }
fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}
fn setup(qdma: bool, shared: bool) {
    state(|s| {
        *s = State::default();
        s.qdma = qdma;
        s.shared = shared;
        s.masks = [OTHER; 2];
    });
}
fn trace() -> Vec<E> {
    state(|s| std::mem::take(&mut s.trace))
}
fn note(e: E) {
    state(|s| s.trace.push(e));
}
fn napi(tx: bool) -> Ptr {
    std::ptr::without_provenance_mut(if tx { 2 } else { 1 })
}
fn is_tx(p: Ptr) -> bool {
    p as usize == 2
}
fn done(tx: bool) -> u32 {
    if tx { TX_DONE } else { RX_DONE }
}
fn running() -> board::Engine<'static> {
    let e = unsafe { board::Engine::borrow(null_mut()) };
    irq::start(&e);
    trace();
    e
}
fn poll(tx: bool, budget: i32) -> i32 {
    unsafe {
        if tx {
            irq::mtk_napi_tx(napi(tx), budget)
        } else {
            irq::mtk_napi_rx(napi(tx), budget)
        }
    }
}
fn interrupt(tx: bool) {
    unsafe {
        if tx {
            irq::mtk_handle_irq_tx(0, null_mut());
        } else {
            irq::mtk_handle_irq_rx(0, null_mut());
        }
    }
}

mod board {
    use super::*;
    pub struct Soc {
        pub rx_done: u32,
        qdma: bool,
    }
    impl Soc {
        pub const fn qdma(&self) -> bool {
            self.qdma
        }
    }
    pub struct Regs {
        pub tx_status: u32,
        pub tx_mask: u32,
        pub rx_status: u32,
        pub rx_mask: u32,
        pub pdma_delay: u32,
        pub qdma_delay: u32,
    }
    pub struct Engine<'a> {
        pub raw: Ptr,
        pub soc: Soc,
        pub regs: Regs,
        _l: PhantomData<&'a ()>,
    }
    impl Engine<'_> {
        pub unsafe fn borrow(raw: Ptr) -> Self {
            state(|s| Self {
                raw,
                soc: Soc {
                    rx_done: RX_DONE,
                    qdma: s.qdma,
                },
                regs: Regs {
                    tx_status: TX_STATUS,
                    tx_mask: TX_MASK,
                    rx_status: RX_STATUS,
                    rx_mask: if s.shared { TX_MASK } else { RX_MASK },
                    pdma_delay: PD_DELAY,
                    qdma_delay: QD_DELAY,
                },
                _l: PhantomData,
            })
        }
        pub fn read(&self, reg: u32) -> u32 {
            state(|s| match reg {
                TX_MASK => s.masks[1],
                RX_MASK => s.masks[0],
                TX_STATUS => s.pending[1],
                RX_STATUS => s.pending[0],
                PD_DELAY => s.delay[0],
                QD_DELAY => s.delay[1],
                STATS => s.stats,
                _ => unreachable!(),
            })
        }
        pub fn write(&self, reg: u32, val: u32) {
            state(|s| match reg {
                TX_STATUS | RX_STATUS => {
                    let idx = usize::from(reg == TX_STATUS);
                    s.pending[idx] &= !val;
                    s.trace.push(E::Ack(reg, val));
                }
                PD_DELAY | QD_DELAY => {
                    assert!(s.dim_lock);
                    s.delay[usize::from(reg == QD_DELAY)] = val;
                }
                STATS => {
                    s.stats &= !val;
                    s.trace.push(E::Ack(reg, val));
                }
                _ => unreachable!(),
            });
        }
    }
    pub unsafe fn fe_os_hw(_: Ptr) -> Ptr {
        null_mut()
    }
}

fn poll_helper(tx: bool, budget: i32) -> i32 {
    state(|s| {
        s.trace.push(E::Poll(tx, budget));
        let (kind, count, pending) = s.script.pop_front().unwrap_or((tx, 0, false));
        assert_eq!(kind, tx);
        assert!(count <= budget);
        if pending {
            s.pending[usize::from(tx)] |= done(tx);
        }
        count
    })
}
mod tx {
    use super::*;
    pub unsafe fn mtk_poll_tx(_: Ptr, budget: i32) -> i32 {
        poll_helper(TX, budget)
    }
}
mod rx {
    use super::*;
    pub unsafe fn mtk_poll_rx(_: Ptr, budget: i32, _: Ptr) -> i32 {
        poll_helper(RX, budget)
    }
}
mod stats {
    use super::*;
    pub unsafe fn mtk_stats_update(_: Ptr) {
        note(E::Stats);
    }
}

macro_rules! abi {
    ($name:ident($($arg:tt: $ty:ty),*) $(-> $ret:ty)? $body:block) => {
        #[unsafe(no_mangle)]
        extern "C" fn $name($($arg: $ty),*) $(-> $ret)? $body
    };
}
abi!(fe_os_irq_owner(_: Ptr, _: bool) -> Ptr { null_mut() });
abi!(fe_os_irq_napi(_: Ptr, tx: bool) -> Ptr { napi(tx) });
abi!(fe_os_irq_event(_: Ptr, tx: bool) { note(E::Event(tx)); });
abi!(fe_os_irq_mask(_: Ptr, tx: bool, reg: u32, bits: u32, enable: bool) {
    state(|s| {
        if enable && !s.running {
            s.trace.push(E::Suppressed(tx));
            return;
        }
        s.trace.push(E::Mask(tx, bits, enable));
        let mask = &mut s.masks[usize::from(reg == TX_MASK)];
        if enable { *mask |= bits; } else { *mask &= !bits; }
    });
});
abi!(fe_os_irq_running(_: Ptr, yes: bool) {
    state(|s| s.running = yes); note(E::Running(yes));
});
abi!(fe_os_irq_log(_: Ptr, tx: bool, n: i32, _: u32, _: u32) { note(E::Log(tx, n)); });
abi!(fe_os_irq_complete(n: Ptr, done: i32) -> bool {
    state(|s| {
        let tx = is_tx(n);
        let i = usize::from(tx);
        assert!(s.rcus > 0 && s.scheduled[i]);
        s.trace.push(E::Complete(tx, done));
        if s.close_at_complete {
            s.running = false;
            s.trace.push(E::Running(false));
        }
        if std::mem::take(&mut s.missed[i]) { return false; }
        s.scheduled[i] = false;
        true
    })
});
abi!(fe_os_irq_poll_enter() {
    state(|s| { s.rcus += 1; s.trace.push(E::Rcu(true)); });
});
abi!(fe_os_irq_poll_exit() {
    state(|s| { s.rcus -= 1; s.trace.push(E::Rcu(false)); });
});
abi!(fe_os_irq_drain() {
    state(|s| {
        assert!(!s.running && !s.enabled[0] && !s.enabled[1] && s.rcus == 0);
        s.trace.push(E::Drain);
    });
});
abi!(fe_os_irq_flush_dim(_: Ptr, tx: bool) { note(E::Flush(tx)); });
abi!(fe_os_irq_dim_owner(_: Ptr, _: bool) -> Ptr { null_mut() });
abi!(fe_os_irq_moderation(_: Ptr, tx: bool, usec: &mut u32, packets: &mut u32) {
    (*usec, *packets) = if tx { (2400, 3) } else { (21, 2) };
});
abi!(fe_os_irq_dim_lock(_: Ptr) {
    state(|s| { assert!(!s.dim_lock); s.dim_lock = true; s.trace.push(E::DimLock(true)); });
});
abi!(fe_os_irq_dim_unlock(_: Ptr, _: bool) {
    state(|s| { assert!(s.dim_lock); s.dim_lock = false; s.trace.push(E::DimLock(false)); });
});
abi!(napi_schedule_prep(n: Ptr) -> bool {
    state(|s| {
        let tx = is_tx(n);
        let i = usize::from(tx);
        s.trace.push(E::Prep(tx));
        if !s.enabled[i] { return false; }
        if s.scheduled[i] { s.missed[i] = true; return false; }
        s.scheduled[i] = true;
        true
    })
});
abi!(__napi_schedule(n: Ptr) { note(E::Schedule(is_tx(n))); });
abi!(napi_enable(n: Ptr) {
    state(|s| {
        let tx = is_tx(n);
        let i = usize::from(tx);
        assert!(!s.enabled[i]);
        s.enabled[i] = true;
        s.trace.push(E::Napi(tx, true));
    });
});
abi!(napi_disable(n: Ptr) {
    state(|s| {
        let tx = is_tx(n);
        let i = usize::from(tx);
        assert!(s.enabled[i]);
        s.enabled[i] = false;
        s.scheduled[i] = false;
        s.trace.push(E::Napi(tx, false));
    });
});

#[test]
fn shared_legacy_both_halves_only_schedule_enabled_and_pending_directions() {
    setup(false, true);
    let _ = running();
    state(|s| s.pending = [RX_DONE, TX_DONE]);
    assert_eq!(unsafe { irq::mtk_handle_irq(0, null_mut()) }, 1);
    assert_eq!(
        trace(),
        [
            E::Event(RX),
            E::Prep(RX),
            E::Mask(RX, RX_DONE, false),
            E::Schedule(RX),
            E::Event(TX),
            E::Prep(TX),
            E::Mask(TX, TX_DONE, false),
            E::Schedule(TX)
        ]
    );
    state(|s| assert_eq!(s.masks[1], OTHER));
    // Pending but masked is not scheduled again by the shared ISR.
    assert_eq!(unsafe { irq::mtk_handle_irq(0, null_mut()) }, 1);
    assert!(trace().is_empty());
}

#[test]
fn budget_exhaustion_and_new_arrival_keep_repolling_without_rearm() {
    setup(true, false);
    let _ = running();
    interrupt(RX);
    trace();
    state(|s| s.script = [(RX, 2, true), (RX, 2, true)].into());
    assert_eq!(poll(RX, 4), 4);
    assert_eq!(
        trace(),
        [
            E::Ack(RX_STATUS, RX_DONE),
            E::Poll(RX, 4),
            E::Log(RX, 2),
            E::Ack(RX_STATUS, RX_DONE),
            E::Poll(RX, 2),
            E::Log(RX, 2)
        ]
    );
    state(|s| s.script = [(RX, 1, false)].into());
    assert_eq!(poll(RX, 4), 1);
    assert_eq!(
        trace(),
        [
            E::Ack(RX_STATUS, RX_DONE),
            E::Poll(RX, 4),
            E::Log(RX, 1),
            E::Rcu(true),
            E::Complete(RX, 1),
            E::Mask(RX, RX_DONE, true),
            E::Rcu(false)
        ]
    );
    state(|s| assert_eq!(s.masks, [RX_DONE | OTHER, TX_DONE | OTHER]));
}

#[test]
fn sticky_rx_with_no_completed_descriptor_yields_one_turn_not_internal_spin() {
    setup(true, false);
    let _ = running();
    interrupt(RX);
    trace();
    state(|s| s.script = [(RX, 0, true)].into());
    assert_eq!(poll(RX, 7), 7);
    assert_eq!(
        trace(),
        [E::Ack(RX_STATUS, RX_DONE), E::Poll(RX, 7), E::Log(RX, 0)]
    );
    assert_eq!(poll(RX, 7), 0);
    assert!(trace().contains(&E::Mask(RX, RX_DONE, true)));
}

#[test]
fn missed_napi_completion_leaves_only_its_direction_masked() {
    setup(true, false);
    let _ = running();
    interrupt(TX);
    interrupt(TX); // NAPI owns TX already; kernel sets MISSED.
    state(|s| s.script = [(TX, 1, false)].into());
    trace();
    assert_eq!(poll(TX, 16), 1);
    assert_eq!(
        trace(),
        [
            E::Ack(TX_STATUS, TX_DONE),
            E::Poll(TX, 16),
            E::Log(TX, 1),
            E::Rcu(true),
            E::Complete(TX, 1),
            E::Rcu(false)
        ]
    );
    state(|s| assert_eq!(s.masks, [RX_DONE | OTHER, OTHER]));
    assert_eq!(poll(TX, 16), 0);
    assert!(trace().contains(&E::Mask(TX, TX_DONE, true)));
}

#[test]
fn tx_status_reassertion_returns_budget_without_completing() {
    for qdma in [false, true] {
        setup(qdma, !qdma);
        let _ = running();
        interrupt(TX);
        trace();
        state(|s| {
            s.stats = 3 << 28;
            s.script = [(TX, 2, true)].into();
        });
        assert_eq!(poll(TX, 8), 8);
        let mut expected = Vec::new();
        if qdma {
            expected.extend([E::Stats, E::Ack(STATS, 3 << 28)]);
        }
        expected.extend([E::Ack(TX_STATUS, TX_DONE), E::Poll(TX, 8), E::Log(TX, 2)]);
        assert_eq!(trace(), expected);
    }
}

#[test]
fn stop_drains_completion_before_dim_flush_and_masks_a_late_rearm() {
    setup(true, false);
    let e = running();
    interrupt(TX);
    trace();
    state(|s| s.close_at_complete = true);
    assert_eq!(poll(TX, 8), 0);
    assert_eq!(
        trace(),
        [
            E::Ack(TX_STATUS, TX_DONE),
            E::Poll(TX, 8),
            E::Log(TX, 0),
            E::Rcu(true),
            E::Complete(TX, 0),
            E::Running(false),
            E::Suppressed(TX),
            E::Rcu(false)
        ]
    );
    irq::stop(&e);
    assert_eq!(
        trace(),
        [
            E::Running(false),
            E::Mask(TX, TX_DONE, false),
            E::Mask(RX, RX_DONE, false),
            E::Napi(TX, false),
            E::Napi(RX, false),
            E::Drain,
            E::Flush(RX),
            E::Flush(TX)
        ]
    );
    state(|s| assert_eq!(s.masks, [OTHER, OTHER]));
}

#[test]
fn dim_programming_reuses_pdma_shadow_then_updates_both_engines() {
    for qdma in [false, true] {
        setup(qdma, !qdma);
        let e = unsafe { board::Engine::borrow(null_mut()) };
        irq::initialize(&e);
        let result = (0x8378 << 16) | 0x8202;
        state(|s| assert_eq!(s.delay, [result, if qdma { result } else { 0 }]));
        assert_eq!(
            trace(),
            [
                E::DimLock(true),
                E::DimLock(false),
                E::DimLock(true),
                E::DimLock(false),
                E::Mask(TX, u32::MAX, false),
                E::Mask(RX, u32::MAX, false)
            ]
        );
    }
}

#[test]
#[ignore = "use FE_IRQ_STOCK_C with irq-host.sh to compile the upstream reference"]
fn pinned_c_positive_poll_trace() {
    let c = std::fs::read_to_string(std::env::var("FE_IRQ_EXPECTED").unwrap()).unwrap();
    let mut rust = String::new();
    let scenarios: &[(bool, bool, i32, &[(i32, bool)])] = &[
        (RX, true, 4, &[(2, true), (1, false)]),
        (RX, true, 4, &[(2, true), (2, true)]),
        (TX, true, 8, &[(2, true)]),
        (TX, false, 8, &[(1, false)]),
    ];
    for &(tx, accept, budget, steps) in scenarios {
        setup(true, false);
        let _ = running();
        interrupt(tx);
        trace();
        state(|s| {
            s.script = steps.iter().map(|&(n, p)| (tx, n, p)).collect();
            s.missed[usize::from(tx)] = !accept;
        });
        let result = poll(tx, budget);
        let t = trace();
        let mut count = 0;
        let mut budgets = 0;
        let mut acks = 0;
        let mut completions = 0;
        let mut rearms = 0;
        for e in t {
            match e {
                E::Poll(_, n) => {
                    count += 1;
                    budgets = budgets * 10 + n;
                }
                E::Ack(_, _) => {
                    acks += 1;
                }
                E::Complete(_, _) => {
                    completions += 1;
                }
                E::Mask(_, _, true) => {
                    rearms += 1;
                }
                _ => {}
            }
        }
        use std::fmt::Write as _;
        writeln!(
            rust,
            "{result} {count} {acks} {budgets} {completions} {rearms}"
        )
        .unwrap();
    }
    assert_eq!(c, rust);
}
