# System entropy: pre-measurement contract

Freeze before timing: main aa7cd38a452de9c5e2530d6ffd92957add0d7fe1,
released AX3000T v0.4.1 files, OpenWrt 25.12.6 SDK for Filogic, Cortex-A53
release, and isolated AArch64 guests. This is a staged candidate, not an
image default. No host seeding, hardware access, export of random bytes,
seed files, entropy samples or guest storage. No seed content in traces,
failures, fixtures or logs. Do not equate SHA-3 KAT, health checks, byte
counts, apparent randomness, elapsed time or VM startup with a lower bound
on entropy. Do not enable positive credit on that basis.

* Baseline: use the **shipped** /sbin/urngd, /usr/bin/getrandom,
  /sbin/urandom_seed and /lib/preinit/81_urandom_seed; never substitute a
  debug or host rebuild. Test same shell, UCI, procd launch contracts and
  paths in disposable roots. Compare native + archived fallback, restored,
  and no-backup experimental profiles. Compare a separate applet ELF and a
  UCI-sharing link; process lifetimes remain separate. Use identical file
  trees outside those paths, identical deterministic compression settings,
  and separate package metadata and image/kernel overhead from rootfs cost.
* Expected work: urngd always attempts one 64-byte conditioned read,
  polls only until ready, and is expected to sleep indefinitely thereafter.
  There may be **no idle savings**. Test this via process CPU, context
  switch and memory deltas over a fixed >=2 s ready interval. Verify
  signal handling and failures. Measure RSS/PSS when exposed, else name the
  limitation. Do not time the collection algorithm as a quality test.
* getrandom: 1, 512 and 65536 bytes, output to /dev/null, blocking flags,
  whole child lifetimes including exec. No speedup expected. Measure CPU,
  elapsed and high-water RSS; verify byte counts at and around 256 and 512,
  tty, invalid, partial, interrupted and failed operations separately.
* Seed: custom and missing default save, existing default and no custom,
  preinit load. Expected opportunity is removing repeated uci, touch, chown,
  chmod, getrandom, mv and cat execs. Extra checks and durability may cost
  more than they save. Use disposable filesystems only; measure child work
  inclusively. Distinguish builtins from actual execs. Record allocation
  requests with instrumentation separately from uninstrumented timing, name
  missed paths. No extrapolation to flash lifetime.
* For timings use paired ABBA order with at least three blocks; report
  medians, within-version dispersion and repeat order effects. No win if the
  direction reverses across blocks or the change is below the larger of 5%
  and 3x the larger relative within-variant MAD. Even a clear guest change
  is not AX3000T evidence. Include adverse results and unresolved metrics.
* Compare exact observed status, length, diagnostics, mode/ownership,
  hook order, selection and recovery; intentionally stricter paths must be
  recorded. Deterministic models exercise failures and accounting only.
  Include independent negative controls, verify gates reject incomplete
  inputs. Physical deadline: no activation until real cold-boot readiness,
  health, storage persistence and rollback are independently qualified.
