// SPDX-License-Identifier: GPL-2.0-only
//! Callback-boundary regression: the phylink API must run outside the MAC lock,
//! while EEE register/cache operations must run inside one critical section.

use crate::Ptr;
use crate::stats::{mtk_get_eee, mtk_set_eee};
use std::cell::RefCell;

#[derive(Default)]
struct Fixture {
    events: Vec<&'static str>,
    locked: bool,
    rc: i32,
    timer: u32,
}

thread_local! {
    static F: RefCell<Fixture> = RefCell::new(Fixture::default());
}

fn record(event: &'static str, locked: bool) {
    F.with_borrow_mut(|f| {
        assert_eq!(f.locked, locked);
        f.events.push(event);
    });
}

#[unsafe(no_mangle)]
extern "C" fn fe_os_stats_mac(dev: Ptr) -> Ptr {
    dev
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_stats_phy(mac: Ptr) -> Ptr {
    mac
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_stats_hw(mac: Ptr) -> Ptr {
    mac
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_stats_eee_get_timer(_: Ptr) -> u32 {
    F.with_borrow(|f| f.timer)
}
#[unsafe(no_mangle)]
extern "C" fn phylink_ethtool_set_eee(_: Ptr, _: Ptr) -> i32 {
    record("set phy", false);
    F.with_borrow(|f| f.rc)
}
#[unsafe(no_mangle)]
extern "C" fn phylink_ethtool_get_eee(_: Ptr, _: Ptr) -> i32 {
    record("get phy", false);
    F.with_borrow(|f| f.rc)
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_link_page_lock(_: Ptr) {
    record("lock", false);
    F.with_borrow_mut(|f| f.locked = true);
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_link_page_unlock(_: Ptr) {
    record("unlock", true);
    F.with_borrow_mut(|f| f.locked = false);
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_stats_eee_cache(_: Ptr, _: Ptr, threshold: u32) {
    record("cache", true);
    assert_eq!(threshold, 2);
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_stats_eee_reg(_: Ptr) -> u32 {
    0x104
}
#[unsafe(no_mangle)]
extern "C" fn mtk_w32(_: Ptr, value: u32, reg: u32) {
    record("EEECR write", true);
    assert_eq!((value, reg), (0x11240200, 0x104));
}
#[unsafe(no_mangle)]
extern "C" fn mtk_r32(_: Ptr, reg: u32) -> u32 {
    record("EEECR read", true);
    assert_eq!(reg, 0x104);
    0x11240200
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_stats_eee_active(_: Ptr) -> bool {
    true
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_stats_eee_enabled(_: Ptr) -> bool {
    record("get cache", true);
    true
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_stats_eee_mcr(_: Ptr, active: bool) {
    record("MCR update", true);
    assert!(active);
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_stats_eee_report(_: Ptr, enabled: bool, timer: u32) {
    record("report", true);
    assert_eq!((enabled, timer), (true, 2000));
}

fn expect_events(expected: &[&str]) {
    F.with_borrow_mut(|f| {
        assert!(!f.locked);
        assert_eq!(&f.events, expected);
        f.events.clear();
    });
}

#[test]
fn phylink_outside_and_eee_registers_inside_mac_lock() {
    // Fixture ABI never dereferences either value; the state lives in F.
    let p = core::ptr::null_mut();
    F.with_borrow_mut(|f| f.timer = 1_001);
    unsafe {
        assert_eq!(mtk_set_eee(p, p), 0);
        expect_events(&[
            "set phy",
            "lock",
            "cache",
            "EEECR write",
            "MCR update",
            "unlock",
        ]);
        assert_eq!(mtk_get_eee(p, p), 0);
        expect_events(&[
            "get phy",
            "lock",
            "EEECR read",
            "get cache",
            "report",
            "unlock",
        ]);
        F.with_borrow_mut(|f| f.rc = -5);
        assert_eq!(mtk_set_eee(p, p), -5);
        expect_events(&["set phy"]);
        assert_eq!(mtk_get_eee(p, p), -5);
        expect_events(&["get phy"]);
        F.with_borrow_mut(|f| f.timer = u32::MAX);
        assert_eq!(mtk_set_eee(p, p), -22);
        expect_events(&[]);
    }
}
