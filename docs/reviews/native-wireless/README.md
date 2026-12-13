# Native wireless control in netifd

**Opt-in. Not a release or device qualification.** This changes the
netifd side of the AX3000T OpenWrt 25.12.6 wireless stack. It does not
replace the access point, supplicant, firmware, drivers or their internal
ucode. The public image recipe does not select this mode.

**Decision:** retain the feature as an explicit build choice. The
enabled image proxy grows by 147,216 bytes, and the final diagnostic
render CPU trial does not clear its noise gate. The evidence supports
less copying, fewer external operations and fewer allocations in the
projection, not a proven whole-device speedup or a smaller firmware.

Start with [decision 0039](../../decisions/0039-native-wireless.md)
and [the wireless API](../../contracts/netifd.md#5-networkwirelessp6).
The evidence has four different scopes:

* [Coverage and counterexamples](COVERAGE.md): what actually ran, what
  the test adapters replaced, and which outputs intentionally differ.
* [Measurements](MEASUREMENTS.md): separate flags for the projection,
  renderer, emulator, packaging controls and remaining unknowns.
* [Dependency elimination ledger](DEPENDENCIES.md): execution paths
  bypassed versus packages still required. **No APK removal claim.**
* [Reproduction](REPRODUCE.md) and [remaining qualification](HARDWARE.md):
  offline, pinned inputs versus tests that need a separate environment.

## Why the boundaries are here

The comparison branch begins at `6254af6a83417186080ee5703ff1077645548ad6`.
The historical [#23 inventory](../rewrite-discovery/data/) is a released
v0.4.1 userspace, **not** the code revision used for the Rust baseline.
The [#24](https://github.com/WenliangCao/owrt-rs/pull/24) runtime and
[#25](https://github.com/WenliangCao/owrt-rs/pull/25) kernel work do not
measure this change. In particular a reduction in steady-state beacon
processing from [#26](https://github.com/WenliangCao/owrt-rs/pull/26)
cannot be credited to a control handler that does not run at idle.
[#27](https://github.com/WenliangCao/owrt-rs/pull/27) likewise does not
make leaf instruction counts end-to-end evidence. The reusable part of
[#28](https://github.com/WenliangCao/owrt-rs/pull/28) through
[#31](https://github.com/WenliangCao/owrt-rs/pull/31) is eliminating
intermediate work and qualifying **actual** image boundaries. Keep the
[WAN applet](../wan-dhcp-events/) and both DHCP clients independent.

```text
UCI + driver schema -> one immutable Generation (VIFs, VLANs, STAs, bridges)
  |-> external ABI: serialize only here -> original script + notify protocol
  '-> supported mac80211: worker + private sockets
        -> resolve physical target, validate, render, reconcile
        -> existing wpad configuration API + direct-link effects
        -> typed cleanup stamp / result through a one-slot mailbox
           -> owner loop commits link names, watches and UP
```

* [The owner](../../../components/netifd/src/main.rs) still knows the
  setup/retry/teardown sequence. [The projection](../../../components/netifd/src/wireless.rs)
  is shared by the default and optional paths. No change to a radio
  requires no new setup; this was already true. Explicit CLI `up` and
  `reload` still have their full upstream effects.
* [The worker](../../../components/netifd/src/wifi/runtime.rs) does not
  dispatch a callback to its own ubus object, wait for an owner-managed
  helper on the daemon thread or perform late fallback after changing a
  radio. Cleanup data is accepted from a timed-out generation but its UP
  is not. Declaring a role and publishing its subordinate fields are one
  decision, not separate checks on hardware support and policy.
* The [wireless CLI](../../../components/netifd/src/wifi/cli.rs) and
  [detector](../../../components/netifd/src/wifi/detect.rs) run in a
  separate invocation of the selected ELF. One program file does not
  mean one execution context. Driver hooks, unsupported profiles, custom
  credentials and the special MLO handler keep the existing dispatch
  where applicable. See decision 0039 for the exact selection points.
* The [shared platform code](../../../components/platform/src/genl.rs)
  owns the generic netlink transport, UAPI constants, borrowed band
  capabilities, path and channel dialects. No dependency from netifd
  on the rpcd daemon. No attempt to parse wireless schema expressions
  with the incompatible `libvalidate` grammar.

## Candidate assembly, selection and recovery

These are build/review instructions. No device action is part of this PR.

1. For a diagnostic ELF, use the repository's pinned SDK and
   `tools/cargo.sh build --locked --release --bins --features wireless-native --manifest-path components/netifd/Cargo.toml`.
   A feature-on executable by itself is **not** a qualified or selected
   installation. Stock script fingerprints do not opt a daemon in.
2. In a separate reviewed candidate build, use
   `OPENWRT_VERSION=25.12.6 OWRT_CORE_INCLUDE_ODHCPD=1 OWRT_WIRELESS_NATIVE=1 sh tools/ci_build_core.sh "$work"`.
   Keep the [native-eleven recipe](../../../packaging/image/native-25.12.6.json)
   intact. Give a candidate copy a **distinct version** and a top-level
   `"wireless_control":"netifd-v1"`. For a combined candidate also use
   `OWRT_WAN_EVENTS=1` and `"wan_events":"netifd-v1"`. Bind every required
   non-DNS reference ELF hash independently, including the corresponding
   netifd. Keep the DNS gate. Never copy a lab hash into release acceptance.
3. Pass the reviewed spec via `OWRT_NATIVE_SPEC` to
   [ci_integrate_image.sh](../../../tools/ci_integrate_image.sh) and the
   matching `--spec` to `native-apk-fixtures`. The
   [stager](../../../tools/owrt-tools/src/native_image/wan.rs) checks
   [25 pinned inputs](../../../tools/wireless/profile.sha256), the script
   owner and mode, interpreter marker, and source and output digests.
   Only `/sbin/wifi`'s first line changes to `#!/sbin/netifd --wifi`.
   Keep the encoded integration map, exact original and manifest together.
   Run `native-trial-prepare`, the full image checks, `native-image-check`
   with APK and image inputs and `native-package-reinstall-selftest` before
   device qualification. The lab's staging fixture is not these gates.
4. With a working matching interpreter, the presence of
   `/etc/owrt-wireless-stock` selects the original command and subsequent
   external setups. Quiesce in-flight operations before switching or
   editing the profile. A native teardown remains native; a change to the
   profile/discovery set requires a fresh discovery (restart netifd).
   The stock command runs via `/bin/sh` with its original body, not by
   recursively evaluating the new shebang. The marker cannot rescue an
   ELF that fails to start.
5. The [full stock restore](../../../packaging/image/owrt-recover-c)
   validates a 14-row set for wireless alone or 16 rows for wireless
   plus the WAN pair. Optional WAN callbacks come first, then the
   complete original `/usr/libexec/owrt-stock/sbin/wifi`, **then** the
   original programs including C netifd. Earlier 12/13/15-row layouts
   remain valid only with their corresponding manifests. Never combine
   an applet shebang with a non-applet interpreter.
