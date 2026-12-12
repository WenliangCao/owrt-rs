# odhcpd-rs

Scoped replacement for OpenWrt's `odhcpd-ipv6only` daemon, installed at
`/usr/sbin/odhcpd` since v0.3.0. Behaviour is referenced against C commit
`5d7be43f8b9dec0eb47e245cfab81108bb131273` (OpenWrt 25.12.5).

In the v0.3.0 device comparison, with three NA leases, Rust used 806 KiB RSS
against 1106 KiB for C, and a Renew cost 222 µs of CPU against 574 µs. v0.4.0
later fixed rollback of dropped replies and mixed-prefix delegation; see the
[component status](../../docs/COMPONENTS.md).

Supported: RA/SLAAC, DHCPv6 IA_NA/IA_PD, lease and hosts exports, `leasetrigger`,
the `dhcp` ubus object, UCI, and netifd/kernel prefix updates. The original init,
`odhcpd-update`, dnsmasq and protocol scripts remain the callers/consumers.

NDP proxy, relay/hybrid and odhcpd DHCPv4 modes fail configuration validation.
Shared `dhcpv4=server` with `maindhcp=0` remains dnsmasq input. Reconfigure is not
advertised or implemented; current observed clients do not request it. Other
unused extensions and the exact compatibility boundary are documented in the
[control](../../docs/contracts/odhcpd-control.md),
[RA](../../docs/contracts/odhcpd-ra.md) and
[DHCPv6](../../docs/contracts/odhcpd-dhcpv6.md) contracts.

The protocol loop owns sockets, kernel snapshots and leases. A bounded ubus
worker reconnects without holding up packet processing. RA history is committed
only after a successful send. PD route ownership is recorded only after a kernel
ACK; failed removals remain pending. Every refreshed kernel snapshot is compared
with its predecessor so concurrent address changes cannot be lost.

Lease files are exports, not a restart database. A restart retains the previous
export until the next relevant state event, matching C. PIO history is restored
from its state file. Intentional C differences include ubus reconnection, removal
of old managed PD routes, rejection of routes larger than their source pool,
and immediate export cleanup when a finite lease expires.

Build and test on Linux (Oracle or CI), never on the development Mac:

```sh
cargo test --locked --manifest-path components/odhcpd/Cargo.toml
cargo clippy --locked --manifest-path components/odhcpd/Cargo.toml --all-targets -- -D warnings
```

The two ignored tests require an explicitly prepared private ubus or network
namespace. `OWRT_CORE_INCLUDE_ODHCPD=1` enables this component in
`tools/ci_build_core.sh`.
