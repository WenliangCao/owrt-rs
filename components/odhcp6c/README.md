# odhcp6c-rs

Opt-in DHCPv6 + IPv6 router-discovery client for the OpenWrt 25.12.6
Filogic build. This is the protocol producer, **not** an implementation of
the netifd event scripts. There is one process per interface. It does not
link to or launch the upstream client. The stock package stays installed for
its scripts and for rollback.

- [Compatibility choices](../../docs/decisions/0037-native-odhcp6c.md)
- [Evidence, reproducible commands and cost](../../docs/reviews/odhcp6c/README.md)
- [Coverage and open target gates](../../docs/reviews/odhcp6c/coverage.md)
- [Package builder](../../packaging/odhcp6c/build.sh)

## Entry and ownership

The installed netifd caller resolves `odhcp6c` via PATH. Its public path stays
`/usr/sbin/odhcp6c`. Keep the stock invocation
`odhcp6c -s /lib/netifd/dhcpv6.script OPTIONS DEVICE`; the last argument
is the device, **not** the inherited logical `INTERFACE`. The client does
not parse UCI or run `notify_proto` itself. Custom `-s`, `-E`, foreground
supervision and `-d`/PID-file mode are supported. The argument and hook
interfaces are the dependency on [WAN events v1](https://github.com/WenliangCao/owrt-rs/blob/ae2464596fffa0a02ff563c5a98eb37a65b490e6/docs/contracts/wan-dhcp-events.md);
no sibling crate, extra service or new wire format is required.

| Responsibility | Files |
| --- | --- |
| CLI, process and lifecycle | `main.rs`, `config.rs`, `runtime.rs` |
| Identity, packet writer, checked framing, client FSM | `encode.rs`, `wire.rs`, `receive.rs`, `lease.rs`, `client.rs`, `timer.rs` |
| Router discovery, link observations, source scope | `ra.rs`, `link.rs` |
| Immutable script snapshot, argv/environment and ubus projections | `event.rs`, `hooks.rs`, `bus.rs` |
| Ancillary data, ioctl and process-lifetime signal wakeup | [platform boundary](../platform/src/odhcp6c.rs), [recvmsg](../platform/src/ipc.rs) |
| Offline scheduler and C comparisons (test-only) | `simulation.rs`, `oracle.rs`, [harness](../../tools/testsrc/odhcp6c/) |

The daemon owns the only live lease and current transaction. `Phase` carries
candidate, active or stateless data, never a set of independently updated
mode/validity booleans. A held script snapshot contains **no** authentication
key or descriptor. Actions and ad-hoc parameters stay ordered, including
empty versus absent exports, address/delegation order, zero-valid withdrawals,
T1/T2, class and excluded prefixes. A new status can replace a pending
snapshot, but cannot create a queue of sleeping processes. OpenWrt remains
responsible for applying routes, DNS, MTU and addresses.

## Packaging and recovery

Nothing in the default image, package feed or C recovery manifest changes.
The separate APK depends on exactly `odhcp6c=2026.06.27~10a52220-r3`. It
stages verified regular binaries at `/usr/libexec/owrt-odhcp6c/{native,stock}`
and a manual `/usr/sbin/owrt-select-odhcp6c` selector. Merely adding the
package does **not** switch clients. There are no package hooks.

For a **separately approved**, serialized maintenance operation, the selector
takes `native` or `stock`. It checks the source, stock backup and current
executable against build-time SHA-256 values, stages within the destination
directory, rechecks, and replaces by rename. It does not change scripts,
configuration or running processes; the next netifd start observes the
selection. Repeat selection is harmless. Never overlap it with package
updates or another selector. A read-only filesystem, insufficient scratch
space or an unknown binary is a reason to stop, not to bypass verification.
The rename is atomic for readers, not a power-loss durability guarantee.

**Select stock before removing this APK or updating the underlying package.**
The selector intentionally changes the bytes under the *original* package's
ownership; repair/upgrade may revert them. Removing the sidecar alone is
not rollback. If removed too early, first restore the matching sidecar from
a trusted source, then revert. This is independent of the existing
`owrt-recover-c` and the event-script fallback. Do not select, restart,
remove, sign, flash or deploy as part of the offline build or test.

## Provenance

GPL-2.0-only. See [COPYING](COPYING). The usage text is from
[OpenWrt odhcp6c](https://github.com/openwrt/odhcp6c/tree/10a52220aec9d45803518d8cc4d63e552484ed61),
including the original interface and option descriptions (Copyright © 2012–2014 Steven Barth,
2017–2018 Hans Dedecker; see upstream `src/odhcp6c.c`). The external oracle is compiled
only by the optional verification tools, from hash-verified source archives.
