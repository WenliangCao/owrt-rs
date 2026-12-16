// SPDX-License-Identifier: GPL-2.0-only
//! MediaTek MAC counters, EEE configuration and hardware LRO steering.

use crate::Ptr;

unsafe extern "C" {
    fn mtk_r32(eth: Ptr, reg: u32) -> u32;
    fn mtk_w32(eth: Ptr, value: u32, reg: u32);
    fn mtk_page_pool_enabled(eth: Ptr) -> bool;

    fn fe_os_stats_mac(dev: Ptr) -> Ptr;
    fn fe_os_stats_at(eth: Ptr, index: u32) -> Ptr;
    fn fe_os_stats_hw(mac: Ptr) -> Ptr;
    fn fe_os_stats_refreshable(dev: Ptr) -> bool;
    fn fe_os_stats_trylock(mac: Ptr, bh: bool) -> bool;
    fn fe_os_stats_unlock(mac: Ptr, bh: bool);
    fn fe_os_stats_begin(mac: Ptr);
    fn fe_os_stats_end(mac: Ptr);
    fn fe_os_stats_fetch(mac: Ptr) -> u32;
    fn fe_os_stats_retry(mac: Ptr, seq: u32) -> bool;
    fn fe_os_stats_count_base(mac: Ptr) -> u32;
    fn fe_os_stats_version(eth: Ptr) -> u8;
    fn fe_os_stats_counter_add(mac: Ptr, i: u32, value: u64);
    fn fe_os_stats_counter_read(mac: Ptr, i: u32) -> u64;
    fn fe_os_stats_rtnl(dev: Ptr, out: Ptr, input: &RtnlStats);
    fn fe_os_stats_strings(out: *mut u8, i: u32);
    fn fe_os_stats_pp_strings(out: *mut u8);
    fn fe_os_stats_pp_count() -> i32;
    fn fe_os_stats_pp_pool(eth: Ptr, i: u32) -> Ptr;
    fn fe_os_stats_pp_add(pool: Ptr, buffer: *mut PoolStats);
    fn fe_os_stats_pp_write(out: *mut u64, buffer: *mut PoolStats);

    fn fe_os_stats_resetting(mac: Ptr) -> bool;
    fn fe_os_stats_phy(mac: Ptr) -> Ptr;
    fn fe_os_stats_info(eth: Ptr, info: Ptr, count: u32);
    fn fe_os_stats_msg_get(eth: Ptr) -> u32;
    fn fe_os_stats_msg_set(eth: Ptr, msg: u32);
    fn phylink_ethtool_ksettings_get(phy: Ptr, info: Ptr) -> i32;
    fn phylink_ethtool_ksettings_set(phy: Ptr, info: Ptr) -> i32;
    fn phylink_ethtool_nway_reset(phy: Ptr) -> i32;
    fn phylink_ethtool_get_pauseparam(phy: Ptr, pause: Ptr);
    fn phylink_ethtool_set_pauseparam(phy: Ptr, pause: Ptr) -> i32;
    fn phylink_ethtool_get_eee(phy: Ptr, eee: Ptr) -> i32;
    fn phylink_ethtool_set_eee(phy: Ptr, eee: Ptr) -> i32;

    fn fe_os_stats_current_features(dev: Ptr) -> u64;
    fn fe_os_stats_hw_features(dev: Ptr) -> u64;
    fn fe_os_stats_keep_lro(dev: Ptr);
    fn fe_os_stats_slot_ip(mac: Ptr, i: u32) -> u32;
    fn fe_os_stats_slot_set(mac: Ptr, i: u32, ip: u32);
    fn fe_os_stats_mac_id(mac: Ptr) -> u32;
    fn fe_os_stats_lro_ctrl(slot: u32) -> u32;
    fn fe_os_stats_lro_ip(slot: u32) -> u32;
    fn fe_os_stats_cmd(cmd: Ptr) -> u32;
    fn fe_os_stats_cmd_data(cmd: Ptr, data: u64);
    fn fe_os_stats_cmd_count(cmd: Ptr) -> u32;
    fn fe_os_stats_cmd_set_count(cmd: Ptr, count: u32);
    fn fe_os_stats_flow_type(cmd: Ptr) -> u32;
    fn fe_os_stats_location(cmd: Ptr) -> u32;
    fn fe_os_stats_destination(cmd: Ptr) -> u32;
    fn fe_os_stats_flow_output(cmd: Ptr, address: u32);

    fn fe_os_link_page_lock(eth: Ptr);
    fn fe_os_link_page_unlock(eth: Ptr);
    fn fe_os_stats_eee_reg(mac: Ptr) -> u32;
    fn fe_os_stats_eee_enabled(mac: Ptr) -> bool;
    fn fe_os_stats_eee_get_timer(eee: Ptr) -> u32;
    fn fe_os_stats_eee_report(eee: Ptr, enabled: bool, timer: u32);
    fn fe_os_stats_eee_cache(mac: Ptr, eee: Ptr, threshold: u32);
    fn fe_os_stats_eee_active(eee: Ptr) -> bool;
    fn fe_os_stats_eee_mcr(mac: Ptr, active: bool);
}

const EINVAL: i32 = -22;
const EBUSY: i32 = -16;
const EMSGSIZE: i32 = -90;
const EOPNOTSUPP: i32 = -95;
const ENOTSUPP: i32 = -524;
const FEATURES_LRO: u64 = 1 << 15;
const STATS: u32 = 19;
const STAT_NAME_WIDTH: usize = 32;
const ETH_SS_STATS: u32 = 1;
const MAC_COUNT: u32 = 3;
const RING_COUNT: u32 = 4;
const FLOW_SLOTS: u32 = 2;

#[repr(u32)]
#[derive(Clone, Copy)]
enum Counter {
    TxBytes = 0,
    TxPackets,
    TxSkip,
    TxCollisions,
    RxBytes,
    RxPackets,
    RxOverflow,
    RxFcs,
    RxShort,
    RxLong,
    RxChecksum,
    RxPause,
}

#[repr(C)]
struct RtnlStats {
    rx_packets: u64,
    tx_packets: u64,
    rx_bytes: u64,
    tx_bytes: u64,
    collisions: u64,
    rx_length_errors: u64,
    rx_over_errors: u64,
    rx_crc_errors: u64,
    rx_errors: u64,
    tx_aborted_errors: u64,
}

// Storage only; compile-time size/alignment checks live in the C ABI adapter.
#[repr(C, align(8))]
struct PoolStats([u8; 128]);

struct ReadCounter {
    counter: Counter,
    offset: u32,
    wide: bool,
}

const fn narrow(counter: Counter, offset: u32) -> ReadCounter {
    ReadCounter {
        counter,
        offset,
        wide: false,
    }
}
const fn wide(counter: Counter, offset: u32) -> ReadCounter {
    ReadCounter {
        counter,
        offset,
        wide: true,
    }
}

const SDM: &[ReadCounter] = &[
    narrow(Counter::TxPackets, 0xd00),
    narrow(Counter::TxBytes, 0xd04),
    narrow(Counter::RxPackets, 0xd08),
    narrow(Counter::RxBytes, 0xd0c),
    narrow(Counter::RxChecksum, 0xd10),
];
const GDM_RX: &[ReadCounter] = &[
    wide(Counter::RxBytes, 0),
    narrow(Counter::RxPackets, 8),
    narrow(Counter::RxOverflow, 0x10),
    narrow(Counter::RxFcs, 0x14),
    narrow(Counter::RxShort, 0x18),
    narrow(Counter::RxLong, 0x1c),
    narrow(Counter::RxChecksum, 0x20),
    narrow(Counter::RxPause, 0x24),
];
const GDM_TX_V12: &[ReadCounter] = &[
    narrow(Counter::TxSkip, 0x28),
    narrow(Counter::TxCollisions, 0x2c),
    wide(Counter::TxBytes, 0x30),
    narrow(Counter::TxPackets, 0x38),
];
const GDM_TX_V3: &[ReadCounter] = &[
    narrow(Counter::TxSkip, 0x50),
    narrow(Counter::TxCollisions, 0x54),
    wide(Counter::TxBytes, 0x40),
    narrow(Counter::TxPackets, 0x48),
];

fn collect(
    base: u32,
    plan: &[ReadCounter],
    mut read: impl FnMut(u32) -> u32,
    mut add: impl FnMut(Counter, u64),
) {
    for entry in plan {
        let reg = base.wrapping_add(entry.offset);
        // Low must be read before high. These counters are read-clear.
        let low = u64::from(read(reg));
        let high = if entry.wide {
            u64::from(read(reg.wrapping_add(4)))
        } else {
            0
        };
        add(entry.counter, low | high << 32);
    }
}

/// Caller holds stats_lock and pins MAC and FE state.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_stats_update_mac(mac: Ptr) {
    // SAFETY: caller serializes counter drains and owns live objects.
    unsafe {
        let eth = fe_os_stats_hw(mac);
        let version = fe_os_stats_version(eth);
        let read = |reg| mtk_r32(eth, reg);
        let add = |counter, value| fe_os_stats_counter_add(mac, counter as u32, value);
        fe_os_stats_begin(mac);
        if version == 0 {
            collect(0, SDM, read, add);
        } else {
            let base = fe_os_stats_count_base(mac);
            collect(base, GDM_RX, read, add);
            collect(
                base,
                if version == 3 { GDM_TX_V3 } else { GDM_TX_V12 },
                read,
                add,
            );
        }
        fe_os_stats_end(mac);
    }
}

unsafe fn try_refresh(mac: Ptr, bh: bool) {
    // SAFETY: callers pin MAC during interrupt/NAPI or a netdevice callback.
    // The trylock handles absent MACs and serializes destructive MMIO reads.
    unsafe {
        if fe_os_stats_trylock(mac, bh) {
            mtk_stats_update_mac(mac);
            fe_os_stats_unlock(mac, bh);
        }
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_stats_update(eth: Ptr) {
    // SAFETY: the live FE is pinned by interrupt/NAPI teardown synchronization.
    for i in 0..MAC_COUNT {
        unsafe { try_refresh(fe_os_stats_at(eth, i), false) };
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_get_stats64(dev: Ptr, out: Ptr) {
    // SAFETY: callback holds live device and writable Linux output.
    unsafe {
        let mac = fe_os_stats_mac(dev);
        if fe_os_stats_refreshable(dev) {
            try_refresh(mac, true);
        }
        let read = |c: Counter| fe_os_stats_counter_read(mac, c as u32);
        loop {
            let seq = fe_os_stats_fetch(mac);
            let snap = RtnlStats {
                rx_packets: read(Counter::RxPackets),
                tx_packets: read(Counter::TxPackets),
                rx_bytes: read(Counter::RxBytes),
                tx_bytes: read(Counter::TxBytes),
                collisions: read(Counter::TxCollisions),
                rx_length_errors: read(Counter::RxShort).wrapping_add(read(Counter::RxLong)),
                rx_over_errors: read(Counter::RxOverflow),
                rx_crc_errors: read(Counter::RxFcs),
                rx_errors: read(Counter::RxChecksum),
                tx_aborted_errors: read(Counter::TxSkip),
            };
            if !fe_os_stats_retry(mac, seq) {
                fe_os_stats_rtnl(dev, out, &snap);
                return;
            }
        }
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_get_link_ksettings(dev: Ptr, info: Ptr) -> i32 {
    // SAFETY: Linux pins the device, phylink and output during the callback.
    unsafe {
        let mac = fe_os_stats_mac(dev);
        if fe_os_stats_resetting(mac) {
            return EBUSY;
        }
        phylink_ethtool_ksettings_get(fe_os_stats_phy(mac), info)
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_set_link_ksettings(dev: Ptr, info: Ptr) -> i32 {
    // SAFETY: Linux pins the device, phylink and input during the callback.
    unsafe {
        let mac = fe_os_stats_mac(dev);
        if fe_os_stats_resetting(mac) {
            return EBUSY;
        }
        phylink_ethtool_ksettings_set(fe_os_stats_phy(mac), info)
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_nway_reset(dev: Ptr) -> i32 {
    // SAFETY: Linux pins the device and phylink during the callback.
    unsafe {
        let mac = fe_os_stats_mac(dev);
        if fe_os_stats_resetting(mac) {
            return EBUSY;
        }
        let phy = fe_os_stats_phy(mac);
        if phy.is_null() {
            return ENOTSUPP;
        }
        phylink_ethtool_nway_reset(phy)
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_get_drvinfo(dev: Ptr, info: Ptr) {
    // SAFETY: device callback pins the driver and output.
    unsafe { fe_os_stats_info(fe_os_stats_hw(fe_os_stats_mac(dev)), info, STATS) };
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_get_msglevel(dev: Ptr) -> u32 {
    // SAFETY: live netdev callback, field read uses READ_ONCE.
    unsafe { fe_os_stats_msg_get(fe_os_stats_hw(fe_os_stats_mac(dev))) }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_set_msglevel(dev: Ptr, msg: u32) {
    // SAFETY: live netdev callback, field write uses WRITE_ONCE.
    unsafe { fe_os_stats_msg_set(fe_os_stats_hw(fe_os_stats_mac(dev)), msg) };
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_get_strings(dev: Ptr, set: u32, out: *mut u8) {
    if set != ETH_SS_STATS {
        return;
    }
    // SAFETY: ethtool allocated get_sset_count() slots of ETH_GSTRING_LEN.
    unsafe {
        for i in 0..STATS {
            fe_os_stats_strings(out.add(i as usize * STAT_NAME_WIDTH), i);
        }
        if mtk_page_pool_enabled(fe_os_stats_hw(fe_os_stats_mac(dev))) {
            fe_os_stats_pp_strings(out.add(STATS as usize * STAT_NAME_WIDTH));
        }
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_get_sset_count(dev: Ptr, set: i32) -> i32 {
    if set != ETH_SS_STATS as i32 {
        return EOPNOTSUPP;
    }
    // SAFETY: device and parent persist until callback returns.
    unsafe {
        STATS as i32
            + if mtk_page_pool_enabled(fe_os_stats_hw(fe_os_stats_mac(dev))) {
                fe_os_stats_pp_count()
            } else {
                0
            }
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_get_ethtool_stats(dev: Ptr, _stats: Ptr, out: *mut u64) {
    // SAFETY: ethtool pins the live device and netdev control serialization
    // protects page-pool lifetime. Output has get_sset_count() slots.
    unsafe {
        let mac = fe_os_stats_mac(dev);
        if fe_os_stats_resetting(mac) {
            return;
        }
        if fe_os_stats_refreshable(dev) {
            try_refresh(mac, true);
        }
        let eth = fe_os_stats_hw(mac);
        loop {
            let seq = fe_os_stats_fetch(mac);
            for i in 0..STATS {
                out.add(i as usize).write(fe_os_stats_counter_read(mac, i));
            }
            if mtk_page_pool_enabled(eth) {
                let mut pool_stats = PoolStats([0; 128]);
                for i in 0..RING_COUNT {
                    let pool = fe_os_stats_pp_pool(eth, i);
                    if !pool.is_null() {
                        fe_os_stats_pp_add(pool, &raw mut pool_stats);
                    }
                }
                fe_os_stats_pp_write(out.add(STATS as usize), &raw mut pool_stats);
            }
            if !fe_os_stats_retry(mac, seq) {
                return;
            }
        }
    }
}

fn flow_count(mut read: impl FnMut(u32) -> u32) -> u32 {
    (0..FLOW_SLOTS).filter(|&i| read(i) != 0).count() as u32
}

/// Retain the C ABI's scan-position capacity check, not just output length.
fn list_flows(
    capacity: u32,
    mut read: impl FnMut(u32) -> u32,
    mut emit: impl FnMut(u32, u32),
) -> Result<u32, i32> {
    let mut count = 0;
    for slot in 0..FLOW_SLOTS {
        if count == capacity {
            return Err(EMSGSIZE);
        }
        if read(slot) != 0 {
            emit(count, slot);
            count += 1;
        }
    }
    Ok(count)
}

unsafe fn program_flow(mac: Ptr, slot: u32, ip: u32) {
    // SAFETY: callers hold RTNL and validate the slot; register offsets are
    // from the matched SoC headers. Never publish valid before writing new IP.
    unsafe {
        let eth = fe_os_stats_hw(mac);
        let hw_slot = fe_os_stats_mac_id(mac) * FLOW_SLOTS + slot;
        let ctrl = fe_os_stats_lro_ctrl(hw_slot);
        let state = mtk_r32(eth, ctrl);
        const VALID: u32 = 0x200;
        mtk_w32(eth, state & !VALID, ctrl);
        mtk_w32(eth, ip, fe_os_stats_lro_ip(hw_slot));
        if ip != 0 {
            mtk_w32(eth, state | VALID, ctrl);
        }
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_get_rxnfc(dev: Ptr, cmd: Ptr, loc: *mut u32) -> i32 {
    // SAFETY: kernel owns cmd and provides its advertised location array
    // capacity for GET_ALL. RTNL excludes writers of the MAC's LRO entries.
    unsafe {
        if fe_os_stats_hw_features(dev) & FEATURES_LRO == 0 {
            return EOPNOTSUPP;
        }
        let mac = fe_os_stats_mac(dev);
        let read = |slot| fe_os_stats_slot_ip(mac, slot);
        match fe_os_stats_cmd(cmd) {
            0x2d => fe_os_stats_cmd_data(cmd, u64::from(RING_COUNT)),
            0x2e => fe_os_stats_cmd_set_count(cmd, flow_count(read)),
            0x2f => {
                let slot = fe_os_stats_location(cmd);
                if slot >= FLOW_SLOTS {
                    return EINVAL;
                }
                fe_os_stats_flow_output(cmd, u32::from_be(read(slot)));
            }
            0x30 => match list_flows(fe_os_stats_cmd_count(cmd), read, |i, slot| {
                loc.add(i as usize).write(slot)
            }) {
                Ok(count) => fe_os_stats_cmd_set_count(cmd, count),
                Err(err) => return err,
            },
            _ => return EOPNOTSUPP,
        }
    }
    0
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_set_rxnfc(dev: Ptr, cmd: Ptr) -> i32 {
    // SAFETY: live RTNL callback; slot validated before storage or MMIO.
    unsafe {
        if fe_os_stats_hw_features(dev) & FEATURES_LRO == 0 {
            return EOPNOTSUPP;
        }
        let ip = match fe_os_stats_cmd(cmd) {
            0x31 => 0,
            0x32 => {
                let ip = fe_os_stats_destination(cmd);
                if fe_os_stats_flow_type(cmd) != 1 || ip == 0 {
                    return EINVAL;
                }
                ip.to_be()
            }
            _ => return EOPNOTSUPP,
        };
        let slot = fe_os_stats_location(cmd);
        if slot >= FLOW_SLOTS {
            return EINVAL;
        }
        let mac = fe_os_stats_mac(dev);
        fe_os_stats_slot_set(mac, slot, ip);
        program_flow(mac, slot, ip);
    }
    0
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_fix_features(dev: Ptr, mut features: u64) -> u64 {
    // SAFETY: callback pins netdev and serializes flow changes under RTNL.
    unsafe {
        if features & FEATURES_LRO == 0 {
            let mac = fe_os_stats_mac(dev);
            if flow_count(|i| fe_os_stats_slot_ip(mac, i)) != 0 {
                fe_os_stats_keep_lro(dev);
                features |= FEATURES_LRO;
            }
        }
    }
    features
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_set_features(dev: Ptr, features: u64) -> i32 {
    // SAFETY: callback pins netdev and serializes flow changes under RTNL.
    unsafe {
        if fe_os_stats_current_features(dev) & !features & FEATURES_LRO != 0 {
            let mac = fe_os_stats_mac(dev);
            for i in 0..FLOW_SLOTS {
                fe_os_stats_slot_set(mac, i, 0);
                program_flow(mac, i, 0);
            }
        }
    }
    0
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_get_pauseparam(dev: Ptr, pause: Ptr) {
    // SAFETY: ethtool pins device, phylink and output.
    unsafe { phylink_ethtool_get_pauseparam(fe_os_stats_phy(fe_os_stats_mac(dev)), pause) };
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_set_pauseparam(dev: Ptr, pause: Ptr) -> i32 {
    // SAFETY: ethtool pins device, phylink and input.
    unsafe { phylink_ethtool_set_pauseparam(fe_os_stats_phy(fe_os_stats_mac(dev)), pause) }
}

/// Serializes paired EEE cache/MMIO updates with the MAC link callbacks.
struct MacPageLock(Ptr);

impl MacPageLock {
    /// FE must be live, and the calling context must not already hold its
    /// page lock. No sleepable phylink calls while the guard is held.
    unsafe fn acquire(eth: Ptr) -> Self {
        // SAFETY: caller pins FE and has a non-recursive locking context.
        unsafe { fe_os_link_page_lock(eth) };
        Self(eth)
    }
}

impl Drop for MacPageLock {
    fn drop(&mut self) {
        // SAFETY: acquisition pinned FE for this scope; release once.
        unsafe { fe_os_link_page_unlock(self.0) };
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_get_eee(dev: Ptr, eee: Ptr) -> i32 {
    // SAFETY: live phylink and output pinned by Linux callback.
    unsafe {
        let mac = fe_os_stats_mac(dev);
        let rc = phylink_ethtool_get_eee(fe_os_stats_phy(mac), eee);
        if rc != 0 {
            return rc;
        }
        let eth = fe_os_stats_hw(mac);
        let _lock = MacPageLock::acquire(eth);
        let reg = mtk_r32(eth, fe_os_stats_eee_reg(mac));
        fe_os_stats_eee_report(eee, fe_os_stats_eee_enabled(mac), (reg >> 8 & 0xff) * 1000);
    }
    0
}

fn eee_config(timer_us: u32) -> Option<(u32, u32)> {
    let ms = timer_us.div_ceil(1000);
    if ms > 255 {
        return None;
    }
    // No reset values in FE: use MT7531 PHY wake-up values (17/36 us).
    Some((ms, (17 << 24) | (36 << 16) | (ms << 8) | u32::from(ms == 0)))
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_set_eee(dev: Ptr, eee: Ptr) -> i32 {
    // SAFETY: live phylink, FE and input pinned by Linux callback. MMIO only
    // after timer validation and successful phylink configuration.
    unsafe {
        let Some((ms, reg)) = eee_config(fe_os_stats_eee_get_timer(eee)) else {
            return EINVAL;
        };
        let mac = fe_os_stats_mac(dev);
        let rc = phylink_ethtool_set_eee(fe_os_stats_phy(mac), eee);
        if rc != 0 {
            return rc;
        }
        let eth = fe_os_stats_hw(mac);
        let _lock = MacPageLock::acquire(eth);
        fe_os_stats_eee_cache(mac, eee, ms);
        mtk_w32(eth, reg, fe_os_stats_eee_reg(mac));
        fe_os_stats_eee_mcr(mac, fe_os_stats_eee_active(eee));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_mmio_plans_read_low_before_high() {
        let cases = [
            (0, SDM, &[0xd00, 0xd04, 0xd08, 0xd0c, 0xd10][..]),
            (
                0x2400,
                GDM_RX,
                &[
                    0x2400, 0x2404, 0x2408, 0x2410, 0x2414, 0x2418, 0x241c, 0x2420, 0x2424,
                ],
            ),
            (
                0x2400,
                GDM_TX_V12,
                &[0x2428, 0x242c, 0x2430, 0x2434, 0x2438],
            ),
            (0x2400, GDM_TX_V3, &[0x2450, 0x2454, 0x2440, 0x2444, 0x2448]),
        ];
        for (base, plan, expected) in cases {
            let mut observed = std::vec::Vec::new();
            let mut bytes = 0;
            collect(
                base,
                plan,
                |addr| {
                    observed.push(addr);
                    0xffff_ffff
                },
                |counter, value| {
                    if matches!(counter, Counter::TxBytes | Counter::RxBytes) {
                        bytes = value;
                    }
                },
            );
            assert_eq!(observed, expected);
            assert_eq!(
                bytes,
                if base == 0 {
                    u64::from(u32::MAX)
                } else {
                    u64::MAX
                }
            );
        }
    }

    #[test]
    fn sparse_rule_listing_matches_legacy_boundaries() {
        for mask in 0..4 {
            for capacity in 0..4 {
                let mut entries = std::vec::Vec::new();
                let result = list_flows(capacity, |i| mask & (1 << i), |_, i| entries.push(i));
                let expected = match (capacity, mask) {
                    (0, _) | (1, 1 | 3) => Err(EMSGSIZE),
                    (_, 0) => Ok(0),
                    (_, 1 | 2) => Ok(1),
                    (_, 3) => Ok(2),
                    _ => unreachable!(),
                };
                assert_eq!(result, expected, "mask={mask}, capacity={capacity}");
                if let Ok(count) = expected {
                    assert_eq!(entries.len(), count as usize);
                    assert_eq!(
                        entries,
                        (0..2)
                            .filter(|i| mask & (1 << i) != 0)
                            .collect::<std::vec::Vec<_>>()
                    );
                }
            }
        }
    }

    #[test]
    fn eee_rounds_up_and_rejects_overflow() {
        for input in 0..=255_000 {
            let (ms, reg) = eee_config(input).unwrap();
            assert_eq!(ms, (input + 999) / 1000);
            assert_eq!((reg >> 8) & 255, ms);
            assert_eq!(reg & 1, u32::from(input == 0));
        }
        for input in [255_001, 256_000, u32::MAX - 998, u32::MAX] {
            assert_eq!(eee_config(input), None);
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires exact upstream C source; run tests/stats-host.sh /path/to/mtk_eth_soc.c"]
fn stats_reference_replay() {
    for rev in 0..4 {
        let totals = std::cell::RefCell::new([0u64; 12]);
        let read = |reg| {
            print!("{reg:x} ");
            u32::MAX - reg
        };
        let add = |counter: Counter, value| totals.borrow_mut()[counter as usize] += value;
        if rev == 0 {
            collect(0, SDM, read, add);
        } else {
            collect(0x2400, GDM_RX, read, add);
            collect(
                0x2400,
                if rev == 3 { GDM_TX_V3 } else { GDM_TX_V12 },
                read,
                add,
            );
        }
        print!("| ");
        for v in totals.into_inner() {
            print!("{v:x} ");
        }
        println!();
    }
    for mask in 0..4 {
        for capacity in 0..4 {
            let mut locations = [99, 99];
            let got = list_flows(
                capacity,
                |i| mask & (1 << i),
                |idx, slot| locations[idx as usize] = slot,
            );
            let (rc, count) = match got {
                Ok(count) => (0, count),
                Err(rc) => (rc, capacity),
            };
            println!("{rc} {count} {} {}", locations[0], locations[1]);
        }
    }
}
