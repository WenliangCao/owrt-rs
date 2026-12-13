# Remaining qualification gates

**Not performed; no authorization to run on a router.** Stock U-Boot on this
device does not provide an automatic rollback guarantee. Follow the
[release](../../RELEASE.md) and [AX3000T recovery](../../RUNBOOK_AX3000T_RECOVERY.md)
procedures. Require separate approval, a verified recovery route independent
of both radios, a rehearsed known-good image, and a way to restore the
configuration. Never test the nonfunctional compression control on a device.

## Before hardware

1. Build independent release-candidate ELFs from the reviewed source and bind
   their reference hashes in a distinct native-eleven spec. Verify profile,
   APK owners, repeat builds, image, target package reinstall and matching
   restore metadata. Do not waive the gates or substitute lab checksums.
2. Exercise an isolated service environment with a real ubus and compatible
   hostapd/supplicant pair. Cover delayed service registration, wpad restart,
   missing PID, timeout, cancellation in each stage, late callback, concurrent
   down and corrected reload, and stock path handover. Verify ownership and
   no duplicate AP/STA/direct devices after recovery.
3. On a suitable test host with authorized kernel wireless simulation, compare
   all legal combinations it supports (including regulatory behavior), staged
   file permissions, real dumps, ACKs and non-ACKs. Neither userspace QEMU nor
   synthetic attribute buffers are such an environment.

## Only on a separately authorized test device

* Use matched OpenWrt 25.12.6 Filogic builds. Alternate stock and candidate
  on the same board, preserving regulatory settings, firmware, channel,
  power, BSS/security policy, load, client placement, DFS conditions and
  thermal state. Include A/A noise controls, failed trials and run order.
  Keep radio and BSS identifiers, credentials, clients and network data private.
* Verify cold boot before and after the driver appears, concurrent hotplug,
  both radios and the board path/index split, defaults on a blank config,
  no changes to an existing config, rfkill and recovery after missing PHY.
* Exercise supported AP, mixed AP/STA, guest network, applicable VLANs, key
  changes, roaming, multicast, direct-link modes and mesh if supported.
  Confirm association **and useful connectivity**, DHCP, IPv6, firewall
  isolation, DNS and LuCI views. Distinguish readiness from beacon, client
  association and first successful packet. Verify enabled credentials, channel,
  country, antenna, transmit power and DFS on the actual driver.
* Keep sessions on the unaffected radio and sibling BSS during idempotent
  network reload, one-BSS change, channel change, concurrent reconfigurations
  and a wpad restart. Count disconnects, retries and errors, and measure
  affected and unaffected latency separately. `wifi up` and
  `network.reload` are different workloads.
* Exercise both rollback levels: marker-based whole-transaction fallback
  after quiescence and, independently, ordered restore of interpreter scripts
  before replacing netifd. Verify new and old daemon/CLI pairs across reboot
  and package reinstall. Record actual manifest identities, not private files.

Report distributions (including first-run, median and tails, sample counts,
failures and noise) of availability, reconnection, CPU time, forks/execs,
wakes, netifd and system RSS/PSS/high-water memory, loaded modules,
filesystem writes, compressed firmware and free overlay. Repeat long enough
to expose retained-worker growth and monitor both radios and the WAN.
Abort qualification on any lost recovery path, stuck transaction, credential
change, broken association/roaming/isolation, unexpected disruption, resource
exhaustion or regulatory change. A speed gain never overrides these checks.
