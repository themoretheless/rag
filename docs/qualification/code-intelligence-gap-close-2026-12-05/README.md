# Code-intelligence gap-close — 2026-12-05

Status: **partial; original ten requirements and supplemental milestones remain the scope**. Functional additions below have connected runtime evidence. Controlled comparative performance, broader independent configuration acceptance are not implicitly closed.

## Verified functional changes

| Tracker | Result | Evidence |
|---|---|---|
| S-01/G-01 | Compiler capture Unicode coordinates, explicit build-script consent, actual final-control report audit; format95 normal/tests view | [Compiler](compiler/README.md), actual test-view smoke10/10 |
| S-02/G-02 | Bounded source-backed execution and structural component maps, stale/project/ambiguity/work guards | [Native maps/Git](native-maps-git/), [actual MCP](code-maps-mcp/) |
| S-03/G-03 | Explicit offline LLVM per-test collector and admitted source/config-pinned coverage in affected_tests | [Actual format95 runtime](runtime-coverage-final95/) |
| S-04/G-04 | Dedicated read-authorized HTTP map/source/impact/path/changes routes; graph/source explorer and Git investigation | [HTTP/browser evidence](../code-explorer-2026-12-05/README.md),9/9 rendered checks |
| S-05/G-05 | Sparse source projection charged once, exact file/byte budget regressions; additive API signature/body classification | [Actual red/green native evidence](native-maps-git/) |

The native LLVM query executes no compiler or tests. Only the explicit collector executes instrumented tests in its disposable mirror. Coverage does not establish complete discovery, runtime dispatch or safe omission of other tests: safe_to_skip_unlisted_tests remains false. Compiler test view is deliberately restricted to an ordinary self-contained library; no workspace-wide cfg(test) or global sysroot test flag is introduced. Component maps describe structural connectivity, not proven subsystem architecture.

## Current real Rust accuracy

Fresh captures on unchanged itoa/Ryu/memchr with the exact pinned compiler/provider and current format95 native/MCP pair preserve all1183 original labels. AST502/570, compiler552/570, zero false local targets, no lost previous correct sites. Original18 missing positive sites remain in the denominator. Common callable pairs: AST99/100, compiler100/100. This is reference correspondence, not an independent full Rust oracle. [Corpus report](corpus/README.md) retains raw scores and per-site/per-pair retention.

Separate fresh Rustc THIR verifies96/100 common callable pairs by source body/call anchors: itoa5/5, Ryu14/14, memchr77/81. Four pairs remain unconfirmed, with zero observed disagreements among mapped pairs. No name-based guessing or denominator reduction. [Independent audit](independent-thir/README.md).

Peers were not independently recaptured in this checkpoint; historical pinned peer results remain historical. No current superiority or speed ranking follows.

## Baseline, validation and provenance

Initial HEAD b85f068, main, clean worktree. Baseline workspace tests passed (1857 passed,4 ignored); all8 original Python script suites passed. Final current-source gates pass:1880 workspace tests,0 failed,4 ignored; strict workspace/all-target and UI no-default Clippy;13 Python suites (optional parser environment included),272 frontend tests, Svelte check/lint/build,3 retrieval gates and changed-file Rustfmt. Commands and machine results are in checks.json; shellcheck was unavailable and no shell scripts changed. Linux/MSRV/legacy/external-DB and release-push CI jobs were not run locally. The development binary receipts pin actual executed artifacts, not an atomic source checkout: agents shared the working tree during builds. The real corpus froze its producer/engine inputs before execution. Historical November qualification files were preserved.

This checkpoint used isolated temporary stores; production database access was only through the existing single MCP writer for required knowledge synchronization. No installed executable replacement, commit or push. The concurrently appearing docs/OPTIMIZATION_PLAN_20261205.md is unrelated, preserved and excluded from this task's ingestion.

## Full requirement ledger

| Original requirement | Current acceptance boundary |
|---|---|
| 1 Cargo graph | Captured configured supported subset; stale/history/project guards covered by native workspace tests. Full Cargo multi-unit/build semantics remain unqualified. |
| 2 Receiver inference | Existing bounded static inference plus admitted compiler targets; unchanged real corpus retention verified. All Rust expressions/owners are not claimed. |
| 3 Traits/generics | Existing declaration/UFCS/bounds/associated-type supported subset; compiler/runtime dispatch completeness remains unqualified. |
| 4 Quality corpus | Current1183-site retention and independent96/100 common-pair subset verified; broader independent configurations remain open G-07. |
| 5 Git impact | Existing working/staged/commit path connected to HTTP/UI; sparse boundary defect repaired and API delta classification verified. |
| 6 Affected tests | Existing static recommendations plus explicit admitted LLVM evidence verified; safe omission remains false. |
| 7 Symbol paths | Native source-backed typed bounded path reused by actual HTTP/browser cross-file workflow. |
| 8 Index performance | Incremental implementation exists; controlled equivalent-work change/RSS/competitor acceptance remains open G-06. |
| 9 Rename | Existing guarded preview/apply supported subset; workspace regressions are the current-source gate, no new universal rename qualification. |
| 10 Infrastructure | Existing captured provider subset; live-system/runtime completeness is not claimed. |

Supplemental runtime compiler, maps, coverage selection and visual/diff workflows have actual evidence above. Supplemental data-flow uses existing qualified Python value slices; complete multi-language CPG/alias/heap/control-flow and representative acceptance are still outside the proven subset. Passing a local subset never changes these boundaries into whole-plan completion.

## Gap audit and open scope

Two gap rounds found and corrected actual admission/coordinate/report defects, root-only test-view wiring, sparse double charging, HTTP denied-root status and graph-arrow clipping. The final round checks entrypoints, output wiring, unchanged assertions, diff hygiene and complete validation results. Existing original-plan features (paths, rename, infrastructure, static tests, Python slices) are not relabelled as newly implemented. Their documented supported subsets and unqualified compiler/CFG/CPG/corpus boundaries remain explicit.

G-06 remains open: [measurement-admission.json](measurement-admission.json) rejected all three quiet-host samples (16 logical cores, load around152–156, competing processes). This is an admission gate, not a benchmark. No foreign jobs were stopped. Quiet identical-work cold/no-op/body/signature/manifest and RSS measurements, including current competitors and compiler generation cost, remain required.

G-07 remains open:96/100 independent common pairs and the original1183-site retention are verified, but four unconfirmed pairs,18 original positive misses and broader test/feature/target/workspace configurations do not constitute complete independent acceptance. General compiler/macros/heap/alias/CFG/CPG coverage is not claimed.

## Knowledge synchronization

Wiki checkpoint was merged with CAS from revision29 to30 and read back successfully.

**Closed 2026-12-05 21:41 +04.** The queue drained and the connected writer confirmed the
same paths that were blocked at checkpoint time, verified by readback through the running
gateway rather than a direct database open:

- `docs/RAGRAF_FEATURE_MATRIX.md` chunk 0 returns the checkpoint paragraph that only exists
  in the working tree ("2026-12-05 current-runtime checkpoint: format95 adds…").
- `Cargo.toml` chunks contain the `rag-rust-coverage` `[[bin]]` entry added in this work.
- `docs/ROADMAP.md` chunk 0 carries the `OPTIMIZATION_PLAN_20261205.md` successor line.
- `src/http_api/auth.rs` chunk 92 carries the `code_navigation_policy_tests` module.

`.rag/pending-ingest.txt` (a symlink to `~/.local/share/rag-mcp/cron/pending-ingest.txt`) is
now empty; the store reports 83042 documents with `rag` wing at 1022 and
`fts_stale: false`, `embedding_manifest_match: true`. The statement above about 69 queued
paths and historical readback described the checkpoint moment, not the current state. No
direct production database open or embedding configuration change was used.

### `http_allowlist_final_fix_pending_rebuild`

`code-maps-mcp/checks.json` and `runtime-coverage-final95/checks.json` keep
`http_allowlist_final_fix_pending_rebuild: true` because those captures were taken against the
binary that is still running: it predates `/v1/code/*`, so `/v1/code/map` answers `404` on the
live listener while `/v1/status` and `/v1/graph` answer `200`. The flag is left as recorded — the
shared gateway was not restarted or replaced from this session.

The evidence gap it described is closed differently: `src/http_api/auth.rs`
(`code_navigation_policy_tests::captured_code_routes_enforce_bearer_roles_through_the_gateway`)
mounts `api_router` behind `authenticated_gateway_layers` exactly as the listener does and asserts
each code route returns `401` without a bearer, `200` for a read token and `403` for the same read
token on `POST`. The policy is therefore covered by `cargo test --workspace` in CI instead of by a
one-off restart probe. The flag only needs a live re-probe once the deployed binary is updated.

The invoked [tmtl-gap-close skill](/Users/themoretheless/.skills/skills/tmtl-gap-close/SKILL.md) requires: “Останавливаться только на настоящих блокерах”. Of the two blockers recorded at checkpoint time, only controlled performance remains: it needs an admitted quiet host (G-06). Source synchronization completed and is no longer a blocker. The broader quality boundaries remain open independently of that blocker.

### `final_regate_2026-12-06`

Full CI gate set re-run on the final working tree after the last round (S-04 gateway auth test, S-05
record-cap accounting, S-06 coverage-command deadline, S-08 Git change-kind labels):

- `cargo +stable test --workspace --locked` — 1883 passed, 0 failed, 4 ignored (22 targets).
- `cargo +stable clippy --workspace --all-targets --locked -- -D warnings` — exit 0.
- `cargo +stable clippy -p rag-mcp-ui --no-default-features --all-targets --locked -- -D warnings` — exit 0.
- Three retrieval eval gates — exit 0, `failed_thresholds: []` in each.
- `for test in scripts/test_*.py; do python3 "$test"; done` — 14 suites, 0 failures.
- `rustfmt --edition 2024 --check` over all 17 changed/new Rust files — exit 0.
  `scripts/check-fmt-changed.sh` prints “no Rust lines changed” locally because it only diffs
  `merge-base..HEAD`, so it cannot observe an uncommitted tree; the direct check is the substitute evidence.
- Frontend: `npm run check` 0 errors and 0 warnings, `npm run lint` exit 0, `npm test` 273 passed in 38
  files, `npm run build` exit 0.
- `shellcheck scripts/*.sh` was **not executed**: the binary is not installed on this host (exit 127). No
  shell script changed in this round.

Two gate failures in this run were fixed at the cause: an unused `io::Read` import left behind by the S-06
rewrite of `src/bin/rag_rust_coverage.rs` (Clippy `-D warnings`), and two `exactOptionalPropertyTypes`
errors in the new `GitInvestigation.test.ts` cases, fixed by building the fixture from a typed
`CodeGitChange` constant instead of spreading `changes[0]` under `noUncheckedIndexedAccess`. One `npm test`
run was killed externally after two files with no assertion output; the repeat run passed 273/273.
