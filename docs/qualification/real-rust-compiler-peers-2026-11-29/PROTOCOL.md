# Real Rust compiler / peer comparison protocol

Primary scope: unchanged pinned library code, recorded graph configuration,
Cargo.toml/src and required build.rs. Rust file coverage is exactly 2/18/45 for
itoa/ryu/memchr in every peer, independently queried from their file inventories.
Secondary scope: full default repository trees, including the large memchr Rust
benchmark haystack and tools' different default size/filter policies. The scopes
remain separate in the report.

Pins: itoa 1577ed901354d0d7448ac162328f9dbf5183124c,
ryu 75f9e707e77c89717ffb9c2a01fe2c28a016cc82,
memchr bd6068c30e9074a90c285e47912fa0b047d07597. Original src/**/*.rs and root
Cargo.toml with the recorded graph overlay match the previous qualification's
SHA256s. One local fixture Git commit enables GitNexus no-op tracking; source
bytes remain pinned. All operations use owned fixtures and local databases.

## Quality

- Native and actual stdio MCP retain all 1,183 frozen SCIP/CST labels:570 positive
  local reference sites and613 external negatives. Imports, macro tokens, disabled
  branches and absent observations remain in the original denominator.
- SCIP and the compiler overlay share rust-analyzer provider lineage. Report
  reference correspondence, with this limitation. Independent offline rustc
  checks cover3 libraries;4 THIR spot checks distinguish local Sealed::write from
  external MaybeUninit::write and confirm a local mulhi target. These checks
  cover their explicit sites, without certifying the entire oracle.
- GitNexus public CALLS relations have no per-occurrence columns. The common
  surface is therefore unique callable-definition pairs in callers where every
  parsed call has a frozen label. Macro/closure/unsupported/unlabelled callers
  and noncallable label targets have counted exclusions. The fixed common cohort
  contains 110callers, 314call sites and 100positive local callable pairs.
- Export all src-origin call edges with completeness checks: CBM returned equals
  total without has_more/truncation; GitNexus row count matches a separate count
  query. RAGRAF uses full Indexer scan/AST/load/resolve/lex/seal with vectors/Joern
  disabled. Keep source/target properties, source integrity and unmappable rows.
- Normalize CBM/RAGRAF one-based and GitNexus zero-based lines to exact source name
  anchors. Missing/ambiguous/noncallable product anchors are separately excluded,
  not automatically false targets. Pair precision is conditional on mapped
  callable rows; unmatched pairs can include provenance gaps. API names alone
  cannot establish target identity.
- CBM quality project aliases were aligned to timing names. Canonical callable
  rows are identical before/after the alias change for all 3projects; retain proof.
- Ryu capture rejects its actual build-script check_cfg. Preserve the refusal and
  score AST fallback. Keep the original configuration and the rejected attempt.

## Timing

Three fresh-index/unchanged repetitions per repo/tool. Fresh means a new index;
OS/dependency caches remain warm. Library input coverage is checked independently
before timing. Cold and unchanged CLI/session clocks include startup/shutdown.
Rustc program checks and indexer installation/build are separate setup evidence.

CBM uses official darwin-arm64v0.12.1, fast, no persistence and per-run cache;
transient daemon startup is included. Conflicting unrelated account daemons are
never stopped. GitNexus uses pinned 1.6.12, index-only, skip-fts, embeddings off,
one worker; community/process stages remain enabled. RAGRAF uses full Indexer
with vectors/Joern/document graph off; lexical/schema/seal work remains. RAG uses
the frozen optimized server, mock 16 embeddings and native graph/search
publication. Its MCP process restarts for each clock; post-clock status verifies
admission. Different internal work and tool schemas accompany all comparisons.

Compiler generation is a separate single sample per successful project, using an
optimized prepare helper, fresh LSP and disposable source mirror. Capture records
native preparation, LSP ready, definition request and total wall times. Root and
all source/configuration hashes are rechecked. Debug/optimized capture answers
and inputs match exactly for both successful projects. A rejection clock does
not represent successful compiler latency. A capture sample plus an index median
is not a measured end-to-end pipeline statistic.

Primary timed stages run sequentially after this task's secondary measurements
and optimized capture work. External compiler jobs remain active. Before/after
process-name/CPU samples and repetition dispersion are retained; these desktop
measurements do not qualify a quiet production speed ranking. /usr/bin/time -l
child RSS is retained for peers, without an aggregate daemon-tree memory claim.

## Runtime provenance and safety

Clients and embedded databases run on Apple M4 Max, 16 cores, 128 GiB, macOS 27.3 arm64;
no container or remote DB server. RAG embedded storage is Lin 0.7.1 at the recorded
locked Git commit. Native DuckDB compatibility-library compilation is separate
setup, not a DuckDB query-performance test.

The frozen complete Rust source snapshot, locked/offline Cargo controls, actual
opt-level3/debug-assertions-false artifacts, compiler/source/raw-Cargo hashes and
independent release verifier qualify the runtime image. Captured format 92
includes concurrent unrelated baseline work; compiler support originated in 91.
Native export is a separate debug build of the same frozen Rust source, and all
candidate sets are compared explicitly. Python capture instrumentation is logged
separately from the frozen Rust runtime image. External SDK/dependency provenance
retains the release verifier's documented non-hermetic limits.

No installer, agent configuration change, production DB access or global Git
configuration change occurs. Indexers execute no library/test entrypoints.
Independent offline Cargo checks execute upstream build scripts on isolated
source copies. All temporary stores, source projections and indexes are owned by
this qualification; source restoration and raw failures are retained.
