# Current producer and format95 Rust corpus retention

Fresh normal-view compiler captures and native/MCP qualification passed on all
three unchanged real-library inputs: itoa, Ryu and memchr. The current producer
and engine were frozen before the run; the exact old named compiler and provider
binary were retained. This is a current functional qualification, not a replay
of historical provider responses.

| Measure | AST | Compiler |
|---|---:|---:|
| Positive sites found / original positive sites | 502 / 570 | 552 / 570 |
| False positives | 0 | 0 |
| False negatives, retained | 68 | 18 |
| Common callable pairs found / reference pairs | 99 / 100 | 100 / 100 |
| Common false positives | 0 | 0 |

All **1183 labelled sites** (570 local positives, 613 external negatives) were
checked against both native and MCP outputs in each mode, on extraction format
**95**. The common cohort retains 110 callers and 314 labelled call anchors.
The compiler normalization still reports 20 unmappable graph rows; the complete
repository graph is not thereby qualified. All fresh definition answers matched
their pinned historical counterparts. No reference site, caller or common pair
was deleted. The separate `final-followup-retention.json` checks every old true
positive site and common pair against the final 2026-11-29 check_cfg follow-up,
not just aggregate scores: no old true positive was lost.

The remaining **18 positive misses stay in the original 570-site denominator**.
The additional [fresh independent THIR audit](../independent-thir/README.md)
confirms 96 of the unchanged 100 common pairs, retaining four unconfirmed pairs.
That independent subset is distinct from the larger SCIP site denominator and
does not establish a complete independent oracle, runtime dispatch correctness
or all Rust configurations. This run adds no independent competitor recapture.

## Inputs and boundaries

The private historical archive was restored using only the 74 source/manifest
files whitelisted by `real-rust-compiler-peers-2026-11-29/library-inputs.json`.
`restore-proof.json` records archive SHA256, each selected file and post-restore
inventory. Archive `.git` trees, binaries, links and other roots were not
restored. Restore uses create-new publication after all hashes pass. Unit tests
cover valid restore, no-overwrite, unsafe paths/links and hash failures.

Sources remain at `/private/tmp/rag-real-comparison-library-20261129/sources`;
this preserves their historically pinned absolute identity. Fresh captures run
against a disposable source mirror. Ryu explicitly opts into its build script.
Compiler identity is `nightly-2026-11-29`, rustc 1.102.0-nightly
(6181cc4f0 2026-11-28), executable SHA256
`a72932489e27561f17d6d3fc38abee3fdcdc15f13215fe2bf43b9c16302e3015`.
Provider identity and every frozen harness/binary input are in
`current-corpus.json` and `frozen-inputs.json`.

Each qualification store is newly owned and temporary; native export runs only
after its MCP writer has stopped. No production database was opened or modified.
Captures are persisted here only as `.json.gz`, so they cannot act as live
`.rust-semantics.json` artifacts during source ingestion.

## Reproduction and evidence

Use `scripts/restore_rust_library_corpus.py --help` for the exact archive/manifest
restore interface, then `scripts/qualify_current_rust_corpus.py --help` for the
fresh producer plus native/MCP runner. The recorded command JSON files preserve
the actual executable paths/options and exit statuses. Python harness source is
frozen under `harness/`; compressed captures, native graphs, scored cases and
MCP/native parity cases are retained per library. `retention-harness.py` contains
the final historical per-site/per-pair comparison and
`final-followup-retention.json` its successful result. `provenance.json` pins the
persisted files by SHA256.

This run occurred under heavy host load. Captured wall times are diagnostic and
**are not indexing-speed measurements or a speed comparison**. Quiet equivalent
work, controlled RSS, current competitor recaptures, broader independent cfg
qualification and the unresolved labels remain separate work; these results do
not close those gaps by changing a denominator.
