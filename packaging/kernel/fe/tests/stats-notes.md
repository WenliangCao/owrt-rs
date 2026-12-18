# FE statistics/ethtool/LRO control

The Rust driver owns destructive counter-drain order, selection of NETSYS
register layouts, rtnetlink/ethtool read policy, coherent-read retry,
page-pool enumeration, EEE configuration, and LRO steering/feature policy.
The C side keeps kernel vtable layouts, kernel layout-dependent field/string
access, spinlock/sequence macros and register address macros. Rust never
claims a Rust reference to a Linux-owned MAC, device or counter; all shared
counter accesses pass through the Linux ABI.

Counter drains still use the legacy trylock boundaries. Read-clear wide
counters drain low then high and accumulate modulo 2^64. Legacy LRO list
buffer semantics intentionally check capacity before inspecting each slot
(including empty slots), and a GET of an in-range empty slot still reports
a zero destination IPv4. LRO takes RTNL ownership and invalidates the slot
before replacing its IP and marking it valid.

Deliberate difference: EEE rounds microseconds to milliseconds without
overflow. The stock unsigned addition can wrap when the timer is within
998 of UINT32_MAX and then program the zero-delay LPI mode. Rust returns
-EINVAL, as it does for other values larger than the hardware limit
(255 ms), without calling phylink or writing registers. Exercise all
255001 accepted microsecond values and four rejected boundary/error inputs
with the host test.

Reproduce: `bash tests/stats-host.sh /path/to/stock/mtk_eth_soc.c` from the
FE directory, with the project rustc in PATH. Stock reference is the
OpenWrt-patched Linux 6.12.112 source; tested SHA-256
`4b1923577c0bb3f2c647b931a0bbb0cad4db49d8649e6dd8df5a4531ef47fbfe`.
The script compares four exact-C drain traces (SDM, v1, v2, v3) including
ordered MMIO addresses and accumulated values and sixteen exact-C sparse
LRO listing cases including partial outputs and errors. The test doubles
do not establish real MMIO behavior. C layout adapter built with Filogic
SDK -Werror; Rust standalone object built no_std on
aarch64-unknown-none-softfloat with -D warnings.

On the same AX3000T under a fixed LAN test, compare `ip -s -s link show`,
`ethtool -S`, and `ethtool --show-eee` under identical feature and PHY
settings. Take paired snapshots during concurrent traffic and stop/open,
verify no lost counts or reported EEE state drift, and compare packet
generator totals after draining queues. Treat page-pool counter differences
as evidence only with identical page-pool stats configuration. LRO-capable
non-AX3000T variants require their own insert/list/delete and inactive-slot
hardware tests; this is not claimed from the Filogic build.

EEE transactions keep the sleepable phylink calls outside `page_lock`.
After successful phylink negotiation, the cache, EEECR, and MCR change under
one bottom-half-safe lock, shared with the link worker's GDM register
updates; reads take a coherent cache/EEECR snapshot. The host callback test
checks success and rejected/error traces, including absence of a MAC lock
around phylink or MAC register traffic after phylink failure. These tests
exercise the locking boundary, not PHY link-renegotiation timing on hardware.
The LRO get-count now derives from the two actual RTNL-owned slots instead
of maintaining a redundant count alongside them.
