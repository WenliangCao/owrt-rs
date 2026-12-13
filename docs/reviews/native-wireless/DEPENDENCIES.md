# Dependency elimination ledger

Scope: **the selected native SoftMAC path**, not every installation with a Rust
netifd. Compare the [contract](../../decisions/0039-native-wireless.md), the
[measured work](MEASUREMENTS.md), [solver records](data/packages.csv) and
[call sites](data/callers.csv). Names below are installed names, not guesses
from package descriptions.

## Execution paths

| Boundary | Bypassed on native | Retained for a reason |
|---|---|---|
| netifd → mac80211 | Full JSON formatter/parse/edit/deep-copy/formatter cycle, config in argv, executing the ucode `mac80211.sh`, per-handler `dump` at discovery and returning to netifd over ubus. Share one immutable typed projection, including bridge decisions, with the owner. | An external handler still gets its own script directory, original arguments, positional VIF/VLAN/STA keys and named device data on setup and teardown. Dynamic leaf options remain typed; this is not the removal of all JSON. |
| handler → system | `wifi.validate`, `wifi.iface`, `wifi.hostapd`, `wifi.ap`, `wifi.supplicant`, `wifi.netifd` and `wifi.common`; ucode MAC subprocess, wdev dispatcher and separate iw antenna/distance/txpower/frag/RTS commands. MAC and radio work stays local. | Actual nl80211 and rtnetlink effects; a capability read before admission and another after tuning; volatile wdev records; a mesh capability probe, and individual iw frequency/join operations on direct links. Optional tuning stays best effort. |
| handler → wpad | No replacement of association, authentication or incremental BSS state. Status country and callbacks are intra-process on the native side. | Hostapd and supplicant `config_set` and their config files, PID watches, and the optional address reservation query. Existing wpad internal ucode, hostap/common.uc, the kernel interfaces and service-specific credentials remain authoritative. |
| `/sbin/wifi` | Default shell dispatch, sourcing functions + jshn, individual ubus CLI children and JSON argument round trips; `wifi config` no longer needs touch/ucode detector/ucode defaults/UCI batch pipeline. | Command still starts a separate process and issues caller RPCs. The shell body is intact, and external driver hooks select the whole original command. The new selector is the shebang of the original script; no new ELF or daemon. |
| Wireless queries | One reusable generic netlink transport and typed capability views instead of two. Hostap and iwinfo path/channel dialects remain distinct. | rpcd's iwinfo object, its CLI-compatible methods and diagnostic entry use this code. The interactive `/usr/bin/iwinfo` is itself ucode importing `wifi.utils` and `iwinfo`. `iwinfo nl80211 phyname` is a read-only UCI selector, **not** permission to rename a PHY. No installed static caller justifies another privileged CLI dispatcher. |
| Build and rescue | No change to the C fallback set, WAN applets or default recipe. | Enabled images carry the original /sbin/wifi, ordered restore manifest, recovery script, and full native profile. The native marker is not a package-removal switch. |

## Packages and dynamic code

[dependencies.py](../../../tools/wireless/dependencies.py) checks the released
files/links against the #23 inventory, compares package identities with an
isolated APK database, then simulates removal independently, with no network
and no scripts. The 1,151 release paths and 165 installed APKs are a finite
consumer set. Text references and ELF NEEDED edges complement the solver;
computed paths, optional user packages and third-party scripts cannot be ruled
out by a missing lexical match. Payload bytes are the inventory's raw bytes,
**not** marginal compressed space.

| Installed package | Raw B | Why retained even with native control |
|---|---:|---|
| wifi-scripts | 282,188 | Required by kmod-cfg80211; still owns the schemas, /sbin/wifi, original handler, /lib/netifd/wireless.uc, discovery hotplug and hostap/common.uc imported by both wpad services. The netifd-side and wpad-side `hostapd.uc` are not the same file. |
| ucode-mod-digest | 36,898 | wifi-scripts declares it; `wifi/ap.uc` imports it. Native generation reuses the existing Rust digest. An unused module on one path is not a safe deletion on recovery. |
| iw | 135,984 | kmod-cfg80211 plus direct joins/frequency and external/legacy handlers. |
| libiwinfo20230701 | 65,620 | LuCI Status and rpcd-mod-iwinfo; the C plugin still links it even if the Rust object services current calls. |
| rpcd-mod-iwinfo | 20,706 | LuCI Network/Status and the C rpcd fallback. |
| ucode-mod-nl80211 | 61,468 | Explicit wpad-mbedtls and wifi-scripts consumers. |
| ucode-mod-rtnl | 73,754 | Same; retaining only the netifd path would not cover wpad. |
| ucode | 16,389 | Interpreter only, excluding libraries. Firmware, LuCI, fw4, wpad, netifd and other package consumers remain. |

**Removable: 0/8. Removed: 0/8. Removal verified: 0/8.** All eight simulations
report a remaining consumer. No verified Rust-only candidate exists under the
retained wpad and external fallback contract. Forcing APK, manually deleting
modules, or treating a disabled rescue path as such a build would change the
experiment. A package split could isolate policy files from shared schemas
and wpad helpers, but would still have to provide a separately qualified
recovery payload and compatible package reinstall. That is not this PR.

## New costs and ownership

* No new Rust dependency, lockfile, FFI, unsafe block, system library, network
  listener, resident daemon or privilege grant. The existing platform, UCI and
  ubus crates carry the shared capabilities. Rust code is still statically
  linked into separate consumers; factoring out a module is not a DSO saving.
* One immutable generation per retained radio instead of an owned handler
  JSON tree. One active handler slot across radios. A native job gets a
  transient worker and stack, a bounded event channel, Unix wake pair, private
  timed generic netlink transport (64 KiB receive TLS) and a private ubus
  connection on demand. A direct-link reconciliation can have its own netlink
  socket in addition to the job. No cross-daemon caches or shared sockets.
* CPU is not free: profile rereads and fingerprinting, schema initialization,
  capability probes, explicit state validation, link inventory, command
  supervision, rotated files and the journal are included work. File and
  multipart caps are per-operation, not a whole-daemon memory proof. The
  worker is gone after an operation; allocator and stack caches need not
  return every page to the OS. Unchanged bytes can avoid rewriting generated
  files, but no flash-wear, device PSS or power benefit was measured.
* [Measurements](MEASUREMENTS.md) separate allocation volume from resident
  memory, handler-only diagnostics from kernel/wpad work, and binary bytes
  from a controlled whole-tree recompression. No absolute host CPU figures
  are attributed to AX3000T and no two work counters are added as independent
  time savings.
