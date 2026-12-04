# Project instructions

Act as a senior systems engineer. Prefer small, explicit, maintainable changes.

Clean up obsolete task branches after their work is merged or retired. Before
deletion, preserve required unmerged changes and evidence commits under durable
refs. Keep active task branches and uncommitted work intact.

Do not build Rust code on this Mac. Run all Rust builds, tests, and benchmarks on the remote Linux host (ssh oracle) or in CI. On the Mac, only edit code, use git, and run cargo fmt. If a quick local cargo check is truly needed, use one shared CARGO_TARGET_DIR for all worktrees and run cargo clean afterwards; never leave target/ directories in worktrees.

This project is evidence-first:

- Treat the exact OpenWrt image as the deployment specification.
- Treat its matching upstream source revision as the behavioural reference,
  not as a structural template (see "Upstream compatibility").
- Treat redacted runtime observations as the behavioural authority.
- Do not import the previous project's code or abstractions wholesale.
- Do not design a replacement component before identifying its existing
  interface, callers, failure boundary and compatibility requirements.
- Kernel, device tree, kernel configuration and driver changes are in scope
  when a problem measured on the device justifies them. Prefer configuration,
  device-tree changes and focused patches over rewrites. Before deploying any
  kernel-side change, confirm the recovery path for an image that does not
  boot: the stock U-Boot does not fall back to the other slot by itself (see
  `docs/RUNBOOK_AX3000T_RECOVERY.md`).
- Never modify or flash physical router state without a separate explicit user
  request and a verified recovery gate.
- Wi-Fi management is authorized; a LAN cable is not a deployment prerequisite.
  Verify offline backups, artifact identities, automatic rollback and client
  health before confirming a deployment.
- Performance claims need a committed benchmark that reproduces them with one
  command, measured at the cardinalities the device actually has. Device
  end-to-end measurements outrank microbenchmarks.
- Keep firmware images, extracted files, device dumps, backups and secrets out
  of Git. Commit only tooling, manifests without secrets, and derived reports.

## Upstream compatibility

The upstream C implementation defines externally observable behaviour: wire
formats (ubus/blobmsg, netlink seen by other processes), command output and
exit codes, configuration semantics, files written, and the ordering and
timing that callers rely on. Rust replacements must match it, verified by
differential tests against the C oracle where one exists.

Internal structure is free. Use idiomatic Rust data structures, control flow,
ownership and error handling; do not mirror C functions, globals or layouts
for their own sake.

Diverging from upstream behaviour is allowed when the C behaviour is a defect,
but only deliberately: record a decision in `docs/decisions/` that names the
callers, the observable change and the test that pins it. A silent divergence
is a bug even when every test passes.

## Documentation lifecycle

The working tree keeps only documents that describe current behaviour or the
current deployment, decisions still in force, or files referenced by code,
tests, CI or packaging. Round reports, reviews, resume notes, prompts, plans
and raw evidence are working material: once their conclusions are recorded in
`docs/contracts/`, `docs/decisions/` or a component status page, archive them.
Tag the last commit that carries them as `archive/docs-YYYYMMDD`, remove them
from the tree, list what moved and how to retrieve it (`git show
<tag>:<path>`) in `docs/ARCHIVE.md`, and fix every reference left behind.
Never delete working material without that tag and index entry.

## Research method

Before any performance research, algorithm research, or difficult debugging,
read `docs/RESEARCH_GUIDANCE_FROM_FABLE.md`. Before each experiment, apply its
pre-experiment checklist.

## Rust development standard

All Rust development, refactoring, reviews and maintenance follow Microsoft's
[Pragmatic Rust Guidelines](https://microsoft.github.io/rust-guidelines/agents/all.txt).
Read `docs/RUST_GUIDELINES.md` before Rust work; it records the reviewed upstream
revision, project applicability, review gates and incremental adoption priorities.
Consult the relevant official rules when changing a subsystem. Apply them to new
and changed code; improve existing code in focused, behavior-preserving steps.
Do not turn guideline adoption into unrelated rewrites or dependency churn.
Soundness requirements admit no compatibility exception.

Run Rust build, check, test, benchmark and lint commands with plain `cargo`
(huacnlee/cargo) on `ssh oracle` or in CI; never use `mbx`. The Mac remains
an editing and formatting host; do not create local build targets for this work.
