# WAN lease event contract · v1

The stable boundary between the **protocol clients** and the **event consumer**
is a script invocation, not a new daemon, socket, JSON schema or shared Cargo
dependency. Independent implementations can interoperate with either stock or
Rust consumers and the stock or Rust clients. Keep the existing C clients.
See [netifd proto shell](netifd-proto-shell.md) for action 1 and process
supervision; don't confuse those setup handlers with the callbacks below.

## Client → consumer

* Execute the configured program directly, with no command string, extra
  arguments or mandatory environment flag. Preserve custom `-s`, defaults
  outside netifd, inherited configuration and script lifecycle. The two
  paths in this table are selected by OpenWrt's netifd handlers, not new
  unconditional defaults for stand-alone clients.
* Snapshot the event's data with its action. Do not treat lease timeouts,
  withdrawal, renewal, signaling, delayed/resumed actions, reaping, or
  script status as the event consumer's job. Preserve client-specific
  scheduling and cancellation. A successful exec is not an acknowledgment
  from netifd. Do not issue `notify_proto` a second time from the client.
* The consumer owns both callback paths and stock-script fallback. Clients
  must not install or source those files, bypass the callback for recognised
  actions, install user hooks, or convert the data to an alternate format.
  Preserve absent vs empty and the original spelling, order, multiplicity
  and delimiters of the exported strings, including exports not explicitly
  consumed here (user hooks may depend on them). Preserve actual arguments
  and environment in the stock path. Never log the entire environment.

| family | argv (including argv[0]) | client responsibility |
|---|---|---|
| v4 | `/lib/netifd/dhcp.script ACTION` | `udhcpc` supervised wait, `interface` = device; `INTERFACE` = inherited logical name |
| v6 | `/lib/netifd/dhcpv6.script DEVICE ACTION` | `odhcp6c` owns delayed/replaced calls; `INTERFACE` = inherited logical name |

Release producer references: BusyBox 1.37.0 `networking/udhcp/dhcpc.c`
(`d4_run_script`, plus OpenWrt build options and patches), odhcp6c
`10a52220` `src/script.c` (`script_call`, `entry_to_env`), release
`/lib/netifd/proto/{dhcp,dhcpv6}.sh` (`proto_export`, `proto_run_command`).
Consumers are pinned to AX3000T v0.4.1 (same scripts in official 25.12.6):
`dhcp.script` SHA-256 `8e15600155a4562f538ec197b3852c04e7401e91eeb93cc9daedfce85b78ead1`,
`dhcpv6.script` `7b5208d7bad126359061bc1c2e6e1e75bab40ac9779070b3064ae4bada9d4de9`.

### v4 input and effects

* `bound`, `renew`: publish link-up, then optional 6rd. `deconfig`:
  publish link-down. `nak`, `leasefail` and other nonempty actions still
  reach user hooks, without a link message. An empty action is an error.
* Keep `ip`, `subnet` (dotted address mask), `mask` (prefix used for gateway
  reachability), `router`, `staticroutes`, `msstaticroutes`, `dns`, `domain`,
  `ntpsrv`, `timesrv`/legacy `timesvr`, `hostname`, `message`, `timezone`,
  `lease`, `serverid`, `ip6rd`. Classless routes are whitespace-separated
  destination/prefix and next-hop pairs; the consumer caps **each** list
  independently at 128. Preserve inherited `CUSTOMROUTES`, `ZONE`, `IFACE6RD`,
  `IFACE6RD_DELEGATE`, `ZONE6RD`, `MTU6RD`.

### v6 input and effects

* `bound`: down **then** setup. `informed`, `updated`, `rebound`: setup.
  `ra-updated`: setup only if any of `ADDRESSES RA_ADDRESSES PREFIXES USERPREFIX`
  is nonempty. `started`, `stopped`, `unbound`: down. All nonempty actions,
  including no-ops, reach the user hook boundary. Missing action is an error.
* `ADDRESSES`, `RA_ADDRESSES`, `PREFIXES`: ordered, space-separated
  `address/length,preferred,valid,t1,t2`. Preserve the two timers even
  though the address message takes only preferred and valid. For PD retain
  optional `,class=xxxxxxxx` then `,excluded=address/length`; do not
  remove the interface IAID in the client. `RA_ROUTES` has
  `destination/length,gateway,valid,metric` (empty gateway means direct).
  Keep zero-valid PD/RA route withdrawals and unsigned lifetime spellings.
* Preserve `SERVER RDNSS RA_DNS DOMAINS RA_DOMAINS RA_HOPLIMIT RA_MTU
  RA_REACHABLE RA_RETRANSMIT PASSTHRU MAPE MAPT LW4O6 AFTR`. Inherit
  `FAKE_ROUTES NOSOURCEFILTER EXTENDPREFIX USERPREFIX DYNAMIC ZONE` and the
  exported MAP, DSLITE and 464XLAT name/delegation, zone, encapsulation and
  MTU options. Don't pre-merge or normalize RA and DHCP lists.
* Setup applies conditional ND settings, then publishes link-up and handles
  dynamic interfaces (MAP, DS-Lite, 464XLAT in script precedence order).
  No client-side change to RA holdoff, prefix lifetime or retry policy.

## Consumer → netifd and extensions

Use the existing ordered `network.interface notify_proto` action 0 and
`network add_dynamic` messages. A repeated event can refresh lifetimes;
never coalesce solely on equality. Validate the entire input before the
first side effect, **including before the initial down in v6 bound**.
Never restart the stock transaction after any native effect, including
an ambiguous send. Preserve best-effort progression for failures that
stock ignores. Stock sources `/etc/{udhcpc,odhcp6c}.user` then nonhidden
regular files in the corresponding `.user.d/` directory, each latter
file in a subshell. Arbitrary extensions can observe shell-local state,
not just env: choose the stock transaction **up front** for such hooks,
not a new shell with an approximation of its variables.

Integration pins: [#23](https://github.com/WenliangCao/owrt-rs/pull/23)
`3efe074e` and [#26](https://github.com/WenliangCao/owrt-rs/pull/26)
`072fe107` for workload context. [#28](https://github.com/WenliangCao/owrt-rs/pull/28)
`c7add325` is unmerged at contract publication; use its planner, shell controls
and verified netifd as an explicit **comparison and integration** dependency.
Do not duplicate its route or resolver patch. This consumer's wire ABI is
independent of its merge order. A field observation is not a measurement
of this code.

**Integration update:** #23, #26 and #28 are now in main at
`f8b886f8a34421997fbf03138969d5a194caacb0`. The process ABI above is unchanged.
The holdoff clause describes the consumer, not a new policy for protocol
producers. Zero-valid rows must be preserved *if exported*; upstream expiration
may already have removed a route before the snapshot. See the
[decision](../decisions/0036-wan-dhcp-events.md) for admission, diagnostics,
installation and recovery differences, and the
[replay ledger](../reviews/wan-dhcp-events/COVERAGE.md) for exercised paths.
