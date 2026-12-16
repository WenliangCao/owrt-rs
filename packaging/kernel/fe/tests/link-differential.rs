// SPDX-License-Identifier: GPL-2.0-only
type Ptr = *mut core::ffi::c_void;
#[path = "LINK_PATH"]
mod link;

#[repr(C)]
#[derive(Default, Debug, PartialEq, Eq)]
struct Trace {
    writes: [u32; 2],
    registers: [u32; 2],
    count: u32,
    reads: u32,
    yields: u32,
}

unsafe extern "C" {
    fn start_case(profile: u32, fail_phase: u32) -> Ptr;
    fn read_trace(dest: &mut Trace);
    fn stock_mdio(kind: u32, addr: i32, devad: i32, reg: i32, val: u16) -> i32;
    fn stock_clock(freq: u32) -> u32;
    fn use_divider(divider: u32);
    fn stock_scheduler(idx: u32, speed: i32);
    fn fe_os_link_mdio_eth(bus: Ptr) -> Ptr;
}
fn main() {
    let (mut mdio, mut qtx, mut clock) = (0, 0, 0);
    // SAFETY: this standalone single-threaded fixture owns its simulated
    // bus and synthetic register trace; no host network or device is used.
    unsafe {
        for kind in 0..4 {
            for addr in [0, 1, 23, 31] {
                for devad in [0, 1, 31] {
                    for reg in [0, 1, 31, 0x1234, 0xffff] {
                        for value in [0, 0x1234, 0xffff] {
                            for blocked in [0, 1, 2, u32::MAX] {
                                let mut expected = Trace::default();
                                start_case(0, blocked);
                                let rc = stock_mdio(kind, addr, devad, reg, value);
                                read_trace(&mut expected);
                                let bus = start_case(0, blocked);
                                let result = match kind {
                                    0 => link::fe_link_mdio_c22_read(bus, addr, reg),
                                    1 => link::fe_link_mdio_c22_write(bus, addr, reg, value),
                                    2 => link::fe_link_mdio_c45_read(bus, addr, devad, reg),
                                    _ => link::fe_link_mdio_c45_write(bus, addr, devad, reg, value),
                                };
                                let mut actual = Trace::default();
                                read_trace(&mut actual);
                                assert_eq!(
                                    (actual, result),
                                    (expected, rc),
                                    "MDIO {kind} {addr} {devad} {reg} {value} {blocked}"
                                );
                                mdio += 1;
                            }
                        }
                    }
                }
            }
        }
        for profile in [0, 1, 5, 7, 9] {
            for idx in 0..19 {
                for speed in [-1, 0, 10, 100, 1000, 2500, 5000, 10000] {
                    let mut expected = Trace::default();
                    start_case(profile, 0);
                    stock_scheduler(idx, speed);
                    read_trace(&mut expected);
                    let bus = start_case(profile, 0);
                    link::mtk_set_queue_speed(fe_os_link_mdio_eth(bus), idx, speed);
                    let mut actual = Trace::default();
                    read_trace(&mut actual);
                    assert_eq!(
                        actual, expected,
                        "profile {profile} queue {idx} speed {speed}"
                    );
                    qtx += 1;
                }
            }
        }
        for profile in [0, 1, 5, 7, 9] {
            for freq in [
                0, 396_824, 396_825, 396_826, 1_000_000, 2_500_000, 25_000_000, 25_000_001,
            ]
            .into_iter()
            .chain((1..=63).flat_map(|d| {
                let center = 25_000_000 / d;
                [center - 1, center, center + 1]
            })) {
                let mut expected = Trace::default();
                start_case(profile, 0);
                let stock_divider = stock_clock(freq);
                read_trace(&mut expected);
                let bus = start_case(profile, 0);
                let rust_divider = link::mdc_divider(freq).unwrap_or(0);
                if rust_divider != 0 {
                    use_divider(rust_divider);
                    let eth = fe_os_link_mdio_eth(bus);
                    link::with_mdio_quiet(eth, || link::mtk_mdio_config(eth));
                }
                let mut actual = Trace::default();
                read_trace(&mut actual);
                assert_eq!(
                    (actual, rust_divider),
                    (expected, stock_divider),
                    "profile {profile} MDC frequency {freq}"
                );
                clock += 1;
            }
        }
    }
    println!("{mdio} MDIO and {qtx} QDMA scheduler and {clock} MDC clock traces matched");
}
