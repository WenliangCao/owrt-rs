# Recovery after interrupted publication

Current base: `4e0189f2466689b23777beb75d5b7b313ea6cf30` (includes #17).
Tested integration commit: `dce590380535e23ae71706052687ee9de5da42e0`,
tree `593e622f73ef43a83339616cbd876ea4eeeee95a`. Only this evidence
directory changed afterwards. Use the commands and controls at the PR head.

This is a **partial qualification**:
the index covers the repository; the executed fault campaign covers specific paths
in four components. It is not a claim that every external failure has been tested.

## What failed and what was checked

| Component and failure point | Observable consequence and repair | Check |
| --- | --- | --- |
| UCI, reparse of a locked base, then savedir replay | An error could shift a neighbor into the caller's slot or leave a fresh base missing the draft. Preserve the previous package until replay succeeds; install at the original index, including the override-directory identity. | Both commit and revert failed the original two-package fixture. A second override commit after repair now writes both list additions exactly once. |
| UCI, failed append or filtered rewrite | Do not consume the pending vector before a successful flush. Disarm the buffer, restore the old length or bytes under the same lock, distinguish failed restoration as Unknown. A directory in place of a draft no longer looks like a successful library revert. | 23 cuts (0 through 22) in **each** mode. Flush the prefix, leave the tail buffered, return a synthetic error, check exact old bytes including a non-UTF-8 byte, then perform a successful edit. This tests the locked-edit body, not every kernel errno. |
| rpcd, rollback after a partial snapshot directory becomes visible | Re-enumeration could forget a missing member or include an older file; zero-length originals could suppress valid delta restoration. Retain the successful backup's sorted package names, not an observed directory subset. | Config and delta for either of two packages missing separately; fifth case destroys the owner while waiting. Two failures, repair, duplicate completion per case. Check package bytes, stale-file exclusion, deadline, owner, event set and cleanup. An unrelated pending event is not lost. |
| odhcpd, A → partially installed B → A | Comparing only against A skipped the repair. Track names actually installed in the active directory, invalidate the shortcut on a successful mutation and defer new trigger launches while incomplete. | Last rename fails twice, then the intended set changes again. Check repaired A, removed temporary-generation names, ordinary next write skipped, partial removals retried and an unrelated file in a new directory retained. No callback process is started. |
| ubusd, interest update fails during dispatch | Treating a failed change as complete could leave no wakeup for queued data or persistent unwanted output readiness. Retry one interruption, propagate other errors to peer teardown and drain IDs produced by cleanup before waiting. | Fake registration closure: one hard error, repeated interruption, interruption then success, unchanged and absent IDs. Drain appends two generations of synthetic cleanup work. Checks the decision and worklist, not the kernel's epoll implementation. |

See [decision 0033](../../decisions/0033-recovery-after-partial-publication.md)
for compatibility choices. The new state is process-local. A rollback is not an
atomic multi-file transaction: readers may observe a prefix. A failed restore of
a UCI draft is **not** retry-safe by assertion. A completed revert filter may
already have changed disk even if the subsequent reload fails. The application
must reload to reconcile. The commit path assumes the existing advisory-lock
contract; concurrent pathname/inode races are not solved by this change.

rpcd retains the names of one active batch until confirmation or completion.
It retries missing snapshots, but cannot recreate destroyed backups. The
existing snapshot purge is best effort. A valid owner is checked again for
write access. After session loss the daemon restores only the configuration.
Only requeued notifications are held; previously delivered events cannot be
retracted. The old odhcpd callback, if running, can still observe a partial
generation. Names from a no-longer-active hosts root are not authority to
remove files in the newly selected root. These are not power-loss guarantees.

## Reproduction on a Linux build worker

Use the repository-pinned toolchain and lockfiles. The runs used rustc
1.100.1, huacnlee/cargo 0.103.0-1 (cargo 1.102.0), two jobs, no incremental
compilation, no dev/test debug info and a populated offline cache. No root
privileges, router, live control plane, network setup or package installation
are needed for these fixtures.

Use a private, writable **absolute path without dots** for `TMPDIR`. The UCI
`revert` fidelity fixture passes an external file's full path to `lookup_ptr`,
which treats dots as tuple separators. The default `mktemp -d` can produce
`/tmp/tmp.XXXXXXXXXX` and cause a spurious `NotFound`.

```sh
set -eu
rustc -V
cargo -V
export CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
TMPDIR=$(mktemp -d /tmp/owrt-recovery-XXXXXXXX)
export TMPDIR
focused() {
  cargo test --offline --locked --manifest-path components/rpcd/Cargo.toml -- \
    uciobj:: old_worker_completion entropy_failure_never legacy_thaw_fails thaw_and_touch
  cargo test --offline --locked --manifest-path components/odhcpd/Cargo.toml --lib -- \
    leases::tests::partial_host leases::tests::clone_from leases::tests::state_hostname \
    partial_pd_install interface_down_clears
  cargo test --offline --locked --manifest-path components/ubusd/Cargo.toml -- recovery_tests::
}
cargo test --offline --locked --manifest-path components/uci/Cargo.toml
focused
for component in uci rpcd odhcpd ubusd; do
  manifest="components/$component/Cargo.toml"
  cargo fmt --manifest-path "$manifest" -- --check
  cargo clippy --locked --offline --manifest-path "$manifest" --all-targets -- -D warnings
done
```

| Scope | x86_64 Linux | AArch64 musl under QEMU |
| --- | ---: | ---: |
| UCI | 60 (all default tests) | 28 (lib + commit_failure) |
| rpcd | 9 | 9 |
| odhcpd library | 5 | 5 |
| ubusd | 2 | 2 |
| Total passed | **76** | **44** |

Zero failures in these runs. Each test is counted once per platform, not again
for earlier filters or combined trees. Host UCI includes the compiled CLI
`revert` fidelity fixture with private config and draft directories. RPC and
lease tests use in-process helpers, file fixtures and synthetic route outcomes;
no bus listener, service invocation or actual link transition was required.
Replaying the complete host block in a fresh shell with no inherited `TMPDIR`
passed all 76 tests above, including `revert_cli_and_library_match_libuci_66127cd7`,
plus formatting and all-target Clippy checks for all four crates.

For the target subset, in the same shell with `SDK` pointing to the extracted
**OpenWrt 25.12.6 Filogic** SDK root, the installed AArch64 musl standard
library and qemu-aarch64 10.0.13:

```sh
(
  export STAGING_DIR="$SDK/staging_dir"
  toolchain=$(realpath "$STAGING_DIR"/toolchain-*)
  export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
  export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$toolchain/bin/aarch64-openwrt-linux-musl-gcc"
  export CC_aarch64_unknown_linux_musl="$CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER"
  export AR_aarch64_unknown_linux_musl="$toolchain/bin/aarch64-openwrt-linux-musl-ar"
  export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER="$(command -v qemu-aarch64)"
  export QEMU_LD_PREFIX="$toolchain"
  cargo test --offline --locked --manifest-path components/uci/Cargo.toml --lib --test commit_failure
  focused
)
```

### Falsification controls

[controls.py](controls.py) prints a patch, never edits the working tree. Apply
only in an empty, detached control checkout as below. Run the four negative
commands independently; nonzero exit alone is insufficient. Verify the named
assertion failures, not a build error. These are **deliberately failing**
controls, not tests to install on a running system.

```sh
base=4e0189f2466689b23777beb75d5b7b313ea6cf30
lab=$(mktemp -d /tmp/owrt-controls-XXXXXXXX)
git worktree add --detach "$lab/control" "$base"
python3 docs/reviews/recovery/controls.py > "$lab/negative.patch"
git -C "$lab/control" apply --check "$lab/negative.patch"
git -C "$lab/control" apply "$lab/negative.patch"
(
  cd "$lab/control"
  set +e
  cargo test --locked --offline --manifest-path components/uci/Cargo.toml --test commit_failure
  cargo test --locked --offline --manifest-path components/odhcpd/Cargo.toml --lib partial_host_generation
  cargo test --locked --offline --manifest-path components/rpcd/Cargo.toml -- rollback_retries_exact_members
  cargo test --locked --offline --manifest-path components/ubusd/Cargo.toml -- recovery_tests::
)
```

* Against baseline production UCI the adjacent-slot assertion failed with
  `commit=true` (repeat from a new checkout using `controls.py --revert-first`
  to see `commit=false`). The overlay equality failed; the unavailable draft
  produced `Ok(())` instead of `Err(Io)`. Existing staging failure still passed.
* Baseline odhcpd failed the assertion that returning to A performed a write.
  This transplant isolates the first failure without the later queued-trigger
  and additional-retry assertions.
* The rpcd and ubusd tests need the new private seams. These are **policy
  mutants**, not measurements of unmodified main. Replacing batch membership
  with a directory rescan failed on `files/a`. Swallowing registration errors
  returned success instead of an error. Replacing the worklist with the former
  take/drain/replace sequence visited `[1,2,2]`, missing `3,4`.

## Coverage and open work

[paths.tsv](paths.tsv) records 35 focused traces. [prefix-review.tsv](prefix-review.tsv)
covers every one of the 152 same-branch **lexical** candidates selected by the
index, grouped by 73 owners: 25 local/iterator, 9 fixture-only, 3 compatibility
boundaries, 11 review-only, 4 associated with focused checks and 21 open. The
notes distinguish what those checks did and did not hit. The two tables tag 75
distinct files; they are not additive coverage percentages.

On synchronization, all 149 retained pairs had the same endpoint lines
after relocation and whitespace trimming. The two former DNS filter sites
(P10/P11) now share one helper, recorded under P10. P73 covers the new
owned-reply transfer and P74 is a signal fixture. The change in the open
count is not evidence that two new production failures were repaired.

[summary.tsv](summary.tsv) groups the 1,128 tracked paths outside this evidence
directory (1,126 at base plus the decision and index tool). All 13 component
directories are indexed. [rust.tsv](rust.tsv) pins all 496 Rust files (257,170
lines) including tests, examples, standalone tools and fuzz targets. It records
rule hints, first lexical sites, manual evidence IDs or `open` and an independent
full-reading status. [full-reads.tsv](full-reads.tsv) pins the five complete
source reads claimed here. Other files are partial or inventory-only. No
full-project guideline or line-by-line conformance claim follows.

The four parsers see 8,943 Rust bodies, 180 Rust signatures, 652 shell, 446 C
and 425 Python functions. There are also 1,693 scope nodes (including 775 Rust
module items), 38,448 control nodes and 226,681 total site rows. Not every site
is fallible. The 30 parse-gap nodes span 16 paths (12 shell, 3 C, one Rust
template containing an index placeholder), none under `components/`. Bash is
only an approximation to ash. Build rules, embedded languages and non-parsed
inputs have file identities but no completeness guarantee.

Rebuild the full file/definition/site/edge TSVs in a clean checkout using
Python 3.12.16 and an isolated environment with tree-sitter 0.26.1,
tree-sitter-rust 0.24.2, tree-sitter-bash 0.25.1, tree-sitter-c 0.24.2,
tree-sitter-python 0.25.0. These are audit-only dependencies, not runtime
dependencies. Generated output is kept outside the source tree.

```sh
out=$(mktemp -d)
python3 tools/audit/recovery_ledger.py "$out" --check-prefixes
checks="$PWD/docs/reviews/recovery/SHA256SUMS"
(cd "$out" && sha256sum -c "$checks")
```

Coordinates are one-based lines and **byte** columns. A branch path records
control-node start and child start, not a logical path condition. Prefixes use
the most recent recognized mutation name followed by a non-overlapping `?`
or discarded Rust result in the same scope and syntactic branch. This misses
cross-branch, indirect, macro-expanded, concurrent, signal, and cross-process
effects and may flag harmless iterator operations. Reproducing the TSVs proves
coverage of these syntactic rules only. No timing, physical power-cut,
flash-wear, ABI, full-image C differential, Miri, or router qualification is
claimed. Frozen product inputs are not changed.

Priority open work includes resolver-source reload failure after state
replacement (P07), shutdown callback ownership on a failed kill/wait (P43),
and the distinction between fw4's cache and externally consumed state file
(F1–F2). These require a deterministic execution/compatibility oracle before
altering externally observable behavior. P72 concerns the separate tooling
process-owner path and is not included in this implementation. The full
guideline reading gate also remains open: the repository-pinned reference
SHA-256 `e69533b0541a5d185ad9d8304f5eb5cf4b033135b7046f89c499b6126dced3b6`
was checked; focused reads 1–72, 138–180, 251–299, 336–359, 2561–2598,
2783–2805, 2903–2935 covered failure policy, testing and dependency seams.

### Integration and historical receipt

The sole conflict with main was `components/odhcpd/src/leases.rs`. Retain
#17's borrowed `host_mapping` comparison before constructing any `HostFile`
text. Track successful renames and retire stale names separately in the
current directory. A partial write invalidates the comparison until a full
generation succeeds. The partial-publication fixture passes on both targets
and fails against the current main base as described above.

The original audit was based on `fc31d52b7e1cd81375a53bed5bc1b31dc8765db6`,
production tree `74d40fb422004ac7f4640e71e7d7d325fa4bb727`. To reproduce that
historical ledger use commit `80e0c49c6c9d781b3d1203851d54c47e4ec92ce7`,
including its own generator, controls and hashes (1,083 paths, 471 Rust
files, 151 pairs, 221,080 sites). Its dot-free host replay passed 75 tests;
the earlier SDK/QEMU subset passed 44. These are **not added** to the current
results. Main added a UCI renderer fixture in `components/uci/tests/show.rs`,
hence the extra host test. The target UCI selection remains library plus
`commit_failure`. The reproduction filters are unchanged.
