# Project instructions

Act as a senior systems engineer. Prefer small, explicit, maintainable changes.

Clean up obsolete task branches after their work is merged or retired. Before
deletion, preserve required unmerged changes and evidence commits under durable
refs. Keep active task branches and uncommitted work intact.

## Which rules apply

This file outranks every other document in the tree. Below it come the decisions
marked in force in `docs/decisions/README.md`, then `docs/contracts/`. Anything
listed in `docs/ARCHIVE.md`, and any superseded decision or clause, has no
authority: read it as history. When a rule blocks a better design and its stated
reason no longer holds, change the rule with a decision instead of working
around it. Every limit (size, count, time) must name the measurement or
constraint it comes from.

## Evidence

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
- Keep firmware images, extracted files, device dumps, backups and secrets out
  of Git. Commit only tooling, manifests without secrets, and derived reports.

## Upstream compatibility

The upstream C implementation defines externally observable behaviour: wire
formats (ubus/blobmsg, netlink seen by other processes), command output and
exit codes, configuration semantics, files written, and the ordering and
timing that callers rely on. Rust replacements must match it, verified by
differential tests against the C oracle where one exists. "Frozen" in a contract
means this observable behaviour, never an implementation technique.

Internal structure is free. Use idiomatic Rust data structures, control flow,
ownership and error handling; do not mirror C functions, globals or layouts
for their own sake.

Diverging from upstream behaviour is allowed when the C behaviour is a defect,
but only deliberately: record a decision in `docs/decisions/` that names the
callers, the observable change and the test that pins it. A silent divergence
is a bug even when every test passes.

## Performance work

- Pick targets by measured cost on the router, not by component or by how a
  microbenchmark looks. A component with no hot spot needs no rewrite.
- Performance claims need a committed benchmark that reproduces them with one
  command, measured at the cardinalities the device actually has. Device
  end-to-end measurements outrank microbenchmarks.
- Compare with the currently released version. Compare with the C original as
  well when claiming an advantage over it. Older Rust baselines are not a gate.
- Correctness, security, recovery and unbounded growth are hard gates. A small
  CPU, latency or memory regression is a trade-off: state its absolute size and
  why it is worth it. Not every metric has to win.
- An effect below the measurement floor is "unresolved", not "no effect". Small
  behaviour-preserving gains may be combined and judged together.
- No component is frozen. Reopening one needs a new measurement or hypothesis.

## Dependencies

Prefer `std` and `rustix`. Add another crate when it removes more risk or code
than it brings; record its size and why in the change. There is no zero-crate
rule.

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

## Building

Run Rust build, check, test, benchmark and lint commands with plain `cargo` on
`ssh oracle` or in CI, after checking that `cargo -V` reports `huacnlee/cargo`.
Never use `mbx`, never override the target directory, and never delete `target/`
or run `cargo clean`. The only exception is a frozen product whose spec declares
stock Cargo (decision 0020). The Mac is an editing host: edit, use git, run
`cargo fmt`, and create no build targets there.
