// SPDX-License-Identifier: GPL-2.0-only
//! MAC administration and serial PHY management.

use crate::Ptr;

unsafe extern "C" {
    fn mtk_r32(eth: Ptr, reg: u32) -> u32;
    fn mtk_w32(eth: Ptr, val: u32, reg: u32);
    fn mtk_m32(eth: Ptr, mask: u32, set: u32, reg: u32) -> u32;
    fn fe_os_link_mdio_deadline() -> u64;
    fn fe_os_link_mdio_expired(deadline: u64) -> bool;
    fn fe_os_link_resched();
    fn fe_os_link_mdio_timeout(eth: Ptr) -> i32;
    fn fe_os_link_mdio_eth(bus: Ptr) -> Ptr;
    fn fe_os_link_mdio_node(eth: Ptr) -> Ptr;
    fn fe_os_link_mdio_alloc(eth: Ptr, node: Ptr) -> Ptr;
    fn fe_os_link_mdio_take_bus(eth: Ptr) -> Ptr;
    fn fe_os_link_mdio_lock(eth: Ptr);
    fn fe_os_link_mdio_unlock(eth: Ptr);
    fn fe_os_link_mdio_frequency(node: Ptr) -> u32;
    fn fe_os_link_mdio_bad_frequency(eth: Ptr) -> i32;
    fn fe_os_link_mdio_divider(eth: Ptr) -> u32;
    fn fe_os_link_mdio_set_divider(eth: Ptr, divider: u32);
    fn fe_os_link_is_v3(eth: Ptr) -> bool;
    fn fe_os_link_node_put(node: Ptr);
    fn fe_os_link_mdio_register(bus: Ptr, node: Ptr) -> i32;
    fn fe_os_link_mdio_debug(eth: Ptr, rate: u32);
    fn fe_os_link_node_available(node: Ptr) -> bool;
    fn mdiobus_unregister(bus: Ptr);
}

const IAC: u32 = 0x10004;
const ACCESS: u32 = 1 << 31;
const MDC_MAX_FREQ: u32 = 25_000_000;
const MDC_MAX_DIVIDER: u32 = 63;

#[derive(Clone, Copy)]
enum Transfer {
    Read,
    Write(u16),
}

fn mdio_command(c22: bool, address: i32, register: i32, command: u8, data: u16) -> u32 {
    ACCESS
        | (((register as u32) & 31) << 25)
        | (((address as u32) & 31) << 20)
        | (u32::from(command) << 18)
        | (u32::from(c22) << 16)
        | u32::from(data)
}

// Safety: eth is live and the kernel MDIO bus lock serializes the whole
// transaction. Waiting is permitted because the caller is sleepable.
unsafe fn wait_mdio(eth: Ptr) -> Result<(), i32> {
    // SAFETY: enforced by the caller above.
    unsafe {
        let deadline = fe_os_link_mdio_deadline();
        loop {
            if mtk_r32(eth, IAC) & ACCESS == 0 {
                return Ok(());
            }
            if fe_os_link_mdio_expired(deadline) {
                return Err(fe_os_link_mdio_timeout(eth));
            }
            fe_os_link_resched();
        }
    }
}

unsafe fn transfer(bus: Ptr, address: i32, devad: Option<i32>, register: i32, op: Transfer) -> i32 {
    // SAFETY: called only by Linux MDIO callbacks on an initialized bus
    // while holding its mutex. Clause 45 therefore cannot interleave phases.
    unsafe {
        let eth = fe_os_link_mdio_eth(bus);
        if let Err(rc) = wait_mdio(eth) {
            return rc;
        }
        let c22 = devad.is_none();
        if let Some(devad) = devad {
            mtk_w32(
                eth,
                mdio_command(false, address, devad, 0, register as u16),
                IAC,
            );
            if let Err(rc) = wait_mdio(eth) {
                return rc;
            }
        }
        let (cmd, value) = match op {
            Transfer::Write(value) => (1, value),
            Transfer::Read => (if c22 { 2 } else { 3 }, 0),
        };
        mtk_w32(
            eth,
            mdio_command(c22, address, devad.unwrap_or(register), cmd, value),
            IAC,
        );
        match (wait_mdio(eth), op) {
            (Err(rc), _) => rc,
            (Ok(()), Transfer::Write(_)) => 0,
            (Ok(()), Transfer::Read) => (mtk_r32(eth, IAC) & 0xffff) as i32,
        }
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fe_link_mdio_c22_read(bus: Ptr, addr: i32, reg: i32) -> i32 {
    // SAFETY: MDIO core callback with a live bus under its lock.
    unsafe { transfer(bus, addr, None, reg, Transfer::Read) }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fe_link_mdio_c22_write(
    bus: Ptr,
    addr: i32,
    reg: i32,
    value: u16,
) -> i32 {
    // SAFETY: MDIO core callback with a live bus under its lock.
    unsafe { transfer(bus, addr, None, reg, Transfer::Write(value)) }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fe_link_mdio_c45_read(
    bus: Ptr,
    addr: i32,
    devad: i32,
    reg: i32,
) -> i32 {
    // SAFETY: MDIO core callback with a live bus under its lock.
    unsafe { transfer(bus, addr, Some(devad), reg, Transfer::Read) }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fe_link_mdio_c45_write(
    bus: Ptr,
    addr: i32,
    devad: i32,
    reg: i32,
    value: u16,
) -> i32 {
    // SAFETY: MDIO core callback with a live bus under its lock.
    unsafe { transfer(bus, addr, Some(devad), reg, Transfer::Write(value)) }
}

pub(super) fn mdc_divider(freq: u32) -> Option<u32> {
    if !(MDC_MAX_FREQ / MDC_MAX_DIVIDER..=MDC_MAX_FREQ).contains(&freq) {
        return None;
    }
    Some(MDC_MAX_FREQ.div_ceil(freq).min(MDC_MAX_DIVIDER))
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_mdio_config(eth: Ptr) {
    // SAFETY: initialization/reset owns the live eth and mapped registers.
    unsafe {
        let mut val = fe_os_link_mdio_divider(eth) << 24;
        if fe_os_link_is_v3(eth) {
            mtk_m32(eth, 0, 1 << 4, 0x10010);
        } else {
            val |= 1 << 20;
        }
        mtk_m32(eth, 0x3f << 24, val, 0x10000);
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_mdio_init(eth: Ptr) -> i32 {
    // SAFETY: probe owns live eth and device. Keep the OF node reference
    // until registration concludes, including on every failed step.
    unsafe {
        let node = fe_os_link_mdio_node(eth);
        if node.is_null() {
            return -19;
        }
        let rc = if !fe_os_link_node_available(node) {
            -19
        } else {
            let bus = fe_os_link_mdio_alloc(eth, node);
            if bus.is_null() {
                -12
            } else if let Some(divider) = mdc_divider(fe_os_link_mdio_frequency(node)) {
                fe_os_link_mdio_set_divider(eth, divider);
                mtk_mdio_config(eth);
                fe_os_link_mdio_debug(eth, MDC_MAX_FREQ / divider);
                fe_os_link_mdio_register(bus, node)
            } else {
                fe_os_link_mdio_bad_frequency(eth)
            }
        };
        fe_os_link_node_put(node);
        rc
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_mdio_cleanup(eth: Ptr) {
    // SAFETY: called after successful probe-time MDIO registration, or by
    // the no-bus path, with no concurrent teardown of eth.
    unsafe {
        let bus = fe_os_link_mdio_take_bus(eth);
        if !bus.is_null() {
            mdiobus_unregister(bus);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn divider_window_includes_stock_lower_rounding_boundary() {
        let lower = MDC_MAX_FREQ / 63;
        assert_eq!(mdc_divider(lower - 1), None);
        assert_eq!(mdc_divider(lower), Some(63));
        assert_eq!(mdc_divider(2_500_000), Some(10));
        assert_eq!(mdc_divider(MDC_MAX_FREQ), Some(1));
        assert_eq!(mdc_divider(MDC_MAX_FREQ + 1), None);
    }
    #[unsafe(export_name = "fe_os_link_mdio_lock")]
    extern "C" fn fixture_lock(_eth: Ptr) {}

    #[unsafe(export_name = "fe_os_link_mdio_unlock")]
    extern "C" fn fixture_unlock(_eth: Ptr) {}

    #[test]
    fn reset_closure_preserves_error() {
        // SAFETY: test-only externs above do not access the controller.
        assert_eq!(
            unsafe { with_mdio_quiet(core::ptr::null_mut(), || Err::<(), _>(-5)) },
            Err(-5)
        );
    }

    #[test]
    fn dsa_notifier_cannot_program_past_last_qdma_queue() {
        assert_eq!(slave_scheduler(12, 100, 1000), Some((15, 100)));
        for index in 13..32 {
            assert_eq!(slave_scheduler(index, 100, 1000), None);
        }
        assert_eq!(slave_scheduler(1, 1000, 1000), Some((4, 0)));
        assert_eq!(slave_scheduler(0, u32::MAX, 1000), None);
    }

    #[test]
    fn clause45_address_and_data_are_distinct_phases() {
        assert_eq!(mdio_command(false, 1, 7, 0, 0x1234), 0x8e10_1234);
        assert_eq!(mdio_command(false, 1, 7, 3, 0), 0x8e1c_0000);
        assert_eq!(mdio_command(true, 1, 7, 2, 0), 0x8e19_0000);
    }
}

unsafe extern "C" {
    fn eth_mac_addr(dev: Ptr, addr: Ptr) -> i32;
    fn fe_os_link_mac(dev: Ptr) -> Ptr;
    fn fe_os_link_hw(mac: Ptr) -> Ptr;
    fn fe_os_link_resetting(eth: Ptr) -> bool;
    fn fe_os_link_page_lock(eth: Ptr);
    fn fe_os_link_page_unlock(eth: Ptr);
    fn fe_os_link_dev_addr(dev: Ptr) -> *const [u8; 6];
    fn fe_os_link_mac_addr_reg(mac: Ptr, high: bool) -> u32;
    fn fe_os_link_mcr_reg(mac: Ptr) -> i32;
    fn fe_os_link_phylink(mac: Ptr) -> Ptr;
    fn phylink_mii_ioctl(phylink: Ptr, ifr: Ptr, cmd: i32) -> i32;
    fn fe_os_link_dt_address(eth: Ptr, index: i32) -> i32;
    fn fe_os_link_random_address(eth: Ptr, index: i32);
    fn fe_os_link_is_mtk_dsa(dev: Ptr) -> bool;
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_set_mac_address(dev: Ptr, addr: Ptr) -> i32 {
    // SAFETY: Linux passes a live registered netdev and sockaddr, with RTNL
    // serializing address changes. page_lock serializes register writes.
    unsafe {
        let mac = fe_os_link_mac(dev);
        let hw = fe_os_link_hw(mac);
        // The FE reset worker may release RTNL while coordinating WED.
        // Reject before eth_mac_addr mutates dev_addr, or a failed ioctl
        // leaves software advertising an address that hardware never saw.
        if fe_os_link_resetting(hw) {
            return -16;
        }
        let rc = eth_mac_addr(dev, addr);
        if rc != 0 {
            return rc;
        }
        let [a, b, c, d, e, f] = fe_os_link_dev_addr(dev).read();
        fe_os_link_page_lock(hw);
        mtk_w32(
            hw,
            u16::from_be_bytes([a, b]).into(),
            fe_os_link_mac_addr_reg(mac, true),
        );
        mtk_w32(
            hw,
            u32::from_be_bytes([c, d, e, f]),
            fe_os_link_mac_addr_reg(mac, false),
        );
        fe_os_link_page_unlock(hw);
        0
    }
}

fn mcr_rx_length(val: u32) -> u32 {
    match val {
        ..=1518 => 0,
        ..=1536 => 1,
        ..=1552 => 2,
        _ => 3,
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_set_mcr_max_rx(mac: Ptr, val: u32) {
    // SAFETY: caller holds controller lifetime and serializes MAC changes.
    unsafe {
        let reg = fe_os_link_mcr_reg(mac);
        if reg < 0 {
            return;
        }
        let hw = fe_os_link_hw(mac);
        update_mcr(hw, reg as u32, 3 << 24, mcr_rx_length(val) << 24);
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_do_ioctl(dev: Ptr, ifr: Ptr, cmd: i32) -> i32 {
    match cmd {
        // SAFETY: Linux supplies a live netdev and ifreq under RTNL.
        0x8947..=0x8949 => unsafe {
            phylink_mii_ioctl(fe_os_link_phylink(fe_os_link_mac(dev)), ifr, cmd)
        },
        _ => -95,
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_mac_assign_address(
    eth: Ptr,
    index: i32,
    defer_only: bool,
) -> i32 {
    // SAFETY: probe has exclusive ownership and passes only initialized MAC
    // indices. of_get_ethdev_address may install the address even on the first pass.
    unsafe {
        let status = fe_os_link_dt_address(eth, index);
        if status == -517 {
            return status;
        }
        if status != 0 && !defer_only {
            fe_os_link_random_address(eth, index);
        }
        0
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_uses_dsa(dev: Ptr) -> bool {
    // SAFETY: RTNL serializes DSA attachment while caller holds a live netdev.
    unsafe { fe_os_link_is_mtk_dsa(dev) }
}

const MAC_PORTS: u32 = 3;

unsafe extern "C" {
    fn fe_os_link_sgmii_node(eth: Ptr, index: u32) -> Ptr;
    fn fe_os_link_sgmii_regmap(node: Ptr) -> Ptr;
    fn fe_os_link_sgmii_swap(node: Ptr) -> bool;
    fn fe_os_link_ptr_error(p: Ptr) -> i32;
    fn fe_os_link_sgmii_create(eth: Ptr, index: u32, map: Ptr, swap: bool) -> i32;
    fn fe_os_link_sgmii_release(eth: Ptr, index: u32);
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_sgmii_init(eth: Ptr) -> i32 {
    // SAFETY: probe owns the live controller and initializes each bounded
    // slot only once; the syscon regmap outlives the OF reference.
    unsafe {
        for index in 0..MAC_PORTS {
            let node = fe_os_link_sgmii_node(eth, index);
            if node.is_null() {
                break;
            }
            let map = fe_os_link_sgmii_regmap(node);
            let swap = fe_os_link_sgmii_swap(node);
            fe_os_link_node_put(node);
            let err = fe_os_link_ptr_error(map);
            if err != 0 {
                mtk_sgmii_destroy(eth);
                return err;
            }
            let err = fe_os_link_sgmii_create(eth, index, map, swap);
            if err != 0 {
                mtk_sgmii_destroy(eth);
                return err;
            }
        }
        0
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_sgmii_destroy(eth: Ptr) {
    // SAFETY: sole probe/remove owner, no live phylink consumer will
    // dereference the PCS objects after the caller's teardown point.
    unsafe {
        for index in 0..MAC_PORTS {
            fe_os_link_sgmii_release(eth, index);
        }
    }
}

unsafe extern "C" {
    fn fe_os_link_qtx_profile(eth: Ptr) -> u32;
    fn fe_os_link_qtx_register(eth: Ptr, index: u32) -> u32;
    fn fe_os_link_dsa_speed(
        n: Ptr,
        event: core::ffi::c_ulong,
        ptr: Ptr,
        hw: *mut Ptr,
        index: *mut u32,
        speed: *mut u32,
        mac_speed: *mut u32,
    ) -> i32;
}

fn scheduler_word(profile: u32, speed: i32) -> Option<u32> {
    if profile & 1 == 0 {
        return None;
    }
    let mt7621 = profile & 2 != 0;
    let v1 = profile & 4 != 0;
    let v3 = profile & 8 != 0;
    let mut word = (3 << 28) | (1 << 27) | (4 << 16) | (1 << if v3 { 19 } else { 20 });
    if v1 {
        word |= 1 << 30;
    }
    let step = match speed {
        10 => 0,
        100 => 1,
        1000 => 2,
        _ => return Some(word),
    };
    let weight = if step == 2 { 10 } else { 1 };
    word |= if mt7621 {
        (1 << 11) | (weight << 12) | ((if step == 2 { 105 } else { 103 }) << 4) | (2 + step)
    } else if v3 {
        (1 << 26) | (weight << 10) | (1 << 3) | (4 + step)
    } else {
        (1 << 11) | (weight << 12) | (1 << 4) | (4 + step)
    };
    Some(word)
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_set_queue_speed(eth: Ptr, index: u32, speed: i32) {
    // SAFETY: link callbacks and netdev notifier hold a live initialized
    // controller, with queue reconfiguration serialized by the stack.
    unsafe {
        if let Some(word) = scheduler_word(fe_os_link_qtx_profile(eth), speed) {
            mtk_w32(eth, word, fe_os_link_qtx_register(eth, index));
        }
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_device_event(
    n: Ptr,
    event: core::ffi::c_ulong,
    ptr: Ptr,
) -> i32 {
    let (mut hw, mut index, mut speed, mut mac_speed) = (core::ptr::null_mut(), 0, 0, 0);
    // SAFETY: both opaque inputs originate in the netdev notifier and are
    // live under RTNL. Helper outputs stay valid until this callback returns.
    unsafe {
        if fe_os_link_dsa_speed(
            n,
            event,
            ptr,
            &mut hw,
            &mut index,
            &mut speed,
            &mut mac_speed,
        ) != 0
        {
            if let Some((queue, speed)) = slave_scheduler(index, speed, mac_speed) {
                mtk_set_queue_speed(hw, queue, speed);
            }
        }
    }
    0
}

fn slave_scheduler(index: u32, speed: u32, mac_speed: u32) -> Option<(u32, i32)> {
    // The first three QDMA queues belong to the MACs.
    if speed == 0 || speed == u32::MAX || index >= 16 - 3 {
        return None;
    }
    let limit = if mac_speed > 0 && mac_speed <= speed {
        0
    } else {
        speed
    };
    Some((index + 3, limit as i32))
}

unsafe extern "C" {
    fn fe_os_link_mac_id(eth: Ptr, node: Ptr) -> i32;
    fn fe_os_link_alloc_mac(eth: Ptr, node: Ptr, id: u32) -> Ptr;
    fn fe_os_link_acquire_pcs(mac: Ptr, which: u32) -> i32;
    fn fe_os_link_acquire_pextp(mac: Ptr) -> i32;
    fn fe_os_link_acquire_stats(mac: Ptr) -> i32;
    fn fe_os_link_create_phylink(dev: Ptr, interfaces: u32) -> i32;
    fn fe_os_link_interface_caps(mac: Ptr) -> u32;
    fn fe_os_link_is_ddr2(mac: Ptr) -> bool;
    fn fe_os_link_publish_mac(dev: Ptr) -> i32;
    fn fe_os_link_drop_mac(dev: Ptr);
}

struct UnpublishedMac(Ptr);

impl Drop for UnpublishedMac {
    fn drop(&mut self) {
        // SAFETY: this type is constructed only for a newly allocated,
        // unpublished netdev, and forgotten after successful publication.
        unsafe { fe_os_link_drop_mac(self.0) };
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_add_mac(eth: Ptr, node: Ptr) -> i32 {
    // SAFETY: controller probe owns eth exclusively and holds node alive.
    // The Rust guard owns the netdev until all fallible operations finish.
    let result = unsafe {
        (|| {
            let id = error_status(fe_os_link_mac_id(eth, node))?;
            let dev = fe_os_link_alloc_mac(eth, node, id as u32);
            if dev.is_null() {
                return Err(-12);
            }
            let candidate = UnpublishedMac(dev);
            let mac = fe_os_link_mac(dev);
            for index in 0..2 {
                error_status(fe_os_link_acquire_pcs(mac, index))?;
            }
            error_status(fe_os_link_acquire_pextp(mac))?;
            error_status(fe_os_link_acquire_stats(mac))?;
            let caps = fe_os_link_interface_caps(mac);
            let ddr2 = caps & 0x18 == 0x18 && fe_os_link_is_ddr2(mac);
            let interfaces = interface_mask(caps, id, ddr2, fe_os_link_is_v3(eth));
            error_status(fe_os_link_create_phylink(dev, interfaces))?;
            error_status(fe_os_link_publish_mac(dev))?;
            core::mem::forget(candidate);
            Ok(())
        })()
    };
    result.err().unwrap_or(0)
}

fn error_status(code: i32) -> Result<i32, i32> {
    if code < 0 { Err(code) } else { Ok(code) }
}

unsafe extern "C" {
    fn fe_os_link_from_config(config: Ptr) -> Ptr;
    fn fe_os_link_interface(state: Ptr) -> u32;
    fn fe_os_link_current(mac: Ptr) -> u32;
    fn fe_os_link_set_current(mac: Ptr, interface: u32);
    fn fe_os_link_mode(interface: u32) -> u32;
    fn fe_os_link_mac_caps(mac: Ptr) -> u32;
    fn fe_os_link_mac_id_value(mac: Ptr) -> u32;
    fn fe_os_link_pcs(mac: Ptr, kind: u32) -> Ptr;
    fn fe_os_link_phy_reset(mac: Ptr);
    fn fe_os_link_phy_mode(mac: Ptr, interface: u32);
    fn fe_os_link_sgmii_connect(mac: Ptr, connect: bool);
    fn fe_os_link_mac_register(mac: Ptr, reg: u32) -> u32;
    fn fe_os_link_set_speed(mac: Ptr, speed: i32);
    fn fe_os_link_eee_prepare(mac: Ptr, phy: Ptr, mode: u32) -> bool;
    fn fe_os_link_eee_word(mac: Ptr) -> u32;
    fn fe_os_link_settle();
    fn fe_os_link_ge_mode(mac: Ptr, mode: u32);
    fn fe_os_link_trgmii_clock(mac: Ptr, mt7621: bool, trgmii: bool);
    fn fe_os_link_trgmii_pad(mac: Ptr);
    fn fe_os_link_bridge(mac: Ptr);
    fn fe_os_link_mac_idle(mac: Ptr) -> bool;
    fn fe_os_link_inband(mode: u32) -> bool;
    fn fe_os_link_schedule_reset(mac: Ptr);
    fn fe_os_link_bad_mode(mac: Ptr, interface: u32, reason: i32);
    fn fe_os_link_xgdm_select() -> u32;
    fn mtk_gmac_rgmii_path_setup(eth: Ptr, id: i32) -> i32;
    fn mtk_gmac_sgmii_path_setup(eth: Ptr, id: i32) -> i32;
    fn mtk_gmac_gephy_path_setup(eth: Ptr, id: i32) -> i32;
    fn mtk_gmac_usxgmii_path_setup(eth: Ptr, id: i32) -> i32;
    fn mtk_gmac_2p5gphy_path_setup(eth: Ptr, id: i32) -> i32;
}

const XGMII: u32 = 1 << 8;
const INTERNAL: u32 = 1;
const MII: u32 = 2;
const GMII: u32 = 3;
const TRGMII: u32 = 4;
const RGMII: u32 = 5;
const SGMII: u32 = 6;
const USXGMII: u32 = 7;

const MAC_ENABLE: u32 = 0x6001;
const GMAC_CONTROL: u32 = 0;
const XGMAC_STATUS: u32 = 1;
const XGMAC_CONTROL: u32 = 2;
const XGMAC_RESET: u32 = 3;
const XGMAC_COUNTER: u32 = 4;
const GMAC_EEE: u32 = 5;
const GMAC_EGRESS: u32 = 6;
const XGMAC_LINK_MASK: u32 = 7;

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fe_link_select_pcs(config: Ptr, interface: u32) -> Ptr {
    // SAFETY: phylink owns its live config and serializes PCS selection.
    unsafe {
        let mac = fe_os_link_from_config(config);
        let mode = fe_os_link_mode(interface) & 255;
        if fe_os_link_is_v3(fe_os_link_hw(mac)) {
            if mode == SGMII {
                return fe_os_link_pcs(mac, 1);
            }
            if mode == USXGMII {
                return fe_os_link_pcs(mac, 2);
            }
        } else if mode == SGMII {
            return fe_os_link_pcs(mac, 0);
        }
        core::ptr::null_mut()
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fe_link_mac_config(config: Ptr, mode: u32, state: Ptr) {
    // SAFETY: live phylink configuration, serialized MAC reconfiguration,
    // initialized syscon and clocks. Linux owns config and state layouts.
    unsafe {
        let mac = fe_os_link_from_config(config);
        let hw = fe_os_link_hw(mac);
        let interface = fe_os_link_interface(state);
        let flags = fe_os_link_mode(interface);
        let selection = flags & 255;
        let old = fe_os_link_current(mac);
        let id = fe_os_link_mac_id_value(mac) as i32;
        let caps = fe_os_link_mac_caps(mac);
        if caps & 1 == 0 && old != interface {
            let rc = match selection {
                TRGMII | RGMII | MII if caps & 2 != 0 => mtk_gmac_rgmii_path_setup(hw, id),
                GMII if caps & 4 != 0 => mtk_gmac_gephy_path_setup(hw, id),
                SGMII => mtk_gmac_sgmii_path_setup(hw, id),
                USXGMII if caps & 8 != 0 => mtk_gmac_usxgmii_path_setup(hw, id),
                INTERNAL if id == 1 && caps & 16 != 0 => mtk_gmac_2p5gphy_path_setup(hw, id),
                TRGMII | RGMII | MII | GMII | USXGMII | INTERNAL => 0,
                _ => {
                    fe_os_link_bad_mode(mac, interface, 0);
                    return;
                }
            };
            if rc != 0 {
                fe_os_link_bad_mode(mac, interface, rc);
                return;
            }
            if id == 0 && selection != SGMII && caps & 32 != 0 {
                let mt7621 = caps & 64 != 0;
                fe_os_link_trgmii_clock(mac, mt7621, selection == TRGMII);
                if !mt7621 {
                    fe_os_link_trgmii_pad(mac);
                }
            }
            fe_os_link_ge_mode(mac, u32::from(matches!(selection, MII | GMII)));
        }
        if selection == SGMII {
            fe_os_link_sgmii_connect(mac, false);
        } else if selection != USXGMII && fe_os_link_inband(mode) {
            fe_os_link_bad_mode(mac, interface, 1);
            return;
        }
        if fe_os_link_is_v3(hw) {
            let egress = fe_os_link_mac_register(mac, GMAC_EGRESS);
            if flags & XGMII != 0 {
                mtk_w32(hw, fe_os_link_xgdm_select(), egress);
                fe_os_link_page_lock(hw);
                mtk_w32(hw, 1 << 15, fe_os_link_mac_register(mac, GMAC_CONTROL));
                fe_os_link_page_unlock(hw);
                if id == 0 {
                    fe_os_link_bridge(mac);
                }
            } else {
                mtk_w32(hw, 0, egress);
                let old = fe_os_link_mode(old);
                if (old & XGMII != 0 || old & 255 == 0)
                    && !fe_os_link_mac_idle(mac)
                    && !fe_os_link_resetting(hw)
                {
                    fe_os_link_schedule_reset(mac);
                }
            }
        }
        fe_os_link_set_current(mac, interface);
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fe_link_mac_prepare(
    config: Ptr,
    _mode: u32,
    interface: u32,
) -> i32 {
    // SAFETY: phylink serializes live MAC reconfiguration.
    unsafe {
        let mac = fe_os_link_from_config(config);
        if fe_os_link_current(mac) != interface {
            fe_os_link_phy_reset(mac);
        }
    }
    0
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fe_link_mac_finish(config: Ptr, _mode: u32, interface: u32) -> i32 {
    // SAFETY: phylink serializes live MAC reconfiguration.
    unsafe {
        let mac = fe_os_link_from_config(config);
        let hw = fe_os_link_hw(mac);
        fe_os_link_phy_mode(mac, interface);
        if fe_os_link_mode(interface) & 255 == SGMII {
            fe_os_link_sgmii_connect(mac, true);
        }
        let reg = fe_os_link_mac_register(mac, GMAC_CONTROL);
        update_mcr(hw, reg, 0, 0x59300);
    }
    0
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fe_link_mac_down(config: Ptr, _mode: u32, interface: u32) {
    // SAFETY: phylink serializes live MAC reconfiguration.
    unsafe {
        let mac = fe_os_link_from_config(config);
        let hw = fe_os_link_hw(mac);
        let v3 = fe_os_link_is_v3(hw);
        if fe_os_link_mode(interface) & XGMII == 0 {
            update_mcr(
                hw,
                fe_os_link_mac_register(mac, GMAC_CONTROL),
                MAC_ENABLE,
                0,
            );
            if v3 {
                mtk_m32(
                    hw,
                    fe_os_link_mac_register(mac, XGMAC_LINK_MASK),
                    0,
                    fe_os_link_mac_register(mac, XGMAC_STATUS),
                );
            }
        } else if v3 && fe_os_link_mac_id_value(mac) != 0 {
            mtk_m32(hw, 15, 15, fe_os_link_mac_register(mac, XGMAC_CONTROL));
        }
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fe_link_mac_up(
    config: Ptr,
    phy: Ptr,
    mode: u32,
    interface: u32,
    speed: i32,
    duplex: i32,
    tx_pause: bool,
    rx_pause: bool,
) {
    // SAFETY: phylink owns its serialized controller and optional PHY.
    unsafe {
        let mac = fe_os_link_from_config(config);
        let hw = fe_os_link_hw(mac);
        if fe_os_link_is_v3(hw) && fe_os_link_mode(interface) & XGMII != 0 {
            let id = fe_os_link_mac_id_value(mac);
            if id != 0 {
                mtk_m32(hw, 1, 0, fe_os_link_mac_register(mac, XGMAC_RESET));
                fe_os_link_settle();
                mtk_m32(hw, 1, 1, fe_os_link_mac_register(mac, XGMAC_COUNTER));
                let mask = fe_os_link_mac_register(mac, XGMAC_LINK_MASK);
                let force = id == 2 || fe_os_link_mode(fe_os_link_current(mac)) & 255 == INTERNAL;
                mtk_m32(
                    hw,
                    mask,
                    if force { mask } else { 0 },
                    fe_os_link_mac_register(mac, XGMAC_STATUS),
                );
                let reg = fe_os_link_mac_register(mac, XGMAC_CONTROL);
                let word = (mtk_r32(hw, reg) & !(32 | 16 | 15))
                    | (u32::from(tx_pause) << 5)
                    | (u32::from(rx_pause) << 4);
                mtk_w32(hw, word, reg);
            }
        } else {
            let reg = fe_os_link_mac_register(mac, GMAC_CONTROL);
            let mut word = MAC_ENABLE;
            fe_os_link_set_speed(mac, speed);
            word |= match speed {
                2500 | 1000 => 8,
                100 => 4,
                _ => 0,
            };
            word |= (u32::from(duplex == 1) << 1)
                | (u32::from(tx_pause) << 4)
                | (u32::from(rx_pause) << 5);
            let prepared = fe_os_link_eee_prepare(mac, phy, mode);
            fe_os_link_page_lock(hw);
            let eee = if prepared {
                fe_os_link_eee_word(mac)
            } else {
                0
            };
            if eee != 0 {
                word |= 0xc0;
                mtk_w32(hw, eee, fe_os_link_mac_register(mac, GMAC_EEE));
            }
            mtk_m32(hw, 0xfe, word, reg);
            fe_os_link_page_unlock(hw);
        }
        fe_os_link_phy_mode(mac, interface);
    }
}

/// Serialize independently owned MAC_MCR fields against other contexts.
unsafe fn update_mcr(hw: Ptr, reg: u32, clear: u32, set: u32) {
    // SAFETY: hw is live and initialized; no caller already holds page_lock.
    unsafe {
        fe_os_link_page_lock(hw);
        let old = mtk_r32(hw, reg);
        let new = (old & !clear) | set;
        if old != new {
            mtk_w32(hw, new, reg);
        }
        fe_os_link_page_unlock(hw);
    }
}

fn interface_mask(caps: u32, port: i32, ddr2: bool, v3: bool) -> u32 {
    let mut mask = 0;
    // The MT7623 first MAC has no speed-specific PLL setup for these modes.
    if caps & 1 == 0 || port != 0 {
        mask |= 1 | (caps & 2);
    }
    if caps & 4 != 0 && port == 0 && !ddr2 {
        mask |= 4;
    }
    if caps & 32 != 0 {
        mask |= 8;
    }
    if caps & 64 != 0 && v3 && port == 0 {
        mask |= 16 | 64;
    } else if caps & 128 != 0 {
        mask |= 32;
    }
    if caps & 256 != 0 && port == 1 {
        mask |= 64;
    }
    mask
}

/// Execute an FE reset/configuration step while consistently excluding the
/// MDIO core, which may otherwise interleave with a Clause 45 exchange.
pub(crate) unsafe fn with_mdio_quiet<T>(eth: Ptr, reset: impl FnOnce() -> T) -> T {
    struct BusGuard(Ptr);
    impl Drop for BusGuard {
        fn drop(&mut self) {
            // SAFETY: this guard was created only after acquiring the lock.
            unsafe { fe_os_link_mdio_unlock(self.0) };
        }
    }
    // SAFETY: caller provides a live controller under lifecycle serialization;
    // no MDIO transactions/phylink callbacks may be invoked by reset.
    unsafe { fe_os_link_mdio_lock(eth) };
    let _guard = BusGuard(eth);
    reset()
}
