# Rust compiler backend and pinned competitor checkpoint, 2026-11-29

Optional source-pinned rust-analyzer definitions now participate in the runtime
Rust graph. Six handwritten occurrence/definition labels distinguish same-name
inherent methods, trait declarations and trait implementations. This is a
purpose-built regression cohort, **not representative precision/recall** and not
the earlier fixed 1183-label acceptance corpus.

| Mode | Exact target sets / 6 | Wrong local targets | Missing local targets |
|---|---:|---:|---:|
| rag AST | 3 | 0 | 3 |
| rag + rust-analyzer snapshot | 6 | 0 | 0 |
| Codebase Memory MCP v0.12.1 fast | 2 | 4 | 0 |
| GitNexus pinned 1.6.12 graph | 1 | 1 | 4 |
| RAGRAF pinned Rust extractor only | 0 | 0 | 6 |

RAGRAF's row is **extractor-only**: it emits six external heuristic call targets;
its full catalog/resolution/Joern pipeline was not measured. It must not be read
as a score for its entire product. Current RAGRAF supports Rust AST tags; the old
Rust text-only comparison is outdated.

Our compiler recovers destructured struct/tuple receivers while retaining trait
contracts and explicit UFCS targets. CBM resolves the inherent User calls to the
same-name trait implementation; its generic/UFCS calls select Other's method.
Two records have confidence .55 and candidate count3: counted as wrong emitted
local graph targets, **not claims that CBM labels them proven**. GitNexus emits
typed Other correctly and UFCS to the trait declaration rather than implementation;
remaining four expected local relations are absent. GitNexus source-ingestion
integrity is reported separately from semantic resolution accuracy.

`labels.json` in `tests/fixtures/code-intelligence/rust-compiler` is the independent
label source. Definition line anchors, not just names, decide correctness.
`comparison.json` retains normalized results; `rag-labelled.json`,
`cbm-labelled-anchored.json`, `gitnexus-labelled-calls.json` and
`ragraf-labelled-extractor.json` retain raw graph answers. GitNexus line numbers
are zero based; CBM and rag definition lines are one based. Executed Rust fixture
values pass independently (`fixture-test.log`); execution alone is not the oracle
for the static definition labels.

## Backend lifecycle evidence

`capture.rust-semantics.json` and `labelled.rust-semantics.json` were created by
real rust-analyzer LSP, not handwritten provider responses. `smoke.json` records
real stdio MCP: AST unresolved → User::save, exact source identity/provenance,
warm no-op, stale query guard, source-hash rejection, immutable before/after edge
diff and hash restoration. Provider metadata is provenance, not attestation.
The native history regression checks no-op and forced full-binding equivalence.
Final library suite: 699 passed, zero failed, one ignored; focused compiler filter:
7 passed (5 new compiler tests plus 2 existing cfg tests). Four Python protocol/
configuration tests, strict library Clippy and binary build pass. Logs and
`checks.json` retain the verification scope.
See [contract](../../code-intelligence/RUST_COMPILER_BACKEND.md) for admission,
limits, invocation and unqualified compiler cases.

## Timing boundary

`timings.json` contains three repeated unchanged-source CLI invocations against
existing indexes. CBM fast: 1.713 / 2.900 / 1.660 s; GitNexus graph:
5.581 / 6.003 / 6.098 s. **These are diagnostic wall times, not a fair indexing
speed ranking.** CLI/daemon startup is included; GitNexus's non-git mode disables
incremental commit tracking. CBM fast, GitNexus graph/community and rag mock-search
indexing perform different work. Full RAGRAF service timings and cold/change/RSS
measurements are absent; compiler capture cost is separate and not included.

All clients and databases ran locally on Apple M4 Max, 16 cores, 128 GiB, aarch64
macOS; no container/server. Concurrent Rust builds were present. Exact pins,
versions, release binary digest and configuration are in `manifest.json` and
`cbm-download.json`. GitNexus was built locally; CBM official archive digest was
verified before execution. No agent configuration install, production database
access, production restart or external message was performed.

## Reproducing lifecycle checks

Copy `tests/fixtures/code-intelligence/rust-compiler-lifecycle` into an owned
temporary directory; capture it using the backend contract command, then run
`python3 scripts/smoke_rust_compiler.py BINARY ARTIFACT NEW_REPORT.json`.
For six-label scores use `rust-compiler` fixture and
`qualify_rust_compiler_labels.py BINARY ARTIFACT LABELS NEW_REPORT.json`.
Artifacts pin absolute roots, so recapture after relocating source.

## Remaining acceptance

Run the fixed real-repository corpus through this backend and peers, with
independent labels and false-target negatives; qualify workspace/target/features,
external/generated dependencies and test view; collect controlled equivalent
cold/no-op/body/signature/manifest/RSS workloads. Broader compiler rename,
execution/subsystem maps, runtime-covered Rust test selection, unified diff
workflow, data-flow/visual explorer and remaining original ten requirements stay
open. Shared source changes from another chat are not attributed to this work.
