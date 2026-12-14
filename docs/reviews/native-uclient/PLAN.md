# Frozen comparison: HTTP downloader

Before implementing the client, pin main after #34 (`545fb9bab4b39e5c90b9c37329215b68ca81a27f`),
Filogic SDK 25.12.6, the public AX3000T v0.4.1 root, uclient
`2026.06.07~daad21fa-r1` (source archive SHA-256
`35c51545ee092b816249799d283838ffba904292636c495818d864c56b554fe0`),
and the same host compiler for each control. No router operations. No
remote test servers. These results cannot establish an AX3000T speedup.

## Prior model and falsifiers

One launch ≈ executable/DSO and trust-store initialization + connect/TLS +
request/response timers + stream and output syscalls + remote service time.
The published C executable is 20,524 bytes, the DSO 24,578, with two direct
consumers (#23). The DSO is not an automatic saving. #33 showed server-ELF
sharing is materially cheaper than a separate static command; expect the
difference here to be at least 150 KiB compressed because rustls/ring would
otherwise be repeated. Compare both before choosing a package route; fail
closed on missing recovery, process-isolation or startup guarantees.

* C starts SSL and loads a ~180 KiB root bundle even on HTTP; predict zero
  default CA bytes opened on plain HTTP in native mode. Determine time,
  allocation and RSS costs rather than pricing every input byte equally.
* C schedules header processing, read notification and EOF on 1 ms timers
  (`uclient-http.c:758`, `uclient-backend.h`, `uclient.c`). Predict ≥1 ms
  wall reduction on an uncontended fixed-length 4 KiB loopback GET; don't
  extrapolate to TLS or WAN.
* The 256 B C read/write loop needs ≥16,384 writes for 4 MiB. A 16 KiB
  bounded window should cut writes at least 8× and save ≥10% CPU for a
  local bulk download. Try to falsify with small, chunked, and upload cases.
  The C POST-file loop queues 1 KiB chunks before the event loop; test
  whether a larger stream grows native RSS, and compare bytes at the peer.

## Fixed measurement rules

Use the optimized upstream host C build (-Os, shared libubox/libuclient,
ustream-ssl with OpenSSL; **not** release mbedTLS) and the pinned Rust
release profile. First measure a no-URL launch floor. Then fixed 4 KiB
and 4 MiB downloads to /dev/null, chunked 4 MiB download, and 4 MiB POST
from a file, with an in-process loopback fixture outside the measured
child. Use the same input paths and options in each pair. Require exact
payload and exit results separately, never trust timing alone. Do not mix
instrumented runs with timings. Compare child CPU (wait4), elapsed monotonic
time, max RSS and separate diagnostic allocation / write observations.
Seven ABBA rounds per case, alternate starting side, no discarded samples.
Report medians of both sides and paired deltas. Smallest effect of interest
10%; call a host timing direction resolved only if all seven pairs agree,
the paired median magnitude exceeds 10%, and same-side median relative
repeat variation on both sides is less than a third of that magnitude.
If the floor is noisy report it, not repeated trials until green. Keep all
raw observations, including regressions. Use real release ELF and matching
root via SDK/QEMU for wire, CLI, TLS, selector and packaging compatibility,
not for timing. Replicate compressed root comparisons with the same tool,
input tree and parameters; separate controlled userspace repacks from
canonical flash images. Price the disabled/default, fallback, and experimental
native-only-command configurations. Do not remove independent ABI consumers
or treat rollback as free.

Next decision: can either candidate justify an opt-in device trial without
changing the default update or recovery path? Real update trust, cold boot,
faults, RSS/PSS, energy and WAN latency remain device questions.

## Additional falsifiers, frozen before the first timed series

Retain the five primary workloads above unchanged, then add a 4 KiB
POST so heap growth can be checked against the 4 MiB upload, and 4 KiB and
4 MiB HTTPS downloads. Use an ephemeral CA, the same leaf and intermediate,
a localhost DNS name, TLS 1.2 ECDHE-RSA-AES128-GCM-SHA256 on both sides,
one fresh handshake per child and the same ABBA gate. These are separate
experiments, **not** substitutions for noisy primary results. Repeat the
whole series for the shared-ELF and separate-command layouts independently.
Use QEMU's own guest event log for the separate output-write observation
and the host glibc allocation tracer for diagnostic heap observations.
Keep each raw record on stderr as well as in the final JSON.

**Meter correction before the first complete series:** the original
observer rejected the first shared launch case on one child with 0 µs
CPU, 1,725,070 ns elapsed, 1,504 KiB RSS and the expected status 1. No
completed case. Retain zero CPU/RSS readings in the raw data; treat any
such metric as below resolution for that series, never a resolved timing
direction. Do not retry to obtain nonzero readings.
