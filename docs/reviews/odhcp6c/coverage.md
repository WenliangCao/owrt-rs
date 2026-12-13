# Coverage ledger: odhcp6c 10a52220

[functions.tsv](functions.tsv) maps 154 upstream definitions in the pinned
source to Rust sites, evidence IDs and remaining boundaries. The [inventory check](../../../tools/testsrc/odhcp6c/ledger.py)
re-derives names and source lines from the ten hash-pinned C/H files. It
recognizes these files' two definition styles; it is **not** a general C
parser. The count also agrees with the separate
[syntax inventory](../aarch64/data/shape.tsv). Prototypes, macro expansions
and static data are not additional definitions. A source location is a way
to find the original contract, not an instruction to translate that function.

| Source | Definitions | Extra non-function scope |
| --- | ---: | --- |
| `config.c`, `config.h` | 35 + 0 | per-message retry profile layout, defaults, enum ranges |
| `dhcpv6.c` | 38 | request layout, retransmit table, timer/status dispatch, candidate sizing |
| `odhcp6c.c`, `odhcp6c.h` | 26 + 3 | client option table, packing and state budgets, CLI and signals |
| `ra.c`, `ra.h` | 18 + 0 | ND lengths, policy flags, router-solicitation constants |
| `script.c` | 14 | column order, delay, action/resume table and environment ownership |
| `ubus.c`, `ubus.h` | 20 + 0 | six method names, statistics, 25 control keys, event/state projection |

Also considered: upstream README, CMake `WITH_UBUS` selection, release
package ownership, netifd's installed `proto/dhcpv6.sh` caller and
`dhcpv6.script` consumer. Example scripts, developer CI, distro-specific
DEB/RPM scaffolding and the other clients' implementations are outside the
shipping OpenWrt producer. Headers are included in the review even when
their definition count is zero. For different releases re-index the sources,
verify packaging and rerun the comparisons.

The labels describe **evidence for the corresponding behavior**, not
dynamically instrumented function or branch coverage:

- **diff (63)**: an observable projection has a pinned C/ELF comparison.
  That does not imply the old helper was called in every tested path.
- **model (70)**: an implementation with unit/transition/scenario checks
  for its group. Some arms have only the containing path checked.
- **review (5)**: source/contract review; no independent dynamic claim for
  the particular helper, e.g. diagnostic name tables.
- **target (16)**: implemented boundary for which even passing adjacent
  host checks cannot prove the live transport, startup or process lifecycle.

## Executable evidence IDs

Commands and artifact identities are in [README](README.md). Internal unit
tests live next to their implementations under
[components/odhcp6c/src](../../../components/odhcp6c/src/).

| ID | Coverage, negative controls and limits |
| --- | --- |
| CLI | `verify.py` runs the actual help entry, not a string snapshot alone. The isolated `cli.c` invokes pinned getopt with 18 netifd-style vectors; it forces initialization to fail at the first open and then uses the original packet writer with fixed interface properties. Compare 11 policy values and the complete first packet against the [checked vectors](../../../components/odhcp6c/fixtures/cli.tsv). Rust `netifd_argument_to_first_packet` uses production parse → identity → drive, eliminating only initial jitter. No daemonization or privileged I/O in this probe. |
| CFG | `netifd_cli`, `hook_override_and_modes`, `send_options`; decimal/hex/text, IAID forms, invalid device/option and duplicates. Exact help and valid forms are the contract, not libc's loose parsing of invalid input. |
| WIRE | `cases.py` + `oracle.c` + `dhcp.c` vs `client::oracle`: DUID/IAID, ORO, FQDN, NA, optional PD and exclusion, Advertise/Reply, Information-request, Solicit/Request/Renew/Release/Rebind bytes. The separate 244 sequences include 196 explicit Renew/reply combinations and 48 RA sequences. Release and Rebind are independent writer projections after binding; the C adapter clears server identity before Rebind as the dispatcher does. Not a claim that Release precedes Rebind on a network. |
| ENV | `hook.c` captures the pinned child branch at execv. Sort variable **names/records**, not values within a field. Check argv and empty vs absent, ordered routes, addresses, service options, conditionally bound exports, timers and hex data. Delay aging and inherited configuration are separate from this zero-delay isolated comparison. |
| BLOB | `state.c` calls the original ubus state writer and libubox. Compare 259 framed payloads in two stable states including padding and order. The three MAP-T corrections are explicit; the probe verifies original DMR bytes, nested lengths and exact replacement. No broker or authentication credentials. |
| S46 | MAP-E, MAP-T and LW4o6 fixtures with rules, border relay, DMR and port parameters. `s46_suboptions` checks nested projection. Not a forwarding-plane test. |
| TLV | `option_boundaries_and_byte_roundtrip`: deterministic xorshift seed 0x5eed2512, 1,024 generated lists, 1–12 TLVs each, lengths 0–31, every byte cut; independent recorded boundaries, byte roundtrip. `options_require_complete_framing`, typed prefix and saturated deadline cases. Scope is the parser, not an exhaustive packet fuzzer. |
| IA | `ia_timers_and_withdrawals`, `pd_subnet_id_bits`: default T1/T2, expiry, one-cycle PD withdrawal and all 72 possible exclusion widths above a /56, including non-octet padding and oversized option rejection. |
| AUTH | RFC 2202 HMAC-MD5 test vector, fixed RKAP envelope with no installed key, multicast destination and repeat counter rejection; authenticated synthetic Renew, Rebind and Info directives, wrong peer, late info and busy transaction. Not a cryptographic proof. |
| RA | The default-route finite model below, 500 attribute/time/lifetime combinations, short-prefix safety, aging, suppression and solicitation cancellation, all 2,496 strict partial-packet cuts excluding the complete 16-byte header for 64 sources, 17-entry admission and expiry. `router.c` drives complete valid ND options through the C receive path. |
| TIMER | `fixed_deadlines_and_retries`, `entropy_failure_does_not_consume_attempt`: initial delay, strict Solicit growth, transaction ID retention and Request exhaustion. No wall-clock or distributional guarantee. |
| SIM | [Production scheduler with a fake transport](../../../components/odhcp6c/src/simulation.rs): complete NA+PD cycle including partial and final withdrawal, NoBinding → Request, T2 → Rebind, authenticated maintenance, expiry vs Reply, candidate ranking/overflow, RFC 7550 modes, refresh floor, carrier churn, wrong scope, entropy/send failure, finite bursts and all 32 simultaneous combinations of carrier/data/stop/restart/renew. |
| LINK | `carrier_order`, `source_scope_and_address_flags`: synthetic RTM link notifications, indexes, link loss, EUI, tentative/deprecated address exclusion, source scope. `carrier.c` and `carrier_cycles_retain_the_slaac_identity`: same-link retention, failed first lookup, coalescing, withdrawal, expiry and fresh ownership. Lookup failure and replacement are Rust-only. |
| HOOK | Eight distinct action names × eight successor names plus a third preemption; finite failed spawn budget; a real temporary custom script with spaces in the filename and exact argv, aged state and overlap. The C parent adapter counts fork/kill **attempts**, not OS processes. |
| BUS | `transaction_is_atomic`, `methods_and_backoff`: settings, invalid subfields, truncated attributes, seven timer profiles, method dispatch and reconnect schedule. A broker under backpressure is D2. |
| ABI | SDK `check-abi`, `ancillary_frames` and `saturated_pipe_preserves_all_events`: architecture-specific widths/offsets/constants, decoded control records and wake latch. No raw fd creation or real network I/O in the tests. |

## State transitions and bounds

| Owner and input | Required guard and transition | Failure, interruption or limit |
| --- | --- | --- |
| Startup / reconfiguration | Validate CLI or construct a full ubus configuration candidate. Generate identity from interface state. No IA types → Info; otherwise Solicit. | Invalid RPC does not mutate live settings. An unapplied exchange cannot acquire a synthetic XID when entropy fails. Initialization errors have explicit exit codes. |
| Solicit / Advertise | Match client, XID, option boundaries and requested IAIDs. Deduplicate by server; keep five ranked offers, select on maximal usable preference or retry boundary. | Force and stateful-only constrain acceptance. Missing optional IA can restart discovery without that IA; strict mode retains the Request behavior. Request exhaustion tries alternatives or rediscovers. |
| Request / Reply | Server match, parse associations, derive absolute timers; install a complete binding and publish `bound`. | Retry, legacy UseMulticast and association status are distinct. Invalid envelopes cannot mutate the live binding. |
| Bound / Renew / Rebind | T1 or renew request → Renew. T2 → Rebind without the previous Server ID. NoBinding can trigger Request. A valid new server can replace the selected server. | Final expiry wins over concurrent input. Unbound → rediscover. Partial updates retain pending maintenance where needed; ACKed zero-valid PD is exposed before it is consumed. A Reply withdrawing the last binding enters a publication-only state, then rediscovery. It cannot authorize a further Renew or Release. |
| Reconfigure | A selected, idle, opted-in association plus a valid directive and authentication is required. Explicit Renew/Rebind/Info work owns a new transaction. | Reject concurrent or unauthenticated commands. A delayed information request cannot mask T1; RKAP replay state advances only after successful verification. |
| Stateless | `informed` when first bound. Information refresh uses default/floor and the same retry engine. | As in the pinned dispatcher a refresh does not generate another initial `informed`; no IA in Information-request. |
| RA / RS | Validate source, interface and hop metadata before accepting the packet. Decode complete ND framing before mutation. Four solicitation attempts; a positive router lifetime cancels the series. | Expiry and withdrawal are explicit. Repeated RA handling, RIO precedence, policy-sensitive DNS and net SLAAC count changes are distinct. Carrier change invalidates the sampled UDP readiness, not the IID. RTM_DELLINK terminates the owner. |
| Script / ubus | Publish script before subscriber projection. One active direct child plus one pending state snapshot. Seven retry policies, six RPC methods, eight passive frames per turn. | 1 s supersession grace; at most three launch attempts. Reconnect starts at 1 s and caps at 30 s. Individual broker operations can still wait up to their configured timeout; no hard real-time claim. |
| Shutdown | Stop supersedes data/renew/restart. Unbind before optional one-shot Release, then `stopped`. `-k` suppresses exit Release, not an explicit restart. | No double Release; a running final callback may outlive the daemon. A failed runtime re-open exits for supervision. Confirm/Decline names or policies do not invent new triggers absent from pinned main. |

An RA router lifetime of zero merits a distinction: in the pinned
`ra_process`, the end-of-batch `odhcp6c_expire(false)` removes the
withdrawn route before `script_call`. The 18 header traces check this
post-removal projection. Do not invent a zero row in the producer solely
because `entry_to_env` can format one. This is separate from zero-valid
**delegated prefixes**, which do remain in the update, and from the
consumer's obligation to accept a zero-valid route if supplied.

The default-route proof is deliberately finite: an independent
absolute-seconds model checks **13,122 histories / 39,366 steps**. Each
history chooses a holdoff from {0, 3, 10}, a fixed interarrival delay from
{0, 1, 3, 9, 10, 12} and three successive inputs from nine combinations
of TTL, preference and M/O. At each step compare the change bit, route
cardinality, absolute expiry, metric and policy flags. A single router, no
RIO and no auxiliary ND options are assumed. RIO and other options have
separate examples. This is not a proof over all interleavings, lengths,
timers, cryptographic inputs or addresses.

The 1,024-byte upstream **accounting** limit is per collection, not a
claim that Rust uses 1 KiB of heap. LP64 C probes assert 60-byte entries,
24-byte prefix hints and 192-byte candidates: up to 17 ordinary entries per
class, 42 hints and five candidates. Search names are additionally charged
aligned name bytes. Stored service fields and sent/ORO collections have
their own limits. Input buffers are 1,500 bytes RA and 1,536 bytes DHCP;
16 frames per ready queue per turn. Typed vectors have capacity overhead,
derived exports may expand (including rule × relay combinations), and a
delayed snapshot owns a copy. Nothing here proves a particular peak RSS.

## Physical validation pending — no execution or authorization here

- **D1: kernel and supervisor.** With a separately verified recovery path
  and owner approval, check the installed netifd launch, raw socket filter,
  IPv6 metadata, UDP bind and source selection on real Ethernet/PPP/VLAN
  devices. Validate first boot, DUID/IID, carrier loss and return, process
  reaping, PID file, signals, renewal/rebinding, mixed RA/DHCP and rollback.
- **D2: consumer and control plane.** Verify real ubusd subscriptions,
  counters, callbacks (including custom hooks), netifd/procd reconvergence,
  DNS, routes, delegated withdrawals and return to the stock scripts.
  Exercise the script layer and protocol layer separately before both
  together. Do not equate equivalent synthetic blobs with actual application.
- **D3: resource acceptance.** Use paired, same-configuration windows
  including the existing 60 s holdoff. Record client and child CPU separately,
  active and idle PSS/RSS, peak memory, notification counts, renewal delay,
  startup latency, signed image size, overlay space and recovery under
  constrained storage. No claim about power, service availability, signed
  image fit, actual flash wear or system gains before this gate.

Never change a physical router for an offline comparison. Any future trial
requires separate authorization and the repository
[recovery procedure](../../RUNBOOK_AX3000T_RECOVERY.md).
