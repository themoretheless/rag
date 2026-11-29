# Real Rust compiler / peer comparison — 2026-11-29

Measured pinned `itoa`, `ryu` and `memchr` library sources. This is a completed bounded comparison, not completion of the full code-intelligence plan. All clients and embedded databases ran locally on Apple M4 Max, 16 cores, 128 GiB, macOS 27.3; no container or remote DB server.

The primary cohort uses unchanged upstream Cargo.toml/src plus required build.rs, with the recorded graph configuration. Every peer indexed exactly 2/18/45 Rust files (`file-coverage.json`). Full default-root measurements, including the large memchr Rust benchmark haystack, are preserved separately.

## Frozen reference correspondence

The optimized server and native exporter agree at all 1,183 frozen SCIP/CST sites. AST local targets: **502/570**; AST + compiler with `ryu` fallback: **552/570**. Recovered 50, lost 0; zero false local targets. The 613 external negatives include 608 observed sites and 5 absent observations; absence is not external-resolution proof.

The 50 recoveries are 38 macro-token references and 12 ordinary calls; macro references are not automatically runtime call edges. Remaining 18 sites exactly match the previous missing-observation group under disabled test/architecture/feature conditions; the original 570-positive denominator is retained.

SCIP and this compiler backend share rust-analyzer provider lineage. These figures measure frozen-reference correspondence, not independent proof of compiler correctness. Three independent offline rustc library checks passed; four THIR spot checks distinguish local Sealed::write from external MaybeUninit::write and confirm a local mulhi call. These checks do not certify every label or runtime dispatch.

## Common callable graph

Public GitNexus relations lack per-occurrence columns. The common metric is therefore 100 unique local callable-definition pairs from 110 fully labelled macro/closure-free callers, containing 314 call sites. Exact source name anchors normalize line bases. Noncallable/ambiguous/missing anchors are separately unmappable, not automatically wrong. Precision applies only to mapped callable rows.

| Mode | Confirmed /100 | Extra mapped local pairs | Unmatched expected pairs |
|---|---:|---:|---:|
| rag AST | 99 | 0 | 1 |
| rag AST + compiler (`ryu` fallback) | 100 | 0 | 0 |
| Codebase Memory MCP | 58 | 21 | 42 |
| GitNexus | 66 | 0 | 34 |
| RAGRAF | 0 | 0 | 100 |

RAGRAF was measured through its full scan/AST/load/resolve/lex/seal Indexer, with vectors and Joern disabled. It recognizes Rust AST symbols; zero matches here means this selected callable graph did not bind expected local pairs, not that Rust parsing is absent. Graphs, unmappable rows and candidate confidence/strategy metadata remain in the raw evidence.

## Index wall times

Seconds below are medians of 3 repetitions, **fresh tool index / unchanged source**. CLI or restarted-MCP startup/shutdown is included. OS caches were not flushed. RAG uses mock 16 embeddings and native graph/search publication; CBM fast; GitNexus index-only/skip-fts/one worker with community processing; RAGRAF full Indexer without vectors/CPG. Internal work differs.

| Mode | itoa | ryu | memchr |
|---|---:|---:|---:|
| rag AST | 0.474 / 0.192 | 0.867 / 0.141 | 8.627 / 0.168 |
| rag + ready compiler snapshot | 0.590 / 0.135 | capture rejected; AST fallback | 8.446 / 0.205 |
| CBM fast | 1.509 / 1.720 | 2.010 / 1.582 | 3.325 / 2.176 |
| GitNexus graph | 7.624 / 2.145 | 9.492 / 2.642 | 21.894 / 5.693 |
| RAGRAF no vectors/CPG | 0.296 / 0.194 | 0.420 / 0.322 | 0.553 / 0.929 |

**Compiler capture is additional cost**, not included in the ready-snapshot row. Each successful capture below is one complete sample with an optimized Rust prepare helper, fresh LSP process and source mirror. These are not repeated capture medians.

| Repository | Capture seconds | Outcome |
|---|---:|---|
| itoa | 62.866 | captured |
| ryu | 0.405 | rejected check_cfg; not successful compiler latency |
| memchr | 52.836 | captured |

Ryu build scripts genuinely emit check_cfg (independent Cargo evidence). The bounded producer rejects that unqualified view; the report retains AST fallback instead of dropping configuration or inventing compiler success.

**Performance remains diagnostic.** Concurrent external compiler jobs were observed and controls show dispersion. Raw values, min/max, before/after process samples and enabled stages are retained. No quiet-machine production speedup or aggregate RSS ranking follows. Peer /usr/bin/time child RSS is not daemon-tree aggregate memory. Do not add a single capture sample to an index median and call it a measured end-to-end pipeline statistic.

## Provenance and remaining scope

Frozen Rust runtime source, locked/offline actual opt-level3 compiler artifacts, raw Cargo output, binary/helper hashes and independent release verification are retained. The running format is92, including unrelated shared baseline work; the compiler contract originated in 91. Native export is a separate debug build of the same frozen source, with candidate parity checked explicitly. Runtime Rust code was not changed by this benchmark task. The long fresh dependency/server build is setup cost and excluded from index timings.

Original ten requirements and supplemental scope remain open: broader representative/independent compiler quality, build-script/proc-macro/workspace/test-view semantics, controlled equivalent-work change/RSS performance, runtime-covered test selection, maps, unified diff/data-flow and visual explorer acceptance.

Reproduction uses the scripts named in checks.json and PROTOCOL.md. Compiler artifacts pin absolute roots; recapture after relocating source. The source-only cohort and full default-root results must not be pooled. No production binary replacement, commit or push was performed.

Private ignored backup: `archive-receipt.json` records the runtime/source archive SHA256, verified archived binary hashes and empty-root restoration constraints. Raw native snapshots are gzip-compressed in `quality/`; the callable graph, source/label audits and CLI stdout/stderr remain directly accessible. Eight Python protocol/graph guards pass; no Rust runtime code was edited for this checkpoint.
