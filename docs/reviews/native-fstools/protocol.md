# fstools | predeclared comparison

Base: aa7cd38a452de9c5e2530d6ffd92957add0d7fe1; compare the pinned
AX3000T v0.4.1 release, not a local debug build. Stock APK installed bytes
57,864 (libfstools 41,466 + two 8,155 B ELF + two symlinks); its compressed
package is 21,353 B. Source 16718b6e; see the runner's pinned digests.

Hypothesis: early boot cost = one executable load + discovery (one command
line, one filesystem check, one candidate scan, repeated name probe and
volume setup in C) + kernel open/mount and pivot work + zero or one optional
block helper chain per prefix. The kernel and flash terms are unknown.
Don't turn a smaller probe count into predicted boot time. Stock mounted
reset iterates at least the number of entries N, plus one glob and one
directory traversal per directory; an fd walk should avoid glob, not the
O(N) unlink work. More identity and durability checks may cost CPU and
writes. No long-running daemon in either. Expect a dedicated Rust multicall
ELF to lose >100 KiB compressed vs stock (prior standalone CGI trial
+185,512 B); expect an existing ELF or a shared basename build to beat
two independent Rust load images by >50 KiB. Expect fallback cost of order
one stock APK, not one whole additional Rust binary.

* Verify stock, native + isolated legacy rescue and experimental native-only
  same-tree payloads. Compare byte-exact installed files, SDK package and
  compressed user-space SquashFS (constant input metadata/options, dedup,
  second baseline for noise). Keep candidate flags/link mode and target equal.
  Include independent, dedicated multicall and existing-ELF experiments. No
  claim of package retirement from a file subtraction or output APK alone.
* Measure CPU and max RSS at actual applet boundaries with identically
  provisioned isolated ARM virtual machines, not on the host's storage.
  Include authorization refusal, preinit, repeated done and mounted reset;
  separate first boot and warm-path samples. Prefer guest wait4 and monotonic
  elapsed time. All timing is virtualized guest cost, not flash latency or
  device performance. Calibrate with a repeated identical binary and a
  known-extra-work control. Instrument allocation traffic separately from
  timings; never infer allocations from RSS. Keep all samples, including
  null/negative observations and instrumentation failures.
* For timings, smallest effect of interest 30%; require median absolute
  A/A difference <=10%, paired direction in at least 4/5 comparisons and
  calibrated positive control. Otherwise label unresolved, do not rank.
  If short single operations are below clock resolution use batches for
  non-destructive repeatable paths only. Separate setup, profiling and
  normal execution. Never use instrumentation builds as acceptance evidence.
* Compare observable effects: root + actual upper, state links, preserved
  upgrade, sentinel recovery, permission/IO failure, refusal and reset,
  including interrupted transitions. No device passthrough, persistent user
  storage, deployed image, router access, or firmware acceptance.

## Post hoc diagnostic, not part of the gates above

In the first four groups of the pre-optimization trial, Rust's *second*
batch of 16 refusals consumed less guest CPU than its first batch of eight.
Before collecting the diagnostic, fix the experiment: five fresh guest
pairs with alternating C/R order, same provisioned warm-boot snapshot,
first eight then 16, eight, 16, eight. Compare the first eight with the
last eight and check whether doubling work behaves as expected after
the first batch (second 16 versus preceding eight). Include all batches.
No change to the original samples or threshold. No new speed claim:
file cache, TCG translation and scheduling all remain possible factors.

Before the final timed run, match the real APK inode layout as well as
executable contents. The earlier comparison and the first diagnostic used
two separate names with identical bytes but distinct inodes. Retain them.
For the final comparison use a hardlink, as both native provider APKs do.
Repeat the same diagnostic with that layout too; change no batch, order,
threshold, binary or timing method. Do not compare the two revisions as
if the layout and the code had been changed independently.
