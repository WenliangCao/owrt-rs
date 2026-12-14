# ujail verification plan (frozen before implementation)

Base: 545fb9bab4b39e5c90b9c37329215b68ca81a27f. Behavioural oracle: OpenWrt
25.12.6 procd 58eb263d, also check the actual AX3000T v0.4.1 release. No device,
network peer, firmware deployment or live kernel changes. Noncanonical Linux CI
and an ephemeral, diskless, NIC-less ARM64 Linux VM. A user-mode emulator is
only for ABI and pure function checks. Do not equate any VM time with a router.

* Cost hypothesis: 95,289 bytes of dynamic ujail (plus shared dependencies still
  in use) vs 500–950 KiB static Rust (cf. previous standalone service binaries);
  expect +180–400 KiB compressed, retaining the original costs an additional
  25–70 KiB. Freeze rootfs input, sort, compression parameters, file times;
  compare baseline, native/fallback and experimental native-only. Count actual
  file and package consumers separately. Standalone preserves the procd/ujail
  boundary; compare a shared ELF control without combining processes.
* Start = exec + dependency discovery + bus + clone/setup + child + reap.
  Minimal caps-only command sets a lower bound. Adding slim mounts + /proc must
  be measurably slower; repeated aliases of one executable exercise discovery
  deduplication. No speed claim if calibration fails. Measure a repeat of each
  baseline, then alternating C/R/R/C in the same VM; at least five blocks per
  successful case. Compare medians of batch wall and child CPU and record peak
  RSS. A 15% difference matters only if > 3× median absolute baseline repeat
  difference. No "improvement" from a failing, less isolated or non-equivalent
  child. Record idle supervisor PSS and allocation behaviour independently.
* First prove the VM can run the shipped C and enforce the chosen contracts.
  Then compare policy and ELF fixtures against release inputs; then compare
  positive and denied outcomes, interrupted setup, signals, OCI controls and
  resource lifetimes against the new entry point. Keep configuration parser,
  kernel admission, evidence of enforcement and hardware sign-off separate.
  Report omitted cases and active policy differences. Do not force identical
  masks, root mounts or failure exits when doing so would lose protection.
