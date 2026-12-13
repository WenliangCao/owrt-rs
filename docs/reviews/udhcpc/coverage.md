# Coverage ledger: 25.12.6 / 1.37.0-r6 / AX3000T

This is a source-to-behavior ledger, not gcov or a claim that the kernel or
every input was exercised. The core denominator is the six translation units
and two local headers selected below, after applying OpenWrt patches, **3,756 lines** including comments and disabled code. The additional build, libbb,
caller and package edges are scoped separately. We replace this image's
`udhcpc`, not the set of all possible BusyBox configurations.

- **D**: exact C/Rust differential at the offline transport boundary. Names
  in this column refer to [cases.py](../../../tools/udhcpc/cases.py).
- **P**: executable properties in [properties.rs](../../../components/udhcpc/src/properties.rs),
  [scenarios.rs](../../../components/udhcpc/src/scenarios.rs),
  [tests.rs](../../../components/udhcpc/src/tests.rs) or the named module.
  The original state machine is not used to compute Rust expectations.
- **A**: actual ABI, CLI, package or local process operation, not a network.
- **Δ**: intentional difference in [0038](../../decisions/0038-udhcpc-native.md).
- **H**: requires a separate target/integration acceptance run. **Off**:
  excluded by release configuration or a different applet; not silently counted.

## Source and execution paths

Paths below are relative to the patched BusyBox `networking/udhcp/`. Rust
paths are relative to `components/udhcpc/src/` unless noted. Ranges include
the local helpers, constants and preprocessor branches between anchors.

| Original | Implemented behavior and Rust owner | Evidence / remaining boundary |
|---|---|---|
| `dhcpc.c:1–147`, `dhcpc.h:1–44` | applet profile and options, state storage → `cli::Config`, `client::{Exchange,Lease,State}`, `system::Linux` | D basic, long-cli, custom-client, netifd; A help/invalid argv. Off MMU alternatives and debug |
| `148–380` `sprint_nip`, `good_hostname`, `xmalloc_optname_optval` | `hook::{ips,hex,render,routes,domains}`, byte-preserving strings, LP64 offset, option 212 | D netifd, named-and-opaque, sip-domain, route-0…32; P every route width. Off SANITIZEOPT; Δ bounded names |
| `381–558` `optitem_unset_env_and_free`, `putenvp`, `concat_option`, `get_optname`, `fill_envp` | borrow single TLVs; join repetitions in first occurrence order; hook-local ownership instead of process-global environment mutation; non-overloaded file/sname | D overload, concat-1/2/8/24/60, unknown-80, slack-80, 24-variable fixture; P 4,096 generated TLV sequences, maximum density. Δ global key ordering |
| `559–583` `d4_run_script`, `d4_run_script_deconfig` | `Hook::{name,visit}`, `hook::callback`, `Linux::run`: single synchronous action and inherited context | D all action names and timestamps, failed-callback-time; P/A custom path with space and exit 17. H actual user programs |
| `584–690` `random_xid`, `init_packet`, `add_client_options`, `add_serverid_and_clientid_options` | `client::{exchange,send}`, `wire::{check_size,Frame}`: transaction age, client identifier, request mask, vendor, 57, release subset | D all frames, -o/-O, -C/-V/-F cases and exact XID/seconds vectors. P wire identity and entropy failure; Δ new exchange ID, capacity |
| `691–872` `raw_bcast_from_client_data_ifindex`, `bcast_or_ucast`, `send_discover/select/renew/release` | `Message::target` and `Frame::new` distinguish raw broadcast and source-bound unicast; typed `Address` and `Binding` | D discover-and-select-retry, address-change, renew-rebind, release-at-exit, qR; P addressless. Off `send_decline` (ARP probe) |
| `873–976` `d4_recv_raw_packet` | `wire::strip_udp` validates length, ports (destination 68), IPv4 and optional UDP checksum; ignores link padding; accepts kernel per-message pending indication | P independent checksum construction, every strict prefix of even/odd frames and checksum controls; A SDK layout; Δ fragmented traffic rejected. H kernel checksum metadata and delivery |
| `977–1107` modes, `udhcp_raw_socket`, `change_listen_mode` | `State::listener`, `Listener`, `Linux::listen`, `owrt_platform::udhcpc::PacketSocket`. No promiscuous mode, BPF or per-WAN worker | P receiver must precede send, same-MAC reindex, changed identity, listener failure; A C ABI assertions; H actual AF_PACKET/filter/driver behavior. Off `#if 0` BPF |
| `1108–1199` `perform_release`, `client_background`, usage | `Client::{release,detach,quit}`, `platform/entry.rs` | D qR, release-wake, b-trumps-n, background-on-success; P failed detach, PID ownership. A help; H daemon parent exit/stdio/setsid |
| `1200–1394` `udhcpc_main` parsing, defaults, interface, syslog, pidfile, initial deconfig | `cli::Config::parse`, `options::insert`, `system::run`, `client::drive` | D long-cli, numeric-options, named/raw duplicate order, DNS lists, request mask and explicit vendor; P all 35 names and 0…254 request codes. A real error exit/PID file; H syslog and valid interface |
| `1395–1555` timing and all state-specific timeout branches | `Time`, `State::deadline`, `Client::{tick,discover,select,fail,renew,renew_failed,rebind,lose}` | D now, unlimited, select-timeout, lease-30…86400, long-lease, renew-send-error, rebind-exhaustion. P short/late replies, noise, false wakeups, interruption, script delays. Δ expiration and zero timeout |
| `1556–1640` signals, read errors and reopening | `Client::{run,manual,release,refresh}`, `Linux::wait`, platform signal pipe | D early-renew-ignored, renew-requested, second-renew, release-wake; P repeated signals, simultaneous link replacement, read error and SIGTERM; A ordered real signals with full pipe; Δ interruptible recovery. H scheduling in driver/netifd |
| `1641–1849` packet validation, offer, ACK, NAK, transitions, exit | `Packet::decode`, `Client::{receive,quit}` and monotonic deadline checks | D no-server, absent/zero-id-short/long (timeout and send failure) and -usr1, no-lease, nak-after-offer, other-nak, nak-after-renew, 4 consecutive renewals per lease case. P changed owner on rebind, former XID, 120 × 60 s then address change, 8⁴ ownership words. Δ authority/expiry. Off ARP validation |
| `common.h:1–399`, `common.c:1–233` option lengths, strings, masks, logging, `udhcp_option_idx` | `options::{Kind,Spec,NAMES,by_code,by_name}`, `cli`, `wire` constants | D named-and-opaque, numeric, unknown-80, netifd; P sorted vocabulary and every parameter. Off VLAN, debug, server and v6 constants |
| `common.c:234–353` `init_scan_state`, `udhcp_scan_options`, `udhcp_get_option[32]` | `wire::Fields::{parse,scan,get,word}`: option → file → sname; immutable input + checked offsets | D overload/repetition; P full-density, prefixes, split fields, shape checks. Δ malformed or unterminated inputs |
| `354–440` `udhcp_end_option`, `udhcp_add_binary_option`, `udhcp_add_simple_option`, `udhcp_find_option` | one `Frame` cursor, request-size preflight and preordered `Config` fields | D full encoded frames, custom-client; P capacity and automatic-vs-explicit ID; Δ no silently dropped tail |
| `441–743` `udhcp_str2nip`, `udhcp_insert_new_option`, `attach_option`, `udhcp_str2optset`, `sprint_nip6` | `options::{address,cli_ip,value,octets,insert}`, `hook::render` | D two-route-pairs, raw-then-named and converse, numbered-not-list, numeric-options, hex-single-digits, 6rd; P all numeric aliases. Δ invalid-local handling; H CLI host-name resolution outside fixtures |
| `domain_codec.c:1–258` `dname_dec`, `convert_dname`, `dname_enc` | `hook::domains`, `options::encoded_name` | D DNS lists, compressed search, SIP, overload pointers; P bounds. Off disabled compression search `find_offset` and standalone test main |
| `packet.c:1–108` `udhcp_init_header`, `udhcp_dump_packet`, `udhcp_recv_kernel_packet` | `Frame::new`, `Listener::receive`, `Packet::decode` | D emitted fields; P common BOOTP shape. Off debug dump; H MSG_TRUNC and real kernel UDP receive |
| `109–259` `udhcp_send_raw_packet`, `udhcp_send_kernel_packet` | `Frame::{ipv4,bytes}`, `Linux::send`, `system::udp`, platform `broadcast` | D pinned C serializers up to sendto/safe_write plus independent IPv4/UDP sums. P injected send failure. H source bind, main table and routing |
| `socket.c:1–110` `udhcp_read_interface`, `udhcp_listen_socket` | `Linux::link`, `netifd::interface_query`, rustix name-to-index and `bind_device` | P interface disappears, index/MAC changes; A ABI. H real SIOCGIF*, alias and packet sockets; unused nip branch not requested by client |
| `signalpipe.c:1–94` `signal_handler`, `udhcp_sp_setup/fd_set/read` | process-lifetime pipe, `wake_with` and sticky stop flag, `Linux::wait` | A real USR1/USR2 FIFO and TERM under saturation; P poll/EINTR. Δ shutdown priority; standard signals may coalesce |

## Integration edges and exclusions

| Edge | Verification and limit |
|---|---|
| OpenWrt `package/utils/busybox/{Makefile,Config-defaults.in,patches}`; BusyBox `Config.src` (185 lines), `Kbuild.src` (21) | 25.12.6 package 1.37.0-r6, 200 reduced messages and 201 changed-ifindex plus the full patch series. Config extraction and post-patch hashes checked by `build_oracle.py`. MMU, long options, RFC3397, 80-byte RX slack, debug level 0. No `-a`/ARP, `-P`/custom port, optional hostname sanitizer, 802.1Q vocabulary, udhcpd, DHCPv6 or NOMMU re-exec in the target client. The packet formatter's v6 address is 6rd data, not a DHCPv6 client. |
| libbb: `getopt32.c` (`getopt32long`), `xfuncs.c` (`hex2bin`), `pidfile.c`, `vfork_daemon_rexec.c` (`spawn_and_wait`/daemon), log/clock/error helpers | D real CLI/hex decoding; A local temporary regular-file replacement, same-inode successor and symlink; A real host exec and inherited data. Δ no in-process BusyBox applet dispatch. Not auditing unrelated libbb code. |
| Release `/lib/netifd/proto/dhcp.sh:1–140`, `netifd-proto.sh:352–380`; Rust netifd `process.rs:1–346` and `main.rs` helper start, stop and shutdown paths | The producer is a long-lived PATH-resolved program, not a shell function. D netifd arg vector (physical interface, `-p`, `-s`, `-t0`, client ID, explicit option 60/empty -V, hostname, 121/212, -R). P actual `-s` forwarding. H supervised lifecycle with live descriptors. No netifd code changed. |
| `/lib/netifd/dhcp.script:1–120` and `/usr/share/udhcpc/default.script:1–57` | Producer D: compare actual C `fill_envp` with Rust `Command` overrides; freeze 24 fields for the consumer. P host custom child verifies `INTERFACE` vs `interface`, `subnet` vs `mask`, argv, embedded spaces and newline. The parallel event layer owns routing, 6rd, inherited configuration, user hooks, script fallback and notification. No second interpretation here. |
| AArch64 SDK APK and release metadata, `/lib/functions.sh` `default_prerm`, `update_alternatives` and `default_postinst` | A temporary v0.4.1 APK database with packages added/removed in user mode, no scripts/network; independently execute only the hash-checked alternatives function against the temporary root. QEMU check of the selected actual ELF and rollback applet. H live apk hooks, reboot persistence, lease handoff. |

## Quantified bounds, not a general proof

* For a received message the wire length is ≤ 628 bytes without IPv4/UDP.
  Main option bytes ≤ 388. With both overload fields the maximum scan input
  is **580 bytes**; it is visited in at most three bounded passes on disjoint
  ranges. Each accepted nonempty TLV consumes at least 3 bytes. With codes
  0, 52 and 255 reserved, unique and joined counts fit in u8. Each source is
  absent, a checked u16 offset into the still borrowed packet, or a joined
  value allocated only on repetition. The index including order and vector
  header is compile-time bounded to 1,344 bytes, **not** a total stack bound.
  `maximum_option_density_*` exercises all three ranges, the transition to
  joined storage, and a third fragment. DNS pointer depth ≤6 and output ≤6,150
  bytes per decoded list. Hex uses two characters per octet.
* `Frame` owns 576 bytes including a 28-byte raw prefix. SELECT has the
  largest base overhead (fixed header + message type, 50, 54, 57, request
  list, configured options and END). The full form is checked once at CLI
  acceptance, including room for the original end-marker convention. Release
  only includes 54 and optional 61. The environment is built per callback,
  not retained as a queue. The client owns one passive query socket, at most
  one listener and one temporary sender, a process-lifetime pipe and at most
  one synchronous callback. The callback may itself block or fork; this
  does not impose a new timeout on a user-supplied program.
* `finite_ownership_monitor_all_four_step_words_after_acquisition` executes
  **4,096** words over deadline, renew, release, offer, current ACK, old ACK,
  owner NAK and 1 s noise after a real synthetic bind; it appends TERM with
  `-R`. The independent effect monitor checks receiver-before-send, source
  address ownership, hook ordering and release authority. This is exhaustive
  only for that alphabet/depth/initial state, not for unbounded time or kernel
  interleavings. Separately, deterministic structured fuzzing generates
  **4,096** opaque/repeated/padded TLV sequences against independently
  accumulated values. Timing cases cover 1, 2, 3, 7, 29, 30, 31, 59, 60 and
  61 s with five callback costs each, a late initial grant and late renewal,
  unbounded discover interrupted by stop, and 120 successful renewals with
  stale replies followed by a changed address. No live packet generation.
