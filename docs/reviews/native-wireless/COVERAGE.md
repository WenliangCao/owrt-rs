# Wireless verification coverage

The denominator matters. The [release ledger](data/trace.csv) counts
**entries into named bodies**, not branches, paths through those bodies
or all states of the radio. The [Rust ledger](data/native.csv) is a
different instrument on different sources. The two percentages are
not comparable.

## Release → Rust correspondence

Inputs are from the pinned 25.12.6 Filogic v0.4.1 files, executed with
the actual AArch64 ucode or BusyBox ash under user-mode QEMU. The original
`mac80211.sh` is ucode despite its extension. Test adapters replace the
filesystem, command execution, nl80211/rtnl, UCI/board environment and
ubus peers, not the upstream render logic. All data are synthetic.

| Boundary examined | Executed comparison | Remaining limits |
|---|---|---|
| `mac80211.sh`, `wifi/common.uc`, `wifi/netifd.uc` → `wifi/{mod,model,runtime}.rs` | [128 setup traces](data/cases.csv), four teardown inputs, reset/no-reset, bridge selection, repeated prior token, ordered wpad calls, ifnames, process watches, tuning attributes and cleanup data | No live wpad or driver. Effects are compared per ordered channel; these tests do not establish an ordering of real kernel callbacks versus service exit. |
| `wireless.wifi-*.json`, `wifi/validate.uc` → `wifi/schema.rs` and `wireless.rs` | All four dump projections and ordered validation rules. [452 properties](data/properties.csv): 2,181 probes including four empty objects, 103 expected throws. Numeric, boolean, string, enum, alias, default and array behavior | 452/452 means a probe for each name, **not** that all values, cross-products or consumers ran. |
| `wifi/{hostapd,iface,ap,supplicant}.uc` → `wifi/{radio,model,auth,ap,sta}.rs` | AP, multiple BSS, VLAN, station keys, AP + STA, WDS, EAP, FT, OWE, SAE, transition, interworking, mesh, IBSS, monitor, 2/5/6/60 GHz and width variants. 338 matched file outputs plus the four explicit differences below. [64 additional capability controls](data/overrides.csv) independent of the frozen workload. | The fake wpad accepts fixture calls and reports synthetic PIDs. A matching config is not proof of association, isolation or roaming. |
| `wifi/utils.uc`, `hostap/{common,wdev}.uc` → `wifi/{phy,wdev}.rs` | 24 paired PHY selection cases, 1,920 MAC derivations, 24 wdev state/command traces. Active/down ownership, orphan intent, stale journal, mask, monitor, mesh and IBSS, reset. | FullMAC remains external. An interrupted kernel command is not equivalent to an in-process error before dispatch. |
| `/sbin/wifi`, `hostap/wifi-detect.uc`, `lib/wifi/mac80211.uc` → `wifi/{cli,detect}.rs` | 26 ash dispatches, including empty selectors and `isup`; eight discovery/UCI transactions. Cold boot with no PHY vs partial inventory is tested separately. | Synthetic topology and effects, not hotplug timing, driver startup or actual configuration writes on flash. |
| rpcd iwinfo `netlink.rs` / `nl80211.rs` → `platform/genl.rs` | Every strict prefix of test band data vs the policy-free table, both frequency and PCI projection dialects. Independent wire constructor checks all three changed tx power, frequency and mode callbacks, reserved HE/EHT byte and split partial overwrite. | No real family discovery, multicast events, real split dump or regulatory database. The retained wpad, iwinfo ucode and driver are not Rust implementations here. |
| Candidate selection, trial and recovery | Core recipe dispatch, rejection of invalid options, owner/hash and manifest checks, ordered WAN + wireless combinations and legacy sets. See [reproduction](REPRODUCE.md). | The offline packager exercises synthetic candidate metadata and the released package DB, not a fully qualified signed image or on-device reinstall. |

### Two routes to the same oracle

1. Direct structured inputs from [check.py](../../../tools/wireless/check.py)
   go into the release interpreter and the native test decoder. 124
   matching setups, 4 deliberate rejections. Compare the bytes and set
   of generated files and the ordered arguments within each effect
   family; translate the external iw arguments into attribute bytes
   independently of the production encoder.
2. [uci.py](../../../tools/wireless/uci.py) writes textual UCI and calls
   the **pre-rewrite** reader and serializer at `6254af6a`. Check the
   external document byte-for-byte before applying fixture bridge
   choices, then compare the resolved object and invoke the same release
   oracle for that input. This avoids trusting the test decoder to
   represent what netifd actually emits.

The cohorts are paired, **not** 256 independent workloads. Of their 128
release outputs, 105 are identical, 14 differ solely in the country
obtained from the synthetic status context, and nine lose an explicit
`disable_pmksa_caching=0` that the old driver dump did not project.
[receipts.py](../../../tools/wireless/receipts.py) requires exactly the
explained edit and identical other files and calls, not just equal totals.
The accepted direct inputs explicitly set 29/151 device, 83/288 interface,
3/4 station and 2/9 VLAN property names. The UCI route sets 29, 84, 4 and
3 respectively. Default and capability-only probes are separate.

### A second screen: one option at a time

The [supplemental ledger](data/sweep.csv) is separate from the frozen
workloads. [sweep.py](../../../tools/wireless/sweep.py) enumerates all
452 schema names. It assigns a sample to each on a single AP or, for
station/VLAN options, a transition-AP fixture. A given sample can be a
default or inactive in that mode. This is a render-path probe, **not**
a claim that every option changed a generated file or is supported in
every mode.

* 450 names reach the direct renderer. Two owner-supplied credential file
  options select the complete external transaction; the preflight unit
  test checks both. Twelve additional HE combinations exercise string
  zero, a nonzero pair and empty strings across 2.4, 5 and 6 GHz.
* The 462 direct renders and their textual counterparts are paired.
  Of the 462 pairs, 455 produce identical oracle effects. Two omit an
  interface only after the baseline UCI reader honors a disabled radio
  or BSS; the direct driver fixture still has an interface. One omits
  empty HE options in the 2.4 GHz UCI route, while the direct renderer
  writes both empty assignments. The ledger asserts these exact cases.
* The four remaining dump names have a **validator suffix**:
  `password:wpakey`, `port:port`, `server:host`, `ssid:string`. Literal
  UCI keys containing the colon produce no loaded radio in either reader.
  Four additional positive controls use the real names before the colon
  and require that the old projector forwards them. This accounts for
  all 466 textual inputs (462 rendered, 4 expected parse rejections).
* Both Rust targets (host and SDK/QEMU) matched the corresponding release
  results. There were 3,710 additional single-step interruptions in the
  direct cohort and 3,706 in the textual one, not independent defect
  classes. Each digest binds synthetic input and oracle effects; for the
  textual cohort it also binds the UCI document and old projection.

### Counterexamples and bounded checks

* **Intentional departures:** `adhoc-secured`, `mesh-secured`,
  `sta-compat` and `sta-mixed-eap` reach direct joins without protected
  keys or `key_mgmt=NONE` on this fixture. The test verifies both the
  original output and the native rejection before UP, not a generic
  failure. Six release artifacts in those four cases are not claimed
  as matching. See [0039](../../decisions/0039-native-wireless.md).
* **Corrected during review:** the initial 128 traces did not turn off
  individual VHT SU roles. Against the 64 extra cases, the renderer at
  `02b1e34a` failed 12: three of the four policy pairs on each of VHT80,
  HE80, HE160, EHT160. It emitted a sounding or antenna dimension without
  the corresponding role. The fix consumes the actual advertised bitmap.
  All 64 now match, including the other 46 boolean settings and two
  explicit user limits. The finite Rust check covers 4 hardware × 4
  policy × 16 encoded dimension × 4 paired limit combinations = 1,024.
  It is not a proof over all PHY attributes.
* **Corrected during the additional screen:** 5 GHz HE80, channel 36,
  emitted `he_oper_chwidth=1` instead of an explicit `2`, or center
  `42` instead of an explicit `50`. The two fields now fall back
  independently and preserve string `"0"`. On 6 GHz EHT320 the calculated
  compatibility half takes precedence, as in the pinned handler.
* The direct 128 traces interrupt each visible reset/apply effect once
  (987 positions across accepted trials); the 64 extra controls add
  512. The UCI route has another 987 positions, **not** a further
  independent failure class. Require interruption and an independent
  retry with retained files to reproduce the uninterrupted state and
  watched processes. No crash-consistency claim for multi-file writes.
* Host mutation controls cover file bytes, PID, ifname, wpad argument,
  tuning, UP, wdev iftype, CLI stderr, validator field, detector edit,
  teardown target, MAC output and the original UCI channel. A compile
  error or zero selected tests does not count as a detection.
* Additional Rust tests cover all 65,536 input channel numbers for the
  bounded EHT320 half-selection property, 24 lifecycle/expiry/cancellation
  combinations, duplicate option policy, late success, partial writes,
  and a real transient worker for empty teardown and pre-effect fallback.
  The existing listener-backed retry test also drives the owner's helper
  and expiry paths in feature-on CI. Its named Unix listener is unavailable
  in this restricted lab; do not infer it ran from `wifi::` passing.

The four ordinary filtered suites also passed under the AArch64 SDK and
QEMU (3 generic netlink, 25 rpcd iwinfo, 19 external wireless and 15 native
wireless). The separate, ignored input-dependent test is counted above,
not among those 62. The default and all-feature netifd tests both exited
successfully in [host run 49180976181](https://github.com/WenliangCao/owrt-rs/actions/runs/49180976181)
on the HE production change and measurement plan, before these additional
test-only changes.

## Entry ledgers

* [trace.py](../../../tools/wireless/trace.py) counts 146 named bodies
  identified in the 14 specified release shell/ucode files. With the
  64 capability controls, **146/146**, 228,782 entries, all ten JSON
  files byte-identical after instrumentation. The later option sweep
  runs outside this instrumentation. Top-level code, unnamed
  callbacks and dependencies outside the selection are not denominators.
* [native_trace.py](../../../tools/wireless/native_trace.py) inserts
  once-only markers into a disposable host checkout. Across `genl::`,
  `iwinfo::`, `wireless::` and `wifi::` (including the release oracle),
  **234/323** selected named, non-const Rust bodies entered. Group counts
  29, 18, 45, 195 overlap. The ledger records every zero. In particular
  all 29 selected daemon-main methods and five rpcd socket-owner methods
  were not observed in this run. The separate listener-backed test,
  AArch64 applet, SDK and CI executions are not merged into this number.
  A method hit is never a substitute for observing its failure paths.

[Hardware and service qualifications](HARDWARE.md) remain independent
release gates. No physical router access or firmware deployment.
