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

[Protocol](protocol.md). The first isolated Filogic SDK build (noncanonical,
source before pruning the unused manifest edges) produced a 462,928-byte
static AArch64 candidate, SHA-256
`d3726766ba6a460383072d4ccefdff56cbd07a9c6e86ecdcce567314d4f93bb2`.
On H and V independently, under the 25.12.6 armsr kernel in a RAM-only VM:
230 address/DHCP pairs and 16 network pairs each, 246/246 per root.
The latter used the real ubusd and netifd of the respective image. Compare
exit status and both output streams, normalising only the uptime field.
Missing bus, missing object, loopback and -a are distinct. Read back
loopback after each pair of down/up transitions. This does not demonstrate
individual traffic continuity; a second invocation can mask an earlier
failure, so separate state readback for each arm is required before promotion.
The stock VM had no active firewall. No access to radio, flash or real WAN.
No latency, size saving or speedup claim.

The command contract is for the pinned profile's ordinary interface names
and UTF-8 CLI. Invalid argument encodings are rejected, names are sent as
typed fields (not interpolated into JSON), and decimal values larger than
u32 cannot wrap. See [decision](../../decisions/0048-native-system.md).
