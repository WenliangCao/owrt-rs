# Frozen comparison: configuration validation

Inputs: pre-change 6254af6a83417186080ee5703ff1077645548ad6, published AX3000T
v0.4.1 root, ubox 6f78fa49, UCI 66127cd7, libubox 7dd12784. No device,
network workloads or live configuration. Use disposable files only.

Cost model and hypotheses (not results):

* CLI CPU = startup + optional load/delta + rule compile + evaluation + rendering.
  One exec per success, two on the procd.sh error path, none for a native
  caller. Predict startup accounts for over half of a single bool check,
  and that using an existing loaded package wins over invoking either CLI.
  Use an empty process and a matched rule-only workload to test this,
  not a process-count-to-latency conversion.
* Pure rules in libvalidate allocate a context per dt_parse. Predict removal
  of that work eliminates at least one allocation per pure value and reusing
  a compiled rule halves CPU vs parse + check for a mixed batch. Check both;
  measure OS-backed regex separately. No persistent validation cache.
* Storage = new UCI ELF minus old UCI ELF + selector and package metadata
  minus old CLI and DSO only in the experimental, no-local-fallback case.
  Expect a net cost even there, notably for static POSIX ERE. Measure file,
  compressed payload and complete repacked root sizes separately.

Primary comparisons: release-optimized Linux host builds (C -Os, Rust
release profile, same inputs/outputs) for CPU and allocator calls;
Filogic SDK, actual released C and static Rust under QEMU for behavior
and footprint only. Report CPU time, wall time and peak resident memory
where available; no proxy claims for A53 cycles, PSS or whole-boot gains.
Use interleaved pairs in both orders, fixed data and batch sizes, median
and range; include A/A repeats. Regard a CPU change as unresolved unless
it exceeds both 10% and 3x median absolute A/A relative drift. Keep
regressions. If the floor is too high, report inconclusive, not speedup.
Validate status and outputs independently before timing. Use the same
compressor, input tree, timestamps, order and block settings in all arms.
No hardware acceptance, deployment or release artifact from this protocol.
