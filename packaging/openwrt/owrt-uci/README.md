# owrt-uci

> **Build intermediate.** The released image does not install this package or its
> switch: `owrt-control-plane` places the program at its standard path (see
> [docs/RELEASE.md](../../../docs/RELEASE.md)). The switch, `boot-enable` and bind
> mounts below belong to the retired layered deployment (decision 0022).

Rust replacement for `/sbin/uci` (contract [C6](../../../docs/contracts/uci.md), decision
[0012](../../../docs/decisions/0012-uci-library-and-cli-in-rust.md)). Installs `/usr/sbin/uci-rs`,
`/usr/sbin/owrt-uci-switch` and `/etc/init.d/owrt-uci`; installation changes nothing until
`owrt-uci-switch enable`.

- `owrt-uci-switch gate` — read-only: `export`, `show`, `changes` for every package must be
  byte-identical between `/sbin/uci` and `uci-rs`, with `/tmp/.uci` untouched.
- `enable` — verifies the original's sha256, runs the gate, bind-mounts `uci-rs` over `/sbin/uci`.
- `disable` — unmounts; the original binary was never modified.
- `boot-enable on|off|status` — flag file `/etc/owrt-uci.boot-enable`; the S00 init script
  re-applies the mount before the first init script that calls `uci`.

`libuci.so` stays for its remaining C users (ucode, iwinfo, ujail); both
implementations share `/etc/config`, `/tmp/.uci` and `/var/state`.
