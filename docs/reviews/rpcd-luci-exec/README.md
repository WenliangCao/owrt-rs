# LuCI RPC subprocesses: actual ubus, controlled helpers

[Decision](../../decisions/0054-rpcd-luci-exec.md) · [Cases](cases.csv) ·
[Guest effects](guests.csv) · [Reference argv](argv.txt) ·
[Guarded guest program](../../../components/rpcd/examples/luci_exec.rs)

Base 4e099f8d93581a6b982babdff54588fa8ff59e05. Tested components/rpcd
tree 3ba186f398a41cc554b35b97d3fea846465920f4. No firmware build,
package selection, deployment or physical router. GitHub host tests
are separate from the following noncanonical Linux CI + ARM64 guests.

## Reproduction

| Input | SHA-256 |
| --- | --- |
| H: OpenWrt 25.12.6 Filogic AX3000T | 286dbbaf16588c22daeaf6dbc8ca02573a1c30fbeb8592e3ba58b865c8726043 |
| V: owrt-rs v0.4.1 same model | e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38 |
| OpenWrt 25.12.6 armsr armv8 generic kernel | 2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0 |
| Unchanged main ARM64 rpcd | 51fc905b51481024df5f80bf40807869148d76d092c787611d23b4ed4c9f3b53 |
| Candidate ARM64 rpcd | 20482028734ad86afdf51be252586cfc8297b5bfecc738503a782c6cccb9e177 |
| ARM64 luci_exec fixture | 02639936c3195f039d2808dca4083c9c03666fee98ce22434d0b161e34744010 |

In approved CI with huacnlee/cargo 0.103.0-1, rustc 1.100.1 and the
Filogic SDK. Configure the Rust target, SDK C compiler and QEMU runner:

```sh
cargo -V | grep huacnlee/cargo && make check-toolchain || exit 1
m=components/rpcd/Cargo.toml
a=aarch64-unknown-linux-musl
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$TOOLCHAIN/bin/aarch64-openwrt-linux-musl-gcc"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER=qemu-aarch64
cargo fmt --manifest-path "$m" -- --check
sh tools/cargo.sh clippy --locked --all-targets --manifest-path "$m" -- -D warnings
sh tools/cargo.sh test --locked --manifest-path "$m"
OWRT_RPCD_UMASK_TEST=1 sh tools/cargo.sh test --locked --bins --target "$a" --manifest-path "$m" -- --test-threads=1
sh tools/cargo.sh build --locked --release --target "$a" --manifest-path "$m"
sh tools/cargo.sh build --locked --release --target "$a" --manifest-path "$m" --example luci_exec
```

Host and user-mode SDK/QEMU: 101/101 each (baseline 98). Unregistered
ARM64 under user emulation could not re-exec the umask test on unchanged
main. The serialized command runs its child body; additionally run the
unmodified ARM64 test ELF in the full-system guest with no override:
`--exact file::tests::write_respects_umask_and_masks_special_mode_bits --test-threads=1`.
Both main and candidate passed including actual re-exec.

Use fresh QEMU virt, TCG cortex-a53, two CPUs, 256 MiB, serial, no NIC,
no disks, RAM initramfs from each public root, no firmware, modules or
private files. Add `owrt_trial=1` to the kernel command line; mount proc
and sysfs, set hostname Atlas, create /etc/disposable-integration containing
`ram` plus LF. Use only lo, synthetic system config section core (timezone
GMT0, hostname Atlas), empty board object and no Wi-Fi or DHCP settings.
Stage system.@system[0].zonename=Europe/Berlin via UCI. In the volatile
guest only, put the example at /native/luci-exec and hardlink it to the
seven TOOLS paths in the example in place of any original helpers.
Use a regular mode-0640 fstab containing `synthetic-before` plus LF.

Start ubusd, procd with an empty init directory, rpcd and netifd; wait
for luci, uci, session and network.interface.loopback. Run the absolute
/native/luci-exec path once. Replay against original /sbin/rpcd (H is
C + actual ucode; V is an earlier Rust), unchanged main and candidate.
Also compare V main/candidate with /bin/sh moved aside **after** startup.
Restore it, remove only the guest's block stand-in, put the same 17 bytes
back in fstab and call luci.setBlockDetect one more time. Record status,
file bytes, mode and hidden temporary files. Discard the entire VM.
Neither clock nor storage nor a real init service is changed. The one
setPassword probe is an invalid-type rejection, not a credential change.

## Results

The CSV uses `ubus-status:equivalence-class` **per row**. Compare typed
JSON (ignore object member order, not array order) and status together
over 35 calls to 21 methods per guest. Of these, 32 are full comparisons.
For the three live values check an integer epoch, the same mounts with
0 ≤ available ≤ free ≤ size, and nonempty top rows with the same eight
string fields including a /sbin/rpcd command. Empty process output is
distinct, not normalized away. Hash exactly the ordered argv lines plus
LFs shown in argv.txt. The 17 recorded helper calls are not a count of
all executed processes; features and top still use actual image binaries.

* H original vs new: **35/35 ubus statuses, 34/35 response comparisons**
  and identical argv. One deliberate reply change, row 34, rejects empty
  successful detection. In addition to that reply, compare the actual
  filesystem effects below.
* Versus unchanged main on each root, three corrected responses (23–25):
  stray title after a space now null, 16+ VLAN count a string "16"
  instead of the integer fallback, and 1000baseT parsed as 1000. Ignore
  a nonnumeric VLAN heading, keep following ports, stop at a numbered
  VLAN. All three replies match H, including primitive types.
* V v0.4.1 also used switch0/eth0 for omitted arguments and took the
  extra interface path when mode was omitted. Current main and the new
  candidate agree with H: no default mode, literal null for missing names.
* Shell withdrawal on V: main changed **15/35** replies and lost all 17
  fixture calls. Candidate: **0/35** changes, 17/17 fixture calls in the
  same order. This isolates the plugin boundary, not startup, shell-based
  service bodies, other rpcd objects or the whole image. The read-only
  feature flags differ between roots, so compare each to its own baseline.
* H, V and main: partial nonzero exit left seven bytes ("partial"), empty
  success zero, missing helper zero. All had started at 17. Candidate on
  both roots: **17/17/17 bytes preserved**, all three results false,
  success installed exactly 14 bytes, mode 0640 and no hidden temporary
  file. Responses are not the same thing as persistent effects. The
  host/SDK tests additionally compare preserved and installed contents.
* The ARM64 release ELF was 1,315,072 B on both main and candidate;
  x86-64 release 1,304,416 → 1,304,232 B. Not image footprint or speed.
  No claim about real flash durability, CPU, radio behavior or latency.

## Remaining boundary

The plugin still reads version.uc and zoneinfo.uc **as data** and calls
uci for the active zone. In a separate V run, withdrawing the ucode tree,
plugins and interpreter reduced 445 timezone entries to zero and made
both version values null on V and main. This is not fixed by removing
command strings; it needs an independent metadata migration. A failed
probe is not an excuse to remove the real external helpers either.

Hardware gate (not run): on an authorized disposable board, budget
30–45 minutes plus recovery. Pin versions and identical configs. Compare
stock, release, only the candidate rpcd and rollback. Use the real LuCI
read-only process, feature, switch (where available) and realtime views;
check latency distributions and rpcd/child CPU and RSS with identical
inputs. Check a disposable service action and its failure path. Test
mount detection only on disposable storage with backed-up configuration,
never against the daily fstab. Stop for any changed permissions, unrelated
file edits, missing service, wrong reply or action order. Restore image
and config and repeat reads; do not run the guest fixture on the router.
