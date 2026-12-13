# Project instructions

Preserve active branches, uncommitted work and unmerged evidence. Archive retired
working material under an `archive/docs-YYYYMMDD` tag and index it in
`docs/ARCHIVE.md` before removal.

Never change a physical router without a separate explicit request and a verified
recovery path. Follow `docs/RELEASE.md` and `docs/RUNBOOK_AX3000T_RECOVERY.md`;
stock U-Boot does not automatically fall back. Keep private captures, firmware,
backups and secrets out of Git.

Use this file, then in-force decisions in `docs/decisions/README.md`, then
`docs/contracts/`. History is not policy. Replace obsolete rules by decision.

## Upstream compatibility

Identify callers and failure boundaries first. Match the exact image's observable
behaviour, including ordering and timing, not C internals. Check redacted runtime
evidence and run applicable C differentials. For a deliberate difference, record
the affected callers, behaviour and regression test in a decision. Never trade
soundness, recovery or bounded resource use for compatibility or speed.

Justify limits and performance work with device measurements. Compare reproducible
workloads to the release (and C for claims against it); quantify trade-offs and
call sub-floor effects unresolved. For research or difficult debugging use
`docs/RESEARCH_GUIDANCE_FROM_FABLE.md`.

Performance claims need a committed benchmark that reproduces them with one
command. Device end-to-end results outrank microbenchmarks.

Kernel, device tree and driver changes are in scope when a problem measured on
the device justifies them. Prefer configuration and focused patches to rewrites.

## Dependencies

Prefer std and rustix. Justify added crates by risk, code saved and size. For
Rust changes use `docs/RUST_GUIDELINES.md`. Build only on `ssh oracle` or CI;
the Mac is for editing and formatting. Check that `cargo -V` reports
`huacnlee/cargo` (except decision 0020's frozen product). Never override the
target directory or clean the shared cache.
