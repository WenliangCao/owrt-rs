// SPDX-License-Identifier: GPL-2.0-only
//! Exercise production RTNL transition logic with synchronous Linux ABI stubs.
use std::{cell::RefCell, collections::VecDeque, ffi::c_void, marker::PhantomData, ptr::null_mut};

type Ptr = *mut c_void;
#[expect(dead_code, reason = "production probe is not part of this harness")]
#[path = "../src/control.rs"]
mod control;

const ETH: usize = 1;
const MAC0: usize = 2;
const OLD: usize = 10;
const WED: usize = 11;
const PROG: usize = 20;
const QDMA: u32 = 0xa00;
const PDMA: u32 = 0xb00;

fn ptr(n: usize) -> Ptr {
    n as Ptr
}
fn port(n: Ptr) -> usize {
    n as usize - MAC0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    Power(usize, bool),
    Connect(usize),
    Disconnect(usize),
    Link(usize, bool),
    Queues(usize, bool),
    Active(u8),
    DmaStart(usize, usize),
    DmaStop(u32),
    Free(usize),
    Retain(bool),
    Domain(usize),
    Commit(Option<usize>),
    Xdp(usize),
    ProgPut(usize),
    Irq(bool),
    Reset,
    Close(usize),
    Failed(usize),
    Lock(bool),
}

struct State {
    active: u8,
    up: u8,
    powered: u8,
    connected: u8,
    irqs: bool,
    allocated: bool,
    retained: bool,
    locked: bool,
    domain: usize,
    retired: Option<usize>,
    mapped_domain: usize,
    xdp: [usize; 2],
    bidirectional: bool,
    request: usize,
    hwlro: bool,
    qbusy: bool,
    pbusy: bool,
    ppe_pending: bool,
    recovery_failed: bool,
    ppe_busy: u8,
    stops: [usize; 2],
    mtus: [u32; 2],
    failures: VecDeque<(Event, i32)>,
    trace: Vec<Event>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            active: 0,
            up: 0,
            powered: 0,
            connected: 0,
            irqs: false,
            allocated: false,
            retained: false,
            locked: false,
            domain: OLD,
            retired: None,
            mapped_domain: 0,
            xdp: [0; 2],
            bidirectional: false,
            request: PROG,
            hwlro: false,
            qbusy: false,
            pbusy: false,
            ppe_pending: false,
            recovery_failed: false,
            ppe_busy: 0,
            stops: [0; 2],
            mtus: [1500; 2],
            failures: VecDeque::new(),
            trace: Vec::new(),
        }
    }
}

thread_local! { static STATE: RefCell<State> = RefCell::new(State::default()); }
fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}
fn record(e: Event) {
    state(|s| s.trace.push(e));
}
fn event(s: &mut State, e: Event) -> i32 {
    s.trace.push(e);
    match s.failures.front() {
        Some(&(expected, rc)) if expected == e => {
            s.failures.pop_front();
            rc
        }
        _ => 0,
    }
}
fn scenario() {
    state(|s| *s = State::default());
}
fn trace() -> Vec<Event> {
    state(|s| std::mem::take(&mut s.trace))
}
fn ordered(t: &[Event], picks: &[Event]) {
    let mut left = picks.iter();
    let mut next = left.next();
    for e in t {
        if next == Some(e) {
            next = left.next();
        }
    }
    assert!(
        next.is_none(),
        "expected {picks:?}, saw {t:?}; missing {next:?}"
    );
}
fn count(t: &[Event], e: Event) -> usize {
    t.iter().filter(|x| **x == e).count()
}

mod board {
    use super::*;
    pub const PORTS: u32 = 3;
    pub const ETH_OVERHEAD: u32 = 18;
    pub struct Soc {
        pub version: u8,
        pub ppes: u8,
        pub offload: u8,
    }
    impl Soc {
        pub const fn legacy(&self) -> bool {
            false
        }
        pub const fn qdma(&self) -> bool {
            true
        }
    }
    pub struct Regs {
        pub qdma_global: u32,
        pub pdma_global: u32,
        pub to_ppe: [u32; 3],
    }
    pub struct Engine<'a> {
        pub raw: Ptr,
        pub soc: Soc,
        pub regs: Regs,
        lifetime: PhantomData<&'a ()>,
    }
    impl Engine<'_> {
        pub unsafe fn borrow(raw: Ptr) -> Self {
            Self {
                raw,
                soc: Soc {
                    version: 2,
                    ppes: 2,
                    offload: 2,
                },
                regs: Regs {
                    qdma_global: QDMA,
                    pdma_global: PDMA,
                    to_ppe: [1, 2, 0],
                },
                lifetime: PhantomData,
            }
        }
        pub fn ports(&self) -> impl Iterator<Item = (u32, Ptr)> {
            [(0, ptr(MAC0)), (1, ptr(MAC0 + 1))].into_iter()
        }
        pub fn ppes(&self) -> impl Iterator<Item = Ptr> {
            [ptr(30), ptr(31)].into_iter()
        }
        pub fn update(&self, _: u32, _: u32, _: u32) {}
        pub fn write(&self, _: u32, _: u32) {}
    }
    pub unsafe fn fe_os_mac(dev: Ptr) -> Ptr {
        dev
    }
    pub unsafe fn fe_os_hw(_: Ptr) -> Ptr {
        ptr(ETH)
    }
    pub unsafe fn fe_os_mtu(dev: Ptr) -> u32 {
        state(|s| s.mtus[port(dev)])
    }
}

mod irq {
    use super::*;
    pub fn start(_: &board::Engine<'_>) {
        state(|s| {
            assert!(!s.irqs && s.allocated);
            s.irqs = true;
        });
        record(Event::Irq(true));
    }
    pub fn stop(_: &board::Engine<'_>) {
        state(|s| {
            assert!(s.irqs && s.active == 0);
            s.irqs = false;
        });
        record(Event::Irq(false));
    }
    pub fn mask_all(_: &board::Engine<'_>) {}
}

mod dma {
    use super::*;
    pub unsafe fn mtk_page_pool_enabled(_: Ptr) -> bool { true }
    pub unsafe fn mtk_start_dma(_: Ptr) -> i32 {
        state(|s| {
            assert!(!s.allocated && !s.retained && s.retired.is_none() && s.active == 0);
            let prog = s.xdp[0].max(s.xdp[1]);
            let e = Event::DmaStart(s.domain, prog);
            let rc = event(s, e);
            if rc == 0 {
                s.allocated = true;
                s.mapped_domain = s.domain;
                s.bidirectional = prog != 0;
            }
            rc
        })
    }
    pub unsafe fn mtk_stop_dma(_: Ptr, reg: u32) -> bool {
        state(|s| {
            assert!(!s.irqs && s.active == 0 && s.allocated);
            s.trace.push(Event::DmaStop(reg));
            match reg {
                QDMA => !s.qbusy,
                PDMA => !s.pbusy,
                _ => unreachable!(),
            }
        })
    }
    pub unsafe fn mtk_dma_free(_: Ptr) {
        state(|s| {
            assert!(s.allocated && !s.irqs && !s.qbusy && !s.pbusy && s.active == 0);
            let domain = s.retired.unwrap_or(s.domain);
            assert_eq!(domain, s.mapped_domain);
            s.trace.push(Event::Free(domain));
            s.allocated = false;
        });
    }
}
mod link {
    use super::*;
    pub unsafe fn mtk_set_mcr_max_rx(_: Ptr, _: u32) {}
    pub unsafe fn mtk_uses_dsa(_: Ptr) -> bool {
        false
    }
}

// Linux ABI stubs. Pointer tokens are never dereferenced; the exported
// signatures deliberately match the original control.rs imports.
macro_rules! abi {
    ($name:ident($($arg:tt: $ty:ty),*) $(-> $ret:ty)? $body:block) => {
        #[unsafe(no_mangle)]
        extern "C" fn $name($($arg: $ty),*) $(-> $ret)? $body
    };
}
abi!(fe_os_active(_: Ptr) -> u8 { state(|s| s.active) });
abi!(fe_os_set_active(_: Ptr, mask: u8) { state(|s| s.active = mask); record(Event::Active(mask)); });
abi!(fe_os_retained(_: Ptr) -> bool { state(|s| s.retained) });
abi!(fe_os_retain(_: Ptr, retain: bool) { state(|s| s.retained = retain); record(Event::Retain(retain)); });
abi!(fe_os_recovery_failed(_: Ptr) -> bool { state(|s| s.recovery_failed) });
abi!(fe_os_control_reset(_: Ptr) { record(Event::Reset); });
abi!(fe_os_mac_id(mac: Ptr) -> u32 { port(mac) as u32 });
abi!(fe_os_set_ppe(_: Ptr, _: u8) {});
abi!(fe_os_can_forward(_: Ptr, _: u32) -> bool { true });
abi!(fe_os_dsa(_: Ptr) -> bool { false });
abi!(fe_os_dsa_slot(_: Ptr, _: u32) -> i32 { 0 });
abi!(fe_os_dsa_release(_: Ptr, _: u32) {});
abi!(fe_os_phy_power(mac: Ptr, on: bool) -> i32 {
    state(|s| {
        let n = port(mac);
        let rc = event(s, Event::Power(n, on));
        if rc == 0 {
            if on { assert_eq!(s.powered & (1 << n), 0); s.powered |= 1 << n; }
            else { assert_ne!(s.powered & (1 << n), 0); s.powered &= !(1 << n); }
        }
        rc
    })
});
abi!(fe_os_phy_connect(dev: Ptr, _: Ptr) -> i32 {
    state(|s| {
        let n = port(dev);
        assert!(s.powered & (1 << n) != 0 && s.connected & (1 << n) == 0);
        let rc = event(s, Event::Connect(n));
        if rc == 0 { s.connected |= 1 << n; }
        rc
    })
});
abi!(fe_os_link_handle(mac: Ptr) -> Ptr { mac });
abi!(fe_os_queues(dev: Ptr, start: bool) { record(Event::Queues(port(dev), start)); });
abi!(fe_os_xdp_attached(_: Ptr) -> bool { state(|s| s.xdp != [0, 0]) });
abi!(fe_os_xdp_ready(_: Ptr) -> bool { state(|s| s.allocated && s.bidirectional) });
abi!(fe_os_xdp_exchange(mac: Ptr, prog: Ptr) -> Ptr {
    let p = prog as usize;
    record(Event::Xdp(p));
    ptr(state(|s| std::mem::replace(&mut s.xdp[port(mac)], p)))
});
abi!(fe_os_xdp_request(_: Ptr, prog: &mut Ptr) -> bool {
    *prog = ptr(state(|s| s.request)); true
});
abi!(fe_os_xdp_limit() -> u32 { 3500 });
abi!(fe_os_hwlro(_: Ptr) -> bool { state(|s| s.hwlro) });
abi!(fe_os_xdp_reject(_: Ptr, _: bool) {});
abi!(fe_os_invalid_mtu(_: Ptr) {});
abi!(fe_os_set_mtu(dev: Ptr, mtu: i32) { state(|s| s.mtus[port(dev)] = mtu as u32); });
abi!(fe_os_failed_restart(_: Ptr, dev: Ptr) { record(Event::Failed(port(dev))); });
abi!(fe_os_up(dev: Ptr) -> bool { state(|s| s.up & (1 << port(dev)) != 0) });
abi!(fe_os_close_bundle(_: Ptr, mask: u8) {
    for n in 0..2 {
        if mask & (1 << n) != 0 { dev_close(ptr(MAC0 + n)); }
    }
});
abi!(fe_os_domain_request(_: Ptr, target: Ptr) {
    state(|s| {
        assert_eq!(s.active, 0);
        let previous = std::mem::replace(&mut s.domain, target as usize);
        s.trace.push(Event::Domain(s.domain));
        if s.retained && s.retired.is_none() { s.retired = Some(previous); }
    });
});
abi!(fe_os_domain_commit(_: Ptr) {
    state(|s| { assert!(!s.retained); s.trace.push(Event::Commit(s.retired.take())); });
});
abi!(fe_os_domain_put(_: Ptr, _: bool) {});
abi!(phylink_start(pl: Ptr) {
    let n = port(pl);
    state(|s| assert!(s.connected & s.active & (1 << n) != 0));
    record(Event::Link(n, true));
});
abi!(phylink_stop(pl: Ptr) {
    let n = port(pl);
    state(|s| assert!(s.connected & s.active & (1 << n) != 0));
    record(Event::Link(n, false));
});
abi!(phylink_disconnect_phy(pl: Ptr) {
    let n = port(pl);
    state(|s| { assert_ne!(s.connected & (1 << n), 0); s.connected &= !(1 << n); });
    record(Event::Disconnect(n));
});
abi!(bpf_prog_put(prog: Ptr) { record(Event::ProgPut(prog as usize)); });
abi!(mtk_ppe_update_mtu(_: Ptr, _: i32) {});
abi!(mtk_ppe_start(_: Ptr) {});
abi!(fe_os_ppe_pending(_: Ptr) -> bool { state(|s| s.ppe_pending) });
abi!(fe_os_ppe_pending_set(_: Ptr, pending: bool) { state(|s| s.ppe_pending = pending); });
abi!(mtk_ppe_stop(p: Ptr) -> i32 {
    let n = p as usize - 30;
    state(|s| {
        s.stops[n] += 1;
        if s.ppe_busy & (1 << n) != 0 { -110 } else { 0 }
    })
});
abi!(rtnl_lock() { state(|s| { assert!(!s.locked); s.locked = true; }); record(Event::Lock(true)); });
abi!(rtnl_unlock() { state(|s| { assert!(s.locked); s.locked = false; }); record(Event::Lock(false)); });
abi!(dev_close(dev: Ptr) {
    let n = port(dev);
    record(Event::Close(n));
    state(|s| s.up &= !(1 << n));
    // Linux may invoke ndo_stop after an internal failed restart.
    unsafe { control::mtk_stop(dev); }
});
abi!(dev_open(dev: Ptr, _: Ptr) -> i32 {
    let rc = unsafe { control::mtk_open(dev) };
    if rc == 0 { state(|s| s.up |= 1 << port(dev)); }
    rc
});

fn open(n: usize) -> i32 {
    dev_open(ptr(MAC0 + n), null_mut())
}
fn close(n: usize) {
    dev_close(ptr(MAC0 + n));
}

#[test]
fn manual_open_does_not_bypass_failed_reset_with_no_outstanding_dma() {
    scenario();
    state(|s| s.recovery_failed = true);
    for port in [0, 1] {
        assert_eq!(open(port), -5);
        state(|s| {
            assert!(!s.allocated && !s.irqs && s.active == 0 && s.powered == 0);
            assert_eq!(std::mem::take(&mut s.trace), vec![Event::Reset]);
        });
    }
    state(|s| s.recovery_failed = false);
    assert_eq!(open(1), 0);
    close(1);
}

#[test]
fn failed_open_does_not_spend_sibling_ownership() {
    for failed in [Event::Power(1, true), Event::Connect(1)] {
        scenario();
        assert_eq!(open(0), 0);
        state(|s| s.failures.push_back((failed, -19)));
        assert_eq!(open(1), -19);
        close(1);
        state(|s| {
            assert_eq!((s.active, s.up, s.powered, s.connected), (1, 1, 1, 1));
            assert!(s.allocated && s.irqs && s.failures.is_empty());
        });
        close(0);
        close(0);
        let t = trace();
        assert_eq!(count(&t, Event::DmaStart(OLD, 0)), 1);
        assert_eq!(count(&t, Event::Free(OLD)), 1);
        ordered(
            &t,
            &[
                failed,
                Event::Link(0, false),
                Event::Active(0),
                Event::Queues(0, false),
                Event::Disconnect(0),
                Event::Irq(false),
                Event::DmaStop(QDMA),
                Event::DmaStop(PDMA),
                Event::Free(OLD),
                Event::Power(0, false),
            ],
        );
    }
}

#[test]
fn first_dma_error_disconnects_and_releases_only_acquired_phy() {
    scenario();
    state(|s| s.failures.push_back((Event::DmaStart(OLD, 0), -12)));
    assert_eq!(open(0), -12);
    close(0);
    assert_eq!(
        trace(),
        [
            Event::Power(0, true),
            Event::Connect(0),
            Event::DmaStart(OLD, 0),
            Event::Disconnect(0),
            Event::Power(0, false),
            Event::Close(0)
        ]
    );
}

#[test]
fn busy_engine_retained_and_reap_is_required_before_open() {
    for engine in [QDMA, PDMA] {
        scenario();
        assert_eq!(open(0), 0);
        state(|s| {
            s.qbusy = engine == QDMA;
            s.pbusy = engine == PDMA;
        });
        close(0);
        assert_eq!(open(1), -16);
        let t = trace();
        assert_eq!(count(&t, Event::Free(OLD)), 0);
        assert_eq!(count(&t, Event::Power(1, true)), 0);
        assert_eq!(count(&t, Event::DmaStop(QDMA)), 2);
        assert_eq!(count(&t, Event::DmaStop(PDMA)), 2);
        assert_eq!(count(&t, Event::Reset), 1);
        state(|s| {
            s.pbusy = false;
            s.qbusy = false;
        });
        assert_eq!(open(1), 0);
        ordered(
            &trace(),
            &[
                Event::DmaStop(QDMA),
                Event::DmaStop(PDMA),
                Event::Free(OLD),
                Event::Retain(false),
                Event::Power(1, true),
                Event::DmaStart(OLD, 0),
                Event::Active(2),
            ],
        );
    }
}

#[test]
fn busy_ppe_blocks_start_even_with_both_ring_engines_idle() {
    for busy in 1..=3 {
        scenario();
        assert_eq!(open(0), 0);
        state(|s| s.ppe_busy = busy);
        close(0);
        state(|s| {
            assert!(!s.retained && !s.allocated && s.ppe_pending);
            assert_eq!(s.stops, [1, 1]);
        });
        assert_eq!(count(&trace(), Event::Reset), 1);
        assert_eq!(open(1), -16);
        state(|s| {
            assert_eq!(s.stops, [2, 2]);
            assert_eq!((s.active, s.powered), (0, 0));
            s.ppe_busy = 0;
        });
        assert_eq!(open(1), 0);
        state(|s| assert_eq!((s.stops, s.ppe_pending), ([3, 3], false)));
    }
}

#[test]
fn xdp_direction_switch_failure_restores_old_program_and_all_open_ports() {
    for failed in [Event::DmaStart(OLD, PROG), Event::Connect(1)] {
        scenario();
        assert_eq!(open(0), 0);
        assert_eq!(open(1), 0);
        trace();
        state(|s| s.failures.push_back((failed, -12)));
        let rc = unsafe { control::mtk_xdp(ptr(MAC0), ptr(41)) };
        assert_eq!(rc, -12);
        state(|s| assert_eq!((s.active, s.up, s.xdp, s.allocated), (3, 3, [0, 0], true)));
        let t = trace();
        ordered(
            &t,
            &[
                Event::Free(OLD),
                Event::Xdp(PROG),
                failed,
                Event::Xdp(0),
                Event::DmaStart(OLD, 0),
                Event::Active(1),
                Event::Active(3),
            ],
        );
        assert_eq!(
            count(&t, Event::Free(OLD)),
            if failed == Event::Connect(1) { 2 } else { 1 }
        );
        assert!(!t.iter().any(|e| matches!(e, Event::ProgPut(_))));
    }
}

#[test]
fn xdp_replacement_keeps_dma_direction_and_puts_old_program_once() {
    scenario();
    assert_eq!(open(0), 0);
    assert_eq!(open(1), 0);
    assert_eq!(unsafe { control::mtk_xdp(ptr(MAC0), ptr(41)) }, 0);
    state(|s| s.request = PROG + 1);
    trace();
    assert_eq!(unsafe { control::mtk_xdp(ptr(MAC0), ptr(41)) }, 0);
    assert_eq!(trace(), [Event::Xdp(PROG + 1), Event::ProgPut(PROG)]);
    state(|s| s.request = 0);
    assert_eq!(unsafe { control::mtk_xdp(ptr(MAC0), ptr(41)) }, 0);
    assert_eq!(trace(), [Event::Xdp(0), Event::ProgPut(PROG + 1)]);
    state(|s| assert!(s.bidirectional));
    close(0);
    close(1);
    assert_eq!(open(0), 0);
    state(|s| assert!(!s.bidirectional));
}

#[test]
fn xdp_owner_unregister_cannot_orphan_a_program_or_restart_a_sibling() {
    scenario();
    assert_eq!(open(0), 0);
    assert_eq!(open(1), 0);
    let set = |port: usize, program: usize| {
        state(|s| s.request = program);
        // SAFETY: both MAC tokens and this request are owned by the fixture.
        unsafe { control::mtk_xdp(ptr(MAC0 + port), ptr(41)) }
    };
    assert_eq!(set(0, PROG), 0);
    trace();
    assert_eq!(set(1, PROG + 1), 0);
    assert_eq!(trace(), [Event::Xdp(PROG + 1)]);
    state(|s| assert_eq!(s.xdp, [PROG, PROG + 1]));
    close(0);
    trace();
    assert_eq!(set(0, 0), 0);
    assert_eq!(trace(), [Event::Xdp(0), Event::ProgPut(PROG)]);
    state(|s| assert_eq!(s.xdp, [0, PROG + 1]));
    // Even a forced next allocation failure cannot prevent last detach.
    state(|s| s.failures.push_back((Event::DmaStart(OLD, 0), -12)));
    assert_eq!(set(1, 0), 0);
    assert_eq!(trace(), [Event::Xdp(0), Event::ProgPut(PROG + 1)]);
    state(|s| {
        assert_eq!(s.failures.len(), 1);
        assert_eq!((s.active, s.up, s.xdp, s.bidirectional), (2, 2, [0, 0], true));
    });
    assert_eq!(set(1, PROG + 2), 0);
    assert_eq!(trace(), [Event::Xdp(PROG + 2)]);
}

#[test]
fn wed_domain_is_published_before_retained_reap_even_on_inverse_request() {
    scenario();
    assert_eq!(open(0), 0);
    assert_eq!(open(1), 0);
    state(|s| s.qbusy = true);
    trace();
    unsafe { control::mtk_eth_set_dma_device(ptr(ETH), ptr(WED)) };
    state(|s| {
        assert_eq!(
            (s.domain, s.retired, s.active, s.up, s.retained),
            (WED, Some(OLD), 0, 0, true)
        )
    });
    let t = trace();
    ordered(
        &t,
        &[
            Event::Lock(true),
            Event::Close(0),
            Event::Close(1),
            Event::Retain(true),
            Event::Domain(WED),
            Event::DmaStop(QDMA),
            Event::DmaStop(PDMA),
            Event::Lock(false),
        ],
    );
    assert_eq!(count(&t, Event::Free(OLD)), 0);
    unsafe { control::mtk_eth_set_dma_device(ptr(ETH), ptr(OLD)) };
    state(|s| assert_eq!((s.domain, s.retired), (OLD, Some(OLD))));
    state(|s| s.qbusy = false);
    assert_eq!(open(0), 0);
    let t = trace();
    ordered(
        &t,
        &[
            Event::Domain(OLD),
            Event::Free(OLD),
            Event::Commit(Some(OLD)),
            Event::DmaStart(OLD, 0),
        ],
    );
    assert_eq!(count(&t, Event::Free(OLD)), 1);
}

#[test]
fn wed_success_then_second_mac_restart_failure_keeps_first_and_correct_domain() {
    scenario();
    assert_eq!(open(0), 0);
    assert_eq!(open(1), 0);
    state(|s| s.failures.push_back((Event::Connect(1), -19)));
    trace();
    unsafe { control::mtk_eth_set_dma_device(ptr(ETH), ptr(WED)) };
    state(|s| assert_eq!((s.domain, s.retired, s.active, s.up), (WED, None, 1, 1)));
    close(0);
    let t = trace();
    ordered(
        &t,
        &[
            Event::Free(OLD),
            Event::Domain(WED),
            Event::DmaStart(WED, 0),
            Event::Active(1),
            Event::Connect(1),
            Event::Failed(1),
            Event::Free(WED),
        ],
    );
    assert_eq!(count(&t, Event::Free(OLD)), 1);
    assert_eq!(count(&t, Event::Free(WED)), 1);
}

#[test]
fn reset_pause_and_resume_clear_failed_ports_without_duplicate_teardown() {
    for reset_succeeded in [false, true] {
        scenario();
        assert_eq!(open(0), 0);
        assert_eq!(open(1), 0);
        trace();
        let e = unsafe { board::Engine::borrow(ptr(ETH)) };
        let mask = control::pause(&e);
        assert_eq!(mask, 3);
        state(|s| {
            assert_eq!((s.active, s.up, s.allocated), (0, 3, false));
            if reset_succeeded {
                s.failures.push_back((Event::Connect(1), -19));
            }
        });
        control::resume(&e, mask, !reset_succeeded);
        let t = trace();
        assert_eq!(count(&t, Event::Free(OLD)), 1);
        if reset_succeeded {
            state(|s| assert_eq!((s.active, s.up, s.allocated), (1, 1, true)));
            ordered(
                &t,
                &[
                    Event::Free(OLD),
                    Event::DmaStart(OLD, 0),
                    Event::Active(1),
                    Event::Connect(1),
                    Event::Failed(1),
                    Event::Close(1),
                ],
            );
        } else {
            state(|s| assert_eq!((s.active, s.up, s.allocated), (0, 0, false)));
            assert_eq!(count(&t, Event::DmaStart(OLD, 0)), 0);
            ordered(
                &t,
                &[
                    Event::Free(OLD),
                    Event::Failed(0),
                    Event::Close(0),
                    Event::Failed(1),
                    Event::Close(1),
                ],
            );
        }
    }
}
