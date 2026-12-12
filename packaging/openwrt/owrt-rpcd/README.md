# owrt-rpcd

> **Build intermediate.** The released image does not install this package or its
> switch: `owrt-control-plane` places the program at its standard path (see
> [docs/RELEASE.md](../../../docs/RELEASE.md)). The switch, `boot-enable` and bind
> mounts below belong to the retired layered deployment (decision 0022).

Rust `rpcd-rs` serves every rpcd object: `session`, `uci`, `rc`, `file`, `luci`,
`iwinfo`, `luci-rpc`, `rpc-sys` and `network.rrdns` (contracts C5, C7, C8;
decisions 0013 and 0014). The C rpcd no longer runs.

Installation is inert. `owrt-rpcd-switch`:

- `enable`: starts the `owrt-rpcd` procd service (which bind-mounts a copy of
  `/usr/lib/rpcd` without `file.so`/`ucode.so` over `/usr/lib/rpcd` and runs
  `rpcd-rs`), restarts rpcd so it loads the trimmed plugin set, verifies the
  objects answer, otherwise reverts.
- `disable`: stops `rpcd-rs`, unmounts, restarts rpcd with its original plugins
  (sha256 pinned).
- `boot-enable on|off|status`: whether `/etc/init.d/owrt-rpcd` (S11, before
  S12 rpcd) applies the mount at boot.

Offline evidence: 63 `file`/`luci` requests answered identically to the
original plugins in the exact-rootfs sandbox (`tools/r13_rpcd_check.py`).
