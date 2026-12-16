// SPDX-License-Identifier: GPL-2.0-only
//! Run the production Rust transaction against an independently tracked ABI
//! model. This checks probe/remove ordering, not Linux devres or real MMIO.
use std::cell::RefCell;
use std::collections::BTreeSet;

type Ptr = *mut core::ffi::c_void;
fn ptr(id: usize) -> Ptr {
    id as Ptr
}

#[path = "../src/probe.rs"]
mod probe;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Step {
    Allocate,
    Sram,
    Dma,
    Sys(u32),
    Pcs,
    IrqLookup(u32),
    Clock(u32),
    Activate,
    Mac(u32),
    Address(u32, bool),
    Napi,
    Irq(u32),
    Mdio,
    Ppe(u32),
    Table(u32),
    Publish(u32),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Owned {
    Pcs,
    Active,
    Node(u32),
    AllocatedMac(u32),
    Mac(u32),
    Notifier(u32),
    Napi,
    Irq(u32),
    Mdio,
    Ppe(u32),
    Table,
    Netdev(u32),
    Bound,
    Wed,
    Monitor,
}

#[derive(Default)]
struct Model {
    fail: Option<Step>,
    calls: Vec<Step>,
    owned: BTreeSet<Owned>,
    profile: u32,
    per_ppe: bool,
    unwinding: bool,
    domain_put: bool,
    not_idle: bool,
    reset_fails: bool,
    reaps: u32,
    resets: u32,
    refuses_wed: bool,
    wed_exits: u32,
}
impl Model {
    fn hit(&mut self, step: Step) -> i32 {
        assert!(!self.unwinding, "new acquisition during unwind: {step:?}");
        self.calls.push(step);
        if self.fail == Some(step) { -517 } else { 0 }
    }
    fn add(&mut self, resource: Owned) {
        assert!(self.owned.insert(resource), "double acquire: {resource:?}");
    }
    fn drop(&mut self, resource: Owned) {
        assert!(
            self.owned.remove(&resource),
            "release without ownership: {resource:?}"
        );
    }
    fn no(&self, pred: impl FnMut(&Owned) -> bool) {
        assert!(!self.owned.iter().any(pred), "{:?}", self.owned);
    }
    fn get(&self, resource: Owned) {
        assert!(self.owned.contains(&resource), "missing {resource:?}");
    }
}
thread_local! { static STATE: RefCell<Model> = RefCell::new(Model::default()); }
fn m<T>(f: impl FnOnce(&mut Model) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}
fn acquire(step: Step, resource: Owned) -> i32 {
    m(|s| {
        let rc = s.hit(step);
        if rc == 0 {
            s.add(resource);
        }
        rc
    })
}

mod board {
    use super::*;
    pub const CLOCKS: u32 = 44;
    pub const PORTS: u32 = 3;
    #[derive(Copy, Clone)]
    pub struct Soc {
        pub version: u8,
        pub clocks: u64,
        pub offload: u8,
        pub ppes: u8,
        pub pinctrl: bool,
    }
    impl Soc {
        pub fn sram(self) -> bool {
            self.version >= 2
        }
        pub fn dma36(self) -> bool {
            self.version == 3
        }
        pub fn legacy(self) -> bool {
            self.version == 0
        }
        pub fn infra(self) -> bool {
            self.version >= 2
        }
        pub fn sgmii(self) -> bool {
            self.version != 0
        }
        pub fn shared_irq(self) -> bool {
            self.version <= 1
        }
        pub fn qdma(self) -> bool {
            self.version != 0
        }
    }
    pub struct Regs {
        pub ppe_base: u32,
        pub wdma: [u32; 2],
    }
    pub struct Engine<'a> {
        pub raw: Ptr,
        pub soc: Soc,
        pub regs: Regs,
        marker: std::marker::PhantomData<&'a ()>,
    }
    impl Engine<'_> {
        pub unsafe fn borrow(raw: Ptr) -> Self {
            assert_eq!(raw, ptr(2));
            let version = m(|s| s.profile) as u8;
            Self {
                raw,
                marker: std::marker::PhantomData,
                soc: Soc {
                    version,
                    clocks: 3,
                    offload: u8::from(version >= 2),
                    ppes: version,
                    pinctrl: version >= 1,
                },
                regs: Regs {
                    ppe_base: 0x2000,
                    wdma: [0x3000, 0x4000],
                },
            }
        }
        pub fn ports(&self) -> impl Iterator<Item = (u32, Ptr)> {
            // Live iteration, as in production: mtk_forget_mac mutates this set.
            (0..PORTS).filter_map(|i| {
                m(|s| s.owned.contains(&Owned::Mac(i))).then_some((i, ptr(i as usize + 10)))
            })
        }
        pub fn ppes(&self) -> impl Iterator<Item = Ptr> {
            (0..PORTS).filter_map(|i| {
                m(|s| s.owned.contains(&Owned::Ppe(i))).then_some(ptr(i as usize + 30))
            })
        }
    }
}

mod hw {
    use super::*;
    use board::Engine;
    pub fn checked(status: i32) -> Result<(), i32> {
        if status < 0 { Err(status) } else { Ok(()) }
    }
    pub unsafe fn fe_os_coherent(_: Ptr) -> bool {
        m(|s| s.profile >= 2)
    }
    pub fn activate(_: &Engine<'_>) -> Result<(), i32> {
        checked(acquire(Step::Activate, Owned::Active))
    }
    pub unsafe fn fe_os_monitor_start(_: Ptr) {
        m(|s| {
            s.get(Owned::Bound);
            s.add(Owned::Monitor);
        });
    }
    pub fn cold_reset(_: &Engine<'_>) -> Result<(), i32> {
        m(|s| {
            s.get(Owned::Active);
            s.resets += 1;
            if s.reset_fails { Err(-5) } else { Ok(()) }
        })
    }
    pub fn shutdown(_: &Engine<'_>) {
        m(|s| {
            s.no(|r| *r != Owned::Active && *r != Owned::Bound);
            s.owned.remove(&Owned::Active);
        });
    }
}

mod link {
    use super::*;
    pub unsafe fn mtk_sgmii_init(_: Ptr) -> i32 {
        acquire(Step::Pcs, Owned::Pcs)
    }
    pub unsafe fn mtk_sgmii_destroy(_: Ptr) {
        m(|s| {
            s.no(|r| matches!(r, Owned::Mac(_)));
            s.drop(Owned::Pcs);
        });
    }
    pub unsafe fn mtk_add_mac(_: Ptr, node: Ptr) -> i32 {
        let i = node as u32 - 20;
        // A failed lower-level add does not publish an allocated MAC.
        m(|s| {
            s.get(Owned::Node(i));
            let rc = s.hit(Step::Mac(i));
            if rc == 0 {
                s.add(Owned::AllocatedMac(i));
                s.add(Owned::Mac(i));
                if s.profile != 0 {
                    s.add(Owned::Notifier(i));
                }
            }
            rc
        })
    }
    pub unsafe fn mtk_mac_assign_address(_: Ptr, id: i32, defer_only: bool) -> i32 {
        m(|s| {
            s.get(Owned::Mac(id as u32));
            s.hit(Step::Address(id as u32, defer_only))
        })
    }
    pub unsafe fn mtk_mdio_init(_: Ptr) -> i32 {
        acquire(Step::Mdio, Owned::Mdio)
    }
    pub unsafe fn mtk_mdio_cleanup(_: Ptr) {
        m(|s| {
            s.no(|r| matches!(r, Owned::Netdev(_) | Owned::Irq(_)));
            s.drop(Owned::Mdio);
        });
    }
}

mod control {
    use super::*;
    use board::Engine;
    pub fn reap(_: &Engine<'_>) -> bool {
        m(|s| {
            s.no(|r| matches!(r, Owned::Netdev(_) | Owned::Irq(_)));
            s.reaps += 1;
            !s.not_idle || s.resets > 0
        })
    }
    pub unsafe fn fe_os_domain_put(_: Ptr, idle: bool) {
        m(|s| {
            assert!(!s.domain_put);
            assert_eq!(idle, !s.not_idle || !s.reset_fails);
            s.domain_put = true;
        })
    }
    pub unsafe fn fe_os_dsa_release(_: Ptr, _: u32) {}
}

#[unsafe(no_mangle)]
extern "C" fn fe_os_allocate(_: Ptr, out: &mut Ptr, phys: &mut u64) -> i32 {
    let rc = m(|s| s.hit(Step::Allocate));
    if rc == 0 {
        *out = ptr(2);
        *phys = 0x10000;
    }
    rc
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_sram(_: Ptr, _: u64, _: bool) -> i32 {
    m(|s| s.hit(Step::Sram))
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_set_dma_masks(_: Ptr) -> i32 {
    m(|s| s.hit(Step::Dma))
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_syscon(_: Ptr, id: u32) -> i32 {
    m(|s| s.hit(Step::Sys(id)))
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_irq_resource(_: Ptr, id: u32, named: bool) -> i32 {
    if named {
        -6
    } else {
        let rc = m(|s| s.hit(Step::IrqLookup(id)));
        if rc == 0 { id as i32 + 11 } else { rc }
    }
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_irq_number(_: Ptr, _: u32, _: i32) {}
#[unsafe(no_mangle)]
extern "C" fn fe_os_clock_acquire(_: Ptr, id: u32, _: bool) -> i32 {
    m(|s| s.hit(Step::Clock(id)))
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_next_mac(_: Ptr, prev: Ptr) -> Ptr {
    m(|s| {
        let next = if prev.is_null() {
            0
        } else {
            let i = prev as u32 - 20;
            s.drop(Owned::Node(i));
            i + 1
        };
        if next < 2 {
            s.add(Owned::Node(next));
            ptr(next as usize + 20)
        } else {
            ptr(0)
        }
    })
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_link_node_put(node: Ptr) {
    m(|s| s.drop(Owned::Node(node as u32 - 20)));
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_link_drop_mac(dev: Ptr) {
    m(|s| {
        let i = dev as u32 - 10;
        s.no(|r| {
            matches!(r, Owned::Napi | Owned::Irq(_))
                || *r == Owned::Mac(i)
                || *r == Owned::Netdev(i)
                || *r == Owned::Notifier(i)
        });
        s.drop(Owned::AllocatedMac(i));
    });
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_napi_alloc(_: Ptr) -> i32 {
    acquire(Step::Napi, Owned::Napi)
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_napi_free(_: Ptr) {
    m(|s| {
        s.no(|r| matches!(r, Owned::Netdev(_) | Owned::Irq(_)));
        s.drop(Owned::Napi);
    });
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_irq_claim(_: Ptr, id: u32) -> i32 {
    m(|s| s.get(Owned::Napi));
    acquire(Step::Irq(id), Owned::Irq(id))
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_irq_drop(_: Ptr, id: u32) {
    m(|s| {
        s.no(|r| matches!(r, Owned::Netdev(_)));
        s.get(Owned::Napi);
        assert!(
            !s.owned
                .iter()
                .any(|r| matches!(r, Owned::Irq(next) if *next > id))
        );
        s.drop(Owned::Irq(id));
    });
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_bind_ppe(_: Ptr, id: u32, _: u32) -> bool {
    acquire(Step::Ppe(id), Owned::Ppe(id)) == 0
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_ppe_owns_table() -> bool {
    m(|s| s.per_ppe)
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_has_table(_: Ptr, _: u32) -> bool {
    m(|s| s.owned.contains(&Owned::Table))
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_table_drop(_: Ptr) {
    m(|s| {
        s.no(|r| matches!(r, Owned::Netdev(_) | Owned::Ppe(_)));
        s.drop(Owned::Table);
    });
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_publish(_: Ptr, dev: Ptr) -> i32 {
    let i = dev as u32 - 10;
    m(|s| {
        s.get(Owned::Napi);
        s.get(Owned::Mac(i));
        if s.profile != 0 {
            s.get(Owned::Mdio);
            s.get(Owned::Notifier(i));
        }
    });
    acquire(Step::Publish(i), Owned::Netdev(i))
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_driver_data(_: Ptr, eth: Ptr) {
    m(|s| {
        if eth.is_null() {
            s.drop(Owned::Bound);
        } else {
            for i in 0..2 {
                s.get(Owned::Netdev(i));
            }
            s.add(Owned::Bound);
        }
    });
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_bound(_: Ptr) -> Ptr {
    m(|s| s.get(Owned::Bound));
    ptr(2)
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_offer_wed(_: Ptr, id: u32, _: u32, _: u64) -> bool {
    m(|s| {
        s.get(Owned::Bound);
        if s.refuses_wed {
            return false;
        }
        if id == 0 {
            s.add(Owned::Wed);
        }
        true
    })
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_withdraw_wed(raw: Ptr) {
    // Match the revised C provider-scoped ABI. This fixture observes that
    // remove passes the correct owner; it does not execute the C guard.
    assert_eq!(raw, ptr(2));
    m(|s| {
        s.no(|r| matches!(r, Owned::Netdev(_) | Owned::Ppe(_)));
        if s.owned.remove(&Owned::Wed) {
            s.wed_exits += 1;
        }
    });
}

#[unsafe(no_mangle)]
extern "C" fn fe_os_stop_work(_: Ptr) {
    m(|s| {
        assert!(!s.unwinding);
        s.unwinding = true;
        s.owned.remove(&Owned::Monitor);
    });
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_unpublish(dev: Ptr, notifier: bool) {
    m(|s| {
        assert!(s.unwinding);
        let i = dev as u32 - 10;
        s.get(Owned::Mac(i));
        if s.owned.remove(&Owned::Netdev(i)) {
            s.get(Owned::Napi);
            assert!(s.owned.iter().any(|r| matches!(r, Owned::Irq(_))));
            if s.profile != 0 {
                s.get(Owned::Mdio);
            }
        }
        if notifier {
            s.drop(Owned::Notifier(i));
        }
    });
}
#[unsafe(no_mangle)]
extern "C" fn fe_os_forget_mac(_: Ptr, id: u32) {
    m(|s| {
        s.no(|r| *r == Owned::Netdev(id) || *r == Owned::Notifier(id));
        s.drop(Owned::Mac(id));
    });
}
#[unsafe(no_mangle)]
extern "C" fn mtk_eth_offload_init(_: Ptr, id: u8) -> i32 {
    m(|s| {
        s.get(Owned::Ppe(id as u32));
        let rc = s.hit(Step::Table(id as u32));
        if rc == 0 && !s.per_ppe {
            s.add(Owned::Table);
        }
        rc
    })
}
#[unsafe(no_mangle)]
extern "C" fn mtk_ppe_deinit(_: Ptr) {
    m(|s| {
        s.no(|r| matches!(r, Owned::Netdev(_)));
        assert!(s.owned.iter().any(|r| matches!(r, Owned::Ppe(_))));
        s.owned.retain(|r| !matches!(r, Owned::Ppe(_)));
    });
}

fn run(profile: u32, per_ppe: bool, fail: Option<Step>) -> Vec<Step> {
    m(|s| {
        *s = Model {
            profile,
            per_ppe,
            fail,
            ..Model::default()
        }
    });
    // SAFETY: fake token used only by the ABI fixture. No fake pointer is dereferenced.
    let rc = unsafe { probe::mtk_probe(ptr(1)) };
    if let Some(step) = fail {
        assert_eq!(
            rc,
            if matches!(step, Step::Ppe(_)) {
                -12
            } else {
                -517
            },
            "{step:?}"
        );
    } else {
        assert_eq!(rc, 0);
        // SAFETY: model remove only follows successful probe.
        unsafe {
            probe::mtk_remove(ptr(1));
        }
    }
    m(|s| {
        assert!(
            s.owned.is_empty(),
            "profile {profile}, {fail:?}: {:?}",
            s.owned
        );
        assert_eq!(s.domain_put, fail != Some(Step::Allocate));
        assert_eq!(s.wed_exits, u32::from(fail.is_none() && profile >= 2));
        s.calls.clone()
    })
}

#[test]
fn every_acquisition_failure_unwinds_all_four_profiles() {
    let mut cases = 0;
    for profile in 0..4 {
        for per_ppe in [false, true] {
            for stage in run(profile, per_ppe, None) {
                run(profile, per_ppe, Some(stage));
                cases += 1;
            }
        }
    }
    assert!(cases >= 140);
    eprintln!("{cases} injected acquisition failures across eight configurations");
}

#[test]
fn forced_remove_reset_keeps_or_releases_dma_domain_according_to_idle_proof() {
    for reset_fails in [false, true] {
        m(|s| {
            *s = Model {
                profile: 2,
                not_idle: true,
                reset_fails,
                ..Model::default()
            }
        });
        // SAFETY: synthetic ABI, no fake pointer is dereferenced.
        unsafe {
            assert_eq!(probe::mtk_probe(ptr(1)), 0);
            probe::mtk_remove(ptr(1));
        }
        m(|s| {
            assert!(s.owned.is_empty());
            assert!(s.domain_put);
            assert_eq!(s.resets, 1);
            assert_eq!(s.reaps, if reset_fails { 1 } else { 2 });
        });
    }
}

#[test]
fn second_port_registration_failure_can_unwind_an_already_open_first_port() {
    m(|s| {
        *s = Model {
            profile: 2,
            fail: Some(Step::Publish(1)),
            not_idle: true,
            reset_fails: true,
            ..Model::default()
        }
    });
    // SAFETY: synthetic ABI, no fake pointer is dereferenced. Model first
    // port opens between the two register_netdev calls and fails to stop DMA.
    assert_eq!(unsafe { probe::mtk_probe(ptr(1)) }, -517);
    m(|s| {
        assert!(s.owned.is_empty());
        assert!(s.domain_put);
        assert_eq!((s.resets, s.reaps, s.wed_exits), (1, 1, 0));
    });
}

#[test]
fn remove_without_a_wed_provider_passes_its_owner_and_does_not_exit_wed() {
    m(|s| {
        *s = Model {
            profile: 2,
            refuses_wed: true,
            ..Model::default()
        }
    });
    // SAFETY: synthetic ABI, no fake pointer is dereferenced.
    unsafe {
        assert_eq!(probe::mtk_probe(ptr(1)), 0);
        probe::mtk_remove(ptr(1));
    }
    m(|s| {
        assert!(s.owned.is_empty());
        assert_eq!(s.wed_exits, 0);
    });
}
