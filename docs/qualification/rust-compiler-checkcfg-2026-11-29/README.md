# Rust compiler check_cfg and capture scheduling — 2026-11-29

Same pinned library sources, frozen optimized format92 server, native exporter,
original 1183 labels and local Apple M4 Max / macOS27.3 environment as
[the primary peer report](../real-rust-compiler-peers-2026-11-29/README.md).
No Rust runtime rebuild, production benchmark DB access or executable replacement.

## Capture

Each cell is a median of three fresh rust-analyzer processes and disposable
mirrors. Baseline: window1/LRU128. Candidate: window16/LRU512. Alternating order;
OS caches not flushed; no overlap between these runners' timed workloads.
External busy-machine activity is retained in capture-runs.json. All six captures
per repository have exactly equal input/configuration/provider/definition answers.
For itoa/memchr these also exactly equal the preceding frozen snapshots.

| Repository | Baseline, s | Candidate, s | Observed reduction |
|---|---:|---:|---:|
| itoa | 97.419 | 64.262 | 34.0% |
| ryu | 95.221 | 55.760 | 41.4% |
| memchr | 33.687 | 42.547 | -26.3% |

The candidate is opt-in: `--request-window 16 --syntax-cache 512`. Defaults
remain window1/LRU128 because memchr regressed in these controls. This is a
measured configuration option, not a qualified universal speedup.

The timed cohort precedes normalization of random temporary package-id provenance.
Final producer controls (separate, not pooled into timings) capture Ryu twice with
exactly identical artifact bytes and the same definition answers as the cohort,
and pass another237-site native/MCP gate. Final harness copies are retained;
producer source bytes were not frozen across the earlier timed cohort.

Ryu now successfully captures real build-script `check_cfg`, verified with offline
Cargo library checks and passed to LSP. Previously it was rejected, not a fast
successful capture. Build verification is included in total capture. Unsupported
environment/link/generated-file effects remain rejected. Missing benchmark targets
in library fixtures receive recorded, uncompiled placeholders only in the mirror.

## Graph and index

Full local-positive correspondence: AST 502/570 -> compiler 552/570; zero false local targets. All1183 native/MCP sites match. Compiler artifacts apply for all three repositories. Common100 callable pairs: AST 99, compiler 100; see per-case evidence.

SCIP and compiler use the same rust-analyzer family; this is bounded frozen
reference correspondence, not independent universal Rust accuracy. Inactive
branches remain in the original denominator. Peer quality and exact coverage/pins
are retained from the preceding identical-input report; peer CLI times are rerun.

Fresh/unchanged index medians (seconds, three repeats):

| Tool | itoa | ryu | memchr |
|---|---:|---:|---:|
| rag-ast | 0.647 / 0.137 | 0.641 / 0.121 | 6.054 / 0.105 |
| rag-compiler | 0.511 / 0.144 | 0.888 / 0.176 | 7.193 / 0.139 |
| cbm | 1.509 / 1.526 | 2.162 / 1.564 | 2.381 / 1.522 |
| gitnexus | 6.691 / 2.098 | 9.244 / 2.798 | 11.748 / 2.691 |
| ragraf | 0.284 / 0.265 | 0.358 / 0.285 | 0.697 / 0.678 |

Common peer quality reference (unchanged code/input pins):

| Tool | Confirmed /100 | Extra mapped pairs |
|---|---:|---:|
| cbm | 58 | 21 |
| gitnexus | 66 | 0 |
| ragraf | 0 | 0 |

Compiler capture costs above are additional to ready-snapshot indexing. Tool work
is different (mock16 embeddings versus skip-FTS graph versus lexical/no-CPG).
CLI/MCP restart overhead included. OS caches not flushed. External compiler/test
processes were active; performance_qualified=false. No general speed/RSS winner.
Original ten requirements and supplemental plan remain open.

Reproduce with scripts/bench_rust_compiler_capture.py, then
qualify_real_rust_compiler.py, bench_real_rust_rag.py and
bench_real_rust_peers.py with new output directories; finally run
report_rust_compiler_capture.py. The retained final-producer-controls/driver.py
records the two final control captures and native/MCP invocation; rebase its
output root to a new owned directory before re-running. Compiler artifacts need
recapture when source roots move. All result JSON, per-case graphs and raw logs are
retained here; frozen sources/runtime backup receipt is in the primary report.
