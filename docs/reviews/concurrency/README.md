# Concurrency and ownership: evidence and remaining work

Base: `fc31d52b7e1cd81375a53bed5bc1b31dc8765db6`. Implementation tree:
`6ca1959a0fb3ff3daa9083fdf96f5a6f43a14871`, before this evidence commit.
The seven changes can be reviewed independently. No deployed service, physical
device, real workload or production configuration participated in verification.

**Scope:** complete file inventory, not a proof of every path. The
[92 path records](paths.tsv) distinguish 7 changed mechanisms, 4 associated
tested edges, 2 unchanged bounded models, 41 source traces and 38 open
boundaries. A trace is not a pass. The expanded ledger has 403 function
anchors; every other function is indexed but **not** claimed as individually
verified. In particular 2,724 of the 3,116 functions with lexical site hits
are outside those anchors (includes tests, nested functions and false positives).

## Mechanisms

1. **R1, rpcd.** The helper could collect a status and release a PID before
   sending its result to a still-armed timeout thread. A negative probe now
   precedes cancellation on the *same* Child. A positive or cached status wins,
   including a zero budget. A pidfd supplies wake readiness only; a failed
   open/poll retains a fallback capped at the smaller of 50 ms and the
   remaining budget. Close piped stdin before waiting. A pending child may exit
   after a negative probe, but remains unreaped by construction until this
   owner collects it. This relies on ordinary zombie retention and **no competing
   reaper**: the rpcd signal handler only wakes, and delayed actions wait for
   their own PIDs. See [pidfd_open(2)](https://man7.org/linux/man-pages/man2/pidfd_open.2.html)
   and [Child](https://doc.rust-lang.org/std/process/struct.Child.html).
   Direct status and output EOF are distinct in file exec. rc list still omits
   timed-out entries. A deadline triggers cancellation, not guaranteed kernel
   exit: denial of a kill, uninterruptible tasks and independent grandchildren
   are outside the bound. There is one extra short-lived descriptor on the
   pidfd path, and no new helper thread. No OS PID reuse was induced.
2. **H1, httpd.** A cancelled queued peer could take the only notification
   of newly available CGI capacity. The next sleeper would rely on its 250 ms
   peer probe, not necessarily wait forever. With the count lock reacquired,
   pass the notification on iff a peer probe fails and capacity is still free.
   A newcomer that already took the slot does not get double-counted. The
   test parks a second waiter under the same mutex and uses a disconnected
   socket pair for the selected waiter. The 3 s timeout is only a watchdog.
   No FIFO, starvation or scheduler latency guarantee is inferred.
3. **D1, dnsmasq.** Startup and poll-loop errors could drop either end of a
   pipe while leaving its numerical writer published. A single owner detaches
   its own slot before either endpoint is destroyed, even on early return.
   Normal shutdown still detaches before helper cleanup. Conditional clearing
   protects a later registration. This assumes the single-threaded daemon;
   fork workers clear their inherited slot with signals blocked. Tests use
   private atomics and real nonblocking pipes, not installed handlers.
4. **U1, UCI diagnostics.** A library caller can hold stderr when reporting
   an error. Reversing the former history-lock then stderr order in only one
   caller creates a cycle. The private history now exists inside a function
   requiring an already-held StderrLock. The lock order is uniform and
   publication stays serialized; the suffix, prefix and libuci's accumulated
   newlines are retained. The model uses Rust's [reentrant stderr lock](https://doc.rust-lang.org/src/std/io/stdio.rs.html).
   It does not cover I/O stalls or arbitrary external callbacks.
5. **U2, UCI streams.** If process B opens a path before process A commits a
   replacement, B may later acquire flock on the now-retired file. This
   matters even if B's lock did not block. Compare device and inode of the
   locked handle and followed pathname before returning or seeking. Close
   before one reopen, keeping the caller's original budget. A second mismatch
   fails with I/O error instead of spinning or using stale bytes. Read-side
   disappearance returns NotFound. A temporary-file test inserts a rename
   between open and lock, including a symlink, repeated replacement, missing
   target and cancellation. This adds two metadata checks per successful
   open and a possible retry; no speed claim. It keeps the [UCI contract](../../contracts/uci.md)
   flock granularity and adds no lockfile. It checks identity at acquisition,
   not after arbitrary subsequent namespace changes. Noncooperating writers,
   a later rollback after replacement, the legacy ENOSYS fallback and
   multi-file crash consistency remain outside this guarantee.
6. **T1, host capture.** A filter may write both outputs before consuming
   input. Blocking stdin before launching readers could stall before the old
   timer even started. A writer inherited after direct child exit could also
   keep a join blocked. One owner now advances stdin/stdout/stderr in
   nonblocking turns, samples the Child and waits only within the original
   deadline. It closes the captures on error and cancels a still-pending
   direct child. No detached reader threads. The only new direct dependency
   is the already locked rustix 1.1.6 in host-only owrt-tools, for safe
   fcntl/poll instead of raw libc; no new package in the lock or firmware.
   The timeout includes I/O and checks after spawn, not preemption of spawn
   itself. Capture bytes are not newly capped. Closing a local handle is
   not proof that remote or descendant work was cancelled.
7. **T6, diagnostic benchmark.** A fixed barrier cannot complete after one
   of the planned workers fails to start. Scoped creation is now fallible.
   A gate held throughout launch releases clients into the original barrier
   only after all spawns succeed. Otherwise it stops the observer and lets
   started clients return without waiting on the missing member. The test
   substitutes a refusal before participants 0, 1, 2 and admits all three in
   the success case, reporting admission rather than blocking on any
   incomplete barrier. No real resource exhaustion. The extra gate is in
   startup wall time, not each request. No claim about benchmark speed.

## Reproduce

Run from the root of this PR using Linux CI with this repository's pinned
Rust, Cargo fork and populated offline registry. Tests need ordinary local
pipes, Unix socket pairs, temporary files, a shell and standard Unix utilities.
No root, namespace helper, network connection or router is required for this
subset. Use the repository's normal setup for the optional target build.

```sh
export CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0
sh tools/concurrency/check.sh host
for crate in components/httpd components/rpcd components/uci tools/owrt-tools tools/benchmark; do
    cargo clippy --locked --offline --manifest-path "$crate/Cargo.toml" --all-targets -- -D warnings
    cargo fmt --manifest-path "$crate/Cargo.toml" -- --check
done
cargo clippy --locked --offline --manifest-path components/dnsmasq/Cargo.toml --bin dnsmasq-rs --tests -- -D warnings
cargo fmt --manifest-path components/dnsmasq/Cargo.toml -- --check
```

With the 25.12.6 Filogic SDK compiler directory in TOOLCHAIN and the
aarch64-unknown-linux-musl Rust std component installed:

```sh
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$TOOLCHAIN/bin/aarch64-openwrt-linux-musl-gcc"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER=qemu-aarch64
export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
export QEMU_LD_PREFIX="$TOOLCHAIN"
sh tools/concurrency/check.sh sdk
```

Observed Linux x86-64, rustc 1.100.1, huacnlee/cargo 0.103.0-1;
SDK GCC 14.3.0 r33311-981c978eff, QEMU user 10.0.13:

| Entry point | Host passed | SDK + QEMU passed |
|---|---:|---:|
| dnsmasq-rs signal ownership | 3 | 3 |
| httpd-rs cancelled waiter and listener wake | 3 | 3 |
| rpcd-rs child ownership and file-exec edges | 7 | 3 (procwait only) |
| owrt-uci | 57 | 11 (selected) |
| owrt-tools timed capture | 4 | not target code |
| owrt-benchmark paced startup | 1 | not run |
| **Total** | **75** | **20** |

Both check.sh commands passed; affected Clippy targets and formatting passed.
The two columns overlap and are **not** 95 distinct tests. No full C/image
differential, native ARM run, power-loss, production boot or flash acceptance.
Hardware and exact-image compatibility remain independent gates.

Additional integration checks used throwaway trees only. Pairwise merge-tree
succeeded on the service changes with optimization `bac8f99d` and resource
`a5fbc7d4`. HTTPD's identical subtree with both changes passed the three
wake tests. The resource update's other RPCD files received only a textual
composition check. A temporary UCI composition with the recovery edits
(tree `1720b2d55c071bbbf8f4df1d3f098596fcfe1c34`, recovery content at
`b2de7f89`) passed all 61 UCI tests. No other branch is a dependency.

## Bounded models and negative controls

`python3 -B tools/concurrency/schedules.py` is standalone. It enumerates
abstract event orders, not real-time schedules, probabilities or all kernel
behaviour. Each modeled baseline must produce a negative witness and each
candidate must discharge the stated obligation. The two unchanged control
models intentionally reverse an edge as a negative control.

| Model | Baseline/control | Candidate/current | Bound and unit |
|---|---:|---:|---|
| reap | 2 / 14 | 0 / 7 | Bad reachable states, one exit, final timer decision, no competing reaper |
| diagnostics | 2 / 86 | 0 / 80 | Stuck states over two callers, each optionally already holding stderr |
| slots | 1,988 / 4,282 | 0 / 4,282 | Lost handoff before next probe, 1–5 queued clients, all live masks and permutations, one free permit |
| duplex | 14 / 724 | 0 / 1,548 | Stuck states; 1–4 input and output units, per-direction capacities 1–3, no clock or third stream |
| base_handoff | 3 / 9 | 0 / 9 | Two change choices (before/between/none), unused suffix counted, second mismatch rejected |
| control_event | 1 / 6 reversed | 0 / 6 existing | odhcpd queue, one publication and one receive, four ordered steps |
| control_space | 1 / 6 reversed | 0 / 6 existing | odhcpd full queue, one capacity request and one dequeue |

Shortest stale-authority witness: exit → wait → timeout → cancellation
authority after reap. Lock-cycle witness: ordinary caller takes history,
external caller takes stderr, neither can take the other's lock. These are
abstract counterexamples; no PID reuse or live lock contention was induced.

Four independent single-edit controls were also compiled in a disposable
worktree. Apply **one** edit at a time to the PR, run the named test with
the crate command in check.sh, and discard that edit before the next.
All four produced test assertion failures (Cargo exit 101), not compile errors.

| Change to the candidate | Test substring | Observed |
|---|---|---|
| rpcd wait_until: replace `pause(remaining)` with `pause(timeout)` | pending_at_expiry | [7, 7, 7] vs [7, 4, 1] |
| rpcd wait_until: on Some(status), return TimedOut if elapsed() >= timeout before returning status | exit_between_probe | discarded an observable exit |
| httpd check_waiter: replace only the free-capacity notify block with `let _ = used;` | cancelled_script_waiter | lost notification watchdog |
| UCI write_diagnostic: append newline only when history does not already end in one | diagnostic_prefix | output bytes differed |

## Coverage ledger

The [path records](paths.tsv) name the affected execution edges on the
pinned **base**. An `@line` disambiguates same-named functions; `@file`
denotes a file-level trace. Matching an anchor means the function participates
in that trace, not that every branch in it was tested.

To expand the ledger, use an environment with tree-sitter==0.26.1,
tree-sitter-rust==0.24.2, tree-sitter-bash==0.25.1, tree-sitter-c==0.24.2,
tree-sitter-python==0.25.0 and the base Git object. These are optional
review-only tools. The expansion asserts the Git file inventory and all
anchor matches. It does not use a dirty checkout as its source.

```sh
python3 -B tools/concurrency/index.py > /tmp/owrt-concurrency.csv
sha256sum /tmp/owrt-concurrency.csv
# 8ef87b88943a3679503e0dd20956bc5473577da43ecfb45d2f272c089c2f1135
```

20,251 rows plus header: 1,081 tracked files, 10,199 functions (8,817 Rust,
652 shell, 428 C, 302 Python), 6,987 Rust closures, 742 modules, 882 impls,
197 signatures, 124 statics, 18 macro definitions, 15 traits and 6 Python
classes. File rows carry content hashes and parse warnings. Nested rows carry
line ranges; direct sites list matching lines by class. A lexical tag can
also match messages, test fixtures or nested scopes. Empty direct sites do
not preclude an indirect effect. Fixture hints are heuristic. No macro
expansion, weak-memory proof or implicit guarantee about untagged paths.

| Area | Tracked files | Functions | With site hits | Anchored |
|---|---:|---:|---:|---:|
| dnsmasq incl. platform and fuzz | 192 | 3793 | 1094 | 106 |
| fw4 | 18 | 358 | 33 | 11 |
| httpd | 13 | 358 | 164 | 21 |
| logd | 5 | 85 | 45 | 10 |
| netifd | 24 | 693 | 110 | 28 |
| odhcpd | 15 | 319 | 149 | 38 |
| platform | 25 | 147 | 100 | 39 |
| procd | 27 | 389 | 185 | 38 |
| reload-config | 10 | 57 | 27 | 6 |
| rpcd | 39 | 722 | 157 | 35 |
| ubus | 12 | 296 | 163 | 24 |
| ubusd | 18 | 291 | 115 | 14 |
| uci | 22 | 250 | 42 | 16 |
| packaging | 73 | 179 | 16 | 0 |
| tools/benchmark | 56 | 295 | 116 | 1 |
| tools/owrt-tools | 29 | 746 | 129 | 5 |
| other tools | 338 | 1221 | 471 | 11 |
| tests and other files | 165 | 0 | 0 | 0 |

Parser recovery affects 12 files (one Rust checks fragment, three C tools,
eight shell files); inspect `parse_warnings` rather than treating those
declaration counts as authoritative. Configuration, patches, build recipes,
docs and fixtures have file rows, not executable semantic proofs. Remaining
high-value gaps are reconnect/reexec across worker generations, UCI rollback
after a successful replacement, descendant ownership after error exits,
scheduler fairness and service-level tests against the exact target image.
The separate resource, lifecycle, invariant and recovery changes have not
been folded into this branch or counted as fixes here.
