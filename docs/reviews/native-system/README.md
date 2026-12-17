# Network applets: opt-in only

Six executable names replace **five** shell files and one relative link. They
are not installed by the default recipe, do not claim APK ownership, and do
not remove the stock recovery image. Install and exercise only in a clean,
disposable extracted 25.12.6 guest. No changes to the host root.

| Installed path | Callers | Observable boundary |
|---|---|---|
| /bin/ipcalc.sh | /lib/functions.sh:ipcalc → DHCPv4 callback, dnsmasq init | Ordered shell assignments, base output on range error, /0 count, /31 endpoints, router exclusion at edges but warning in the interior |
| /lib/netifd/dhcp-get-server.sh | DHCP server probe | Emit serverid only for bound; non-bound returns 1 |
| /sbin/ifstatus | network/config.sh, hostapd.sh | Lookup of per-interface name before network.interface status; absent name returns 1 |
| /sbin/devstatus | dnsmasq init | network.device status; invalid argument parsed from the real ubus CLI, including its non-terminal exit 254 and usage text |
| /sbin/ifup and ifdown | hotplug, network stop/shutdown, interactive | ifup reloads before even checking the name. down then up, including a failed down; missing name prints an error but returns 0. -a uses the order returned by ubusd |

One ELF, separate processes. No retained shell parser, ubus CLI, jshn or
jsonfilter calls in these operations. The caller scripts still exist. The
rest of /lib/functions/ipv4.sh is not claimed to be a public Rust API.
Recovered C and other scripts can still require those utilities. No change
to procd, UCI, network daemons, PGO sources or canonical image hashes.

## Recheck

On a non-root Linux CI runner with the [Filogic SDK](../native-fstools/reproduce.md),
use the repository-pinned compiler, Cargo fork and normal shared target.
Set TOOLCHAIN to the SDK toolchain directory and STAGING_DIR to staging_dir.

```sh
set -eu
cargo -V | grep -F huacnlee/cargo
make check-toolchain
m=components/system/Cargo.toml
cargo fmt --manifest-path "$m" -- --check
sh tools/cargo.sh clippy --locked --all-targets --manifest-path "$m" -- -D warnings
sh tools/cargo.sh test --locked --manifest-path "$m"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$TOOLCHAIN/bin/aarch64-openwrt-linux-musl-gcc"
sh tools/cargo.sh build --locked --release --manifest-path "$m" --target aarch64-unknown-linux-musl
```

The single differential + storage command is (from the checkout root):

```sh
sh tools/owrt-tools.sh rom-lab --size "$KERNEL" "$H" "$V"
```

Use only pinned, public inputs in an isolated CI work directory without
symlinks or concurrent writers. H and V are the extracted SquashFS roots
of the AX3000T AN8855 stock **25.12.6** and **v0.4.1** sysupgrades (SHA-256
`286dbbaf16588c22daeaf6dbc8ca02573a1c30fbeb8592e3ba58b865c8726043`,
`e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38`).
KERNEL is the OpenWrt 25.12.6 armsr armv8 generic kernel
`2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0`.
Use QEMU system aarch64 10.0.13 and mksquashfs 4.6.1 on PATH; omit
`--size` to skip copying the public trees and measuring storage.
The tool rejects other kernels and digests of the **guest projection**
(after exclusions, before synthetic setup), not a full release signature.
No field captures, backups or working configurations. Never run the
`rom` example directly; it is a disposable VM's PID 1.

## Results and falsifiers

[Protocol](protocol.md). The first 246 paired checks per ROM did not prove
that each arm caused the state transition. A second counterexample was
`ifstatus '*'`: the reference lets ubus list expand the selector, then
acts on the literal name. Equality against a single returned object
incorrectly rejected the call before the method. The native code now uses
nonempty lookup results. Both wildcard and empty-operand checks are in
the replay. In the final private CI run:

* Rust 1.100.1, huacnlee/cargo 0.103.0-1, non-root x86-64 Linux. Formatting
  and Clippy, 6 host and 3 AArch64 unit tests under qemu-user. Native
  static musl ELF **462,928 B**,
  `fd29fdeb71cf1c64d1cfa553f7979f8adbbabac8b725741b7583dd303aced7bf`.
  This identifies that run, not a reproducible release artifact.
* The isolated TCG guest has no NIC, drive, host mount or device passthrough.
  Synthetic loopback only. Real BusyBox, ubusd, procd, rpcd and netifd from
  each ROM. H and V each **250/250** paired checks (226 IP, 4 DHCP, 6
  no-bus, 14 live-bus). Compare exit and both streams; remove only uptime
  digits. Eight independent up/down readbacks per image, each followed by
  the inverse operation and an opposite-state assertion. Then replace
  all six aliases **in RAM** and exercise them through their actual paths.
  Turning off the VM discards the changes. No active firewall in the guest.
* Matched full-root SquashFS xz 256 KiB, timestamps fixed, no padding, no
  xattrs, no APK database edits. Both baseline and replacement recreated
  twice and their hashes compared within each pair. The middle arm merely
  adds the one candidate ELF, not a working backup selector.

| Bytes | Reconstructed baseline | Keep originals + ELF | Replace 6 paths | Delta |
|---|---:|---:|---:|---:|
| H | 5,081,398 | 5,267,790 | 5,266,530 | +185,132 |
| V | 10,311,416 | 10,497,824 | 10,496,644 | +185,228 |

The standalone ELF costs real space. It does not by itself justify a
default switch. These are matched reconstructions, not the original
compressed image sizes, a speedup, or evidence of live WAN continuity.
The next physical gate, only after an independently authorized, recoverable
image exists, is a matched isolated LAN lease acquisition/renewal and
down/up cycle, observing route, DNS, a continuous TCP stream and CPU/RSS.
Reject any extra interruption or stale lease; restore the known-good
independent image under the recovery runbook. No such test was run.

The command contract is for the pinned profile's ordinary interface names
and UTF-8 CLI. Invalid argument encodings are rejected, names are sent as
typed fields (not interpolated into JSON), and decimal values larger than
u32 cannot wrap. See [decision](../../decisions/0048-native-system.md).
