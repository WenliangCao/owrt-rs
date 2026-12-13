# WAN callback coverage ledger

Scope: both 25.12.6 scripts as shipped in AX3000T v0.4.1, the callback
contract of their callers, the reached shell helpers, the native replacements
and their direct integration surfaces. Not an audit of DHCP packet handling,
all of netifd or the Linux kernel. **Read** means inspected, **diff** means
compared at the boundary, **model** means exhaustively enumerated in the
specified finite domain. These are not line coverage percentages.

## Oracle and inputs

* **Read**: `/lib/netifd/proto/dhcp.sh`: `proto_dhcp_init_config`,
  `proto_dhcp_add_sendopts`, `proto_dhcp_get_default_clientid`,
  `proto_dhcp_setup`, `proto_dhcp_renew`, `proto_dhcp_teardown`. The DHCPv6
  counterpart adds `proto_dhcpv6_get_default_duid`, `proto_dhcpv6_add_prefix`
  and corresponding config, sendopts, setup, renew and teardown functions.
  `proto_export` → `proto_run_command` names the consumer and inherited
  configuration. Renew/teardown signals, DUID/client ID, send options,
  timing and process replacement remain outside the callback.
* **Read**: BusyBox 1.37.0 `networking/udhcp/dhcpc.c`, option-to-environment
  conversion and `d4_run_script`; odhcp6c `10a52220`, `src/script.c`:
  `script_init`, `script_call`, reaping/delay and action replacement,
  `ipv6_to_env`, `fqdn_to_env`, `string_to_env`, `bin_to_env`,
  `entry_to_env`, `search_to_env`, `int_to_env`, `s46_to_env`, hex fields.
  Producers may omit expired RA rows or entire groups. Do not synthesise
  missing rows. Keep zero-valid PD/route rows if delivered.
* **Diff**: `producer` once per family, static envelopes supplied by the
  concurrent protocol lanes. [IPv4 export](../../../tools/wan-events/v4-producer.env)
  matches [the #29 producer fixture](https://github.com/WenliangCao/owrt-rs/blob/3db0c9a4fd55638b21e9d4c6a378433bfb23bb8e/components/udhcpc/src/wan.env)
  (Git blob `32b49bfe159cad634a4715948fb2b87575de1184`). It includes
  opt4, DHCP server, both route extensions, 6rd, two routers, an
  unsigned timezone and BOOTP extras. Add the inherited logical name, zone,
  6rd selection and a custom route. IPv6 in
  [extras](../../../tools/wan-events/replay.py) includes T1/T2, class,
  excluded prefix, tombstone, RA default, absent offers and unknown OPTION.
  The four delayed exports are asserted by the sibling
  [producer_contract](https://github.com/WenliangCao/owrt-rs/blob/e439fcfce1ba43372e85d46cbb403519ec0f3a0a/components/odhcp6c/src/event.rs#L544).
  Neither producer code nor packet exchange is run here. The callbacks own
  no client path or shared mutable state.

## Direct execution paths

Each named case is in [replay.csv](replay.csv). The 47 #28 inputs are
replayed first, followed by 63 additional cases. 35 v4 and 75 v6 transactions:
28 and 68 handled by the Rust entrance (including the two missing-action
errors), 7 and 7 **intentionally** executing stock. Both selected paths must
agree with the release result on both host and AArch64 at the recorded
boundary. Shell helper names below refer to the unmodified release source.

| Path examined | Production implementation | Evidence and limitations |
|---|---|---|
| Entry: script positional arguments, both action switches, fall-through, nonempty hook tail | `main.rs::main`; `mod.rs`: `Family::{script,from_path}`, `Device::parse`, `name_token`, `Env::{admit,get,words}`, `split`, `Plan::{prepare,commit}`; `runtime.rs::run` | **Diff**: bound, renew, deconfig, nak, leasefail, started, stopped, unbound, informed, rebound, updated, gated ra-updated, unknown and missing actions. Host shebang and explicit guest applet argv. Invalid device rejects, config overrides/unsupported dialects go to stock before down. See faults and admission model. |
| `proto_init_update`, `proto_add_data`, `proto_close_data`, `proto_close_nested`, `proto_send_update`, `_proto_notify` | `mod.rs`: `down`, `up`, `put_string`, `integer`, `strings`, `Call::target`; `runtime.rs::send` and `System::publish` | **Diff**: method/path, invocation order, omitted versus empty fields, arrays, nested values, signed int32/int64 transitions, exact blob payload. The separate socket-pair check below covers framing, not a live service. |
| `dhcp.script`: `setup_interface`, `ipcalc` and `ipcalc.sh` reachability, `set_classless_routes`, `deconfig_interface`; `proto_add_ipv4_{address,route}`, `_proto_push_ipv4_addr`, `_proto_push_route` | `v4.rs`: `Lease::{parse,routes}`, `prefix_mask`, `destination`, `setup`; `mod.rs::Routes::{new,add,finish}` | **Diff + model**: mask0/1/8/24/30/31/32, on/off-link gateway, host before default, custom per-router copies, option 121 before 249, separate caps and orphan pair, subnet default, missing mask. stdout/stderr exception in [0036](../../decisions/0036-wan-dhcp-events.md). |
| v4 data block and 6rd after link; `proto_add_dns_server`, `proto_add_dns_search`, `_proto_push_array`, `_proto_push_string` | `v4.rs::setup`, `System::deprecated`, `dynamic.rs::Tunnel::{six_rd,message}` | **Diff**: legacy-time, signed-width, 6rd default/custom/off/inherit and producer; exact data order, first relay, MTU string, zone precedence and optional delegate. Declined-before-up has no prior native publish. |
| `dhcpv6.script`: `teardown_interface`, `setup_interface` ND block | `v6.rs`: `Knob::path`, `Nd::{parse,apply}`; `runtime.rs`: `sysctl`, `System::{hop_limit,write}` | **Diff + model**: nd/nd-zero/nd-threshold, missing node per knob; syscall destination and final file bytes on private regular files. Logged effect order before link, single-write handling. No procfs or real neighbour state. |
| DHCP + RA DNS/domain/address merge, prefix/IAID, user prefixes, address timers, `network_generate_iface_iaid`, `proto_add_ipv6_{address,prefix}` and `_proto_push_ipv6_addr` | `v6.rs`: `Cidr::parse`, `Lease::parse`, `publish_prefix`, `merge`, `add_address`, `setup`; existing `owrt_ubus::digest::md5` | **Diff**: merge, merge-text, class, other-class, class-excl, producer, expired, max, user-only. Textual identity, DHCP repeat preservation, matching class removed once, other class/exclusion retained, no T1/T2 in address messages. |
| v6 fake route seeds, RFC 7278 removal, direct duplicates, source filtering, `proto_add_ipv6_route`, `_proto_push_route` | `v6.rs`: `Route::{parse,fake,extension_key}`, `Advertisements::{parse,observe,extend,publish}`; shared `Routes` | **Diff + model**: fake/zero/addr/no-server/no-dns/inhibited, extend/text/both/then-fake, no-sources, all/mixed/no-filter groups from 1×2 up to 32×4 and 64×1. The next lease, not the one clearing the last direct row, can re-arm a fake default. |
| v6 dynamic block, plugin availability, rules, signatures and fw3, v4 zone resolution | `dynamic.rs`: `Plugin::path`, `Target::{parse,emit_delegate}`, `Mapping::choose`, `signature`, `Candidates::{parse,select}`, `Tunnel::message`; `runtime.rs`: `System::{available,zone}`, `read_zone` | **Diff + model**: map-e/custom, map-t, lw4o6, dslite/map-disabled, 464xlat/custom, dynamic-off, handlers-off, uninstalled, zone-failed, declined-before-down. Stubbed plugin files and fw3 in private root. No actual tunnel activation, firewall lock or elapsed timeout guarantee. |
| `. /etc/*.user`, fragment loop and subshell, fallback | `runtime.rs`: `Family::hook`, `inert`, `stock` | **Diff**: hook-empty/hidden/marker/exit/fragments/full/link/noop on both families, including shell-local data, exported passthrough value, extra args, status override and isolation. No concurrent configuration editor. |
| libubox jshn shell object/array/string/int/bool operations, `json_dump`, CLI JSON to blob | `owrt_ubus::BlobBuf`; existing `Connection::{connect,lookup_id_until,invoke_status_until}` | **Diff**: release jshn and C libblobmsg_json via #28 blob oracle on guest, no receipt derived from Rust conversion. Recorder replaces connection only; #28’s pre-existing socket tests are not evidence of this applet on a live bus. |
| Host build, applet selection, APK fixture list and rollback | `tools/ci_build_core.sh`; `native_image/wan.rs`: `selected`, `Script::{replacement,record}`, `stage`, `verify_inventory`, `verify_recovery_order`; `native_image.rs::{prepare,verify}`; `native_check.rs::{stock_owners,Check::new}`; `device.rs::trial_prepare` and manifest checks; `packaging/image/owrt-recover-c` | Applet smoke on uninstrumented musl ELF; header marker absent in main/plain, present in native. Four invalid core selections fail before writing output. Release jsonfilter checks missing, declared and unknown selectors. Real installed owner queries, both hashes and mode, wrong owner, disabled marker, inventory mutations and ordered 12/13/15-item recovery fixtures. Disposable trial gate: empty synthetic tar, placeholder rollback, pinned 13 originals plus the two callback copies. Missing marker and rehashed swapped order fail before the complete input succeeds. **Read only**: privileged install, FIT verification, package reinstall, mount handling and reboot. |

## Process identity

The release `/etc/init.d/network` submits exactly `/sbin/netifd`.
BusyBox 1.37.0 `libbb/find_pid_by_name.c` matches the interpreter's argv[0]
or executable basename as well as comm. [Guest regression](../../../tools/wan-events/identity.py):
the release AArch64 `pidof netifd` reports **three** synthetic PIDs for
one service plus two callbacks under a private QEMU prefix. The old
single-number check rejects this, yet one remaining callback alone
could pass even the executable hash check. With the optional contract,
[device.rs](../../../tools/owrt-tools/src/device.rs) uses one selector for
the deployment observer and the read-only, two-snapshot identity probe.
Only the exact release daemon launch as PID 1's child qualifies. A
callback must have the same executable, the corresponding script comm
and all three NUL-delimited interpreter arguments (including the path).
The release guest selects only the service; two callbacks alone, one
alone, duplicate service and a suffix on the callback path all fail.
Host `device::tests` also exercise the generated command, changed bytes,
unexpected names, daemon parent, invalid or vanished candidates, duplicate
matches and reused PID. This is not a real procfs race or boot test.

## Transport and downstream scope

[Transport](../../../tools/wan-events/transport.py) builds a private copy
of owrt-ubus. The connection acquisition alone becomes an unnamed Unix
socket pair. Append the actual `Call`, `Call::target`, timeout and `send`
from this branch to the [test peer](../../../tools/wan-events/transport.rs).
For each of 155 ordered payloads (including repeated and stock fallback
shapes), prequeue HELLO and the lookup data/status, then success, permission
denied, or EOF without an invocation status. Check the returned outcome,
the exact LOOKUP and INVOKE headers, object name and ID, method, data and
the absence of another request. All 465 trials per target passed.
[Transport receipts](transport.csv) hash one identical outgoing request
pair per payload, not the three replies. This does **not** exercise path
connection, a live bus, object lifetime, scheduling, backpressure or timeout
expiry.

Read `proto.rs` setup argv, action 1 and task supervision, `main.rs::notify_proto`
(external handler gate, teardown refusal, link-down to `link_lost`, link-up
to `apply_proto_link`), `parse_{addr_item,route_item,netmask,prefix6}`,
prefix and resolver updates including #28, and `add_dynamic`. The
[handler projection](../../../tools/wan-events/handler.py) routes matched
link-up rows to the extracted current handler, with the original #28
self-contained driver, synthetic clock, missing real device, metric 2,
default routes enabled, initial Setup. Three identical inputs × normal or
first-write-failure-on-second-step, **if** there is a second-step write.
This is not a claim that every configured failure was reached. It checks
status and cross-architecture ordered calls, state and resolver output,
not kernel application or every external daemon state. Withdrawals check
action/link/keep/interface only. Dynamic rows check JSON conversion,
`dynamic_options` without a handler and `config::dynamic_interface` protocol
identity. No live alias resolution, actual device creation, registration
or tunnel setup. These rows are counted separately in [handler.csv](handler.csv).

## Exhaustive finite domains and failure boundaries

The following bounded checks run the actual planner in
[tests.rs](../../../components/netifd/src/wan/tests.rs); larger domains,
arbitrary byte strings and a proof about all asynchronous interleavings
are not implied. No randomized seed is needed.

* 16 subsets of four RA trigger groups × nine v6 actions × two repeated
  invocations, plus v4 fall-through and teardown. Equal bytes do not suppress
  a renewal. No effect capability exists in `prepare`; `commit` moves a
  non-Clone plan and returns no retry or fallback variant.
* 33 lengths × 33 positions of the first IPv4 disagreement (including
  equal), and both classless tables at 0/1/127/128/129 plus an unmatched tail.
* Four ordered routes from four choices, both filter modes, 0/1/2 sources:
  1,536 projections against a pairwise specification. Separate 8 subsets
  of direct/permanent rows × 16 four-address sequences × 2 DNS vetoes:
  256 against destructive removal with duplicate direct rows.
* Four current hop states × four MTU values, with zero and active timers.
  All 4,096 combinations of four installed capabilities, four offers,
  three protocol disables and one global disable against a mask table.
* Directed admission/decline cases include an overlarge 50 × 50 product
  without committing even a first withdrawal. [Faults](faults.csv):
  19 per target. First connect/lookup loss omits the first message; status
  error/lost ACK keeps its single attempt. Later steps continue. Four bad
  ND nodes, missing/oversize fw3 output, unavailable stock exec, five invalid
  callback envelopes, environment byte, word and encoding fallbacks. The
  injections are not disconnects against a live service.
* [Mutation controls](mutations.csv) compile nine independent edits of the
  callback module in an extra disposable host test crate. Each positive
  test must pass and the exact mutated test must hit an assertion (compile
  failures do not count). The edits cover action guard, device length,
  option cap, on-link logic, IAID, direct duplicate, fake reseeding, MTU
  cutoff and nat46. No source mutation is made to the checked-out tree.
* Separately, the compiler accepts a single use of `p.commit(io)` in
  an isolated copy, then rejects a second use with only E0382 at that
  call site. This checks consumption of that value, not uniqueness of
  separate callbacks, an exactly-once protocol or absence of all effects
  in arbitrary Rust code.

See [the remaining physical checks](HARDWARE.md).
