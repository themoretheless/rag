# Optional Rust compiler definitions

Index format 91 admits `*.rust-semantics.json` source-pinned rust-analyzer
snapshots alongside ordinary AST documents. This is an optional runtime graph
backend: `references`, `callers`, `callees`, paths and frozen call history consume
its admitted targets. It does not execute rust-analyzer during a graph query.

## Capture and use

Build `cargo build --bin rag-rust-compiler --bin rag-mcp`, then run:

```sh
python3 scripts/capture_rust_compiler.py /absolute/crate /absolute/capture.rust-semantics.json \
  --prepare-binary /absolute/rag-rust-compiler \
  --rust-analyzer /absolute/toolchain/bin/rust-analyzer --toolchain stable
```

The explicit client reads Rust sources and Cargo/configuration inputs, parses
request occurrences with the native AST adapter, and captures definitions through
LSP in a disposable source mirror. LSP build scripts and procedural macros remain
disabled; Cargo is offline. When captured flags include custom cfg, an explicit
`cargo check --lib --message-format=json` runs in the disposable mirror first,
only with explicit `--allow-build-scripts`. Captures without this opt-in reject
custom flags before executing the build script. The benchmark CLI accepts and
forwards the same opt-in; it never grants it implicitly.
Only root-package boolean `build-script-executed.cfgs` augment the compiler cfg;
custom cfg values and environment/link/generated-file effects are rejected; the exact
captured flags/values must still match. The snapshot records that evidence and
passes those verified cfg flags to rust-analyzer through `cargo.cfgs`.
No database is opened by the prepare binary. Capture
records provider version/binary SHA256, source BLAKE3 hashes, configuration,
position encoding, compiler target cfg and workspace health. Capture checks the
original inputs again before writing a new output file.

Ingest every file listed in `files`, plus the artifact, into the same project
(`wing`); then call `index_code`. `index_status.capabilities.rust_compiler`
reports admission, mapped/unmapped sites and disagreements with AST candidates.
Artifact roots and query paths use canonical absolute source paths.

## Admission contract

- All captured inputs must exist once, in the same project and root, with exact
  content hashes. Newly indexed source/configuration inputs invalidate capture.
- Root manifest configuration and Cargo command options must agree. Overlapping
  artifact roots in a project are rejected within the same view rather than resolved by iteration order.
- A local LSP definition must match exactly one existing symbol name anchor in the
  captured source. Definitions are never fabricated. UTF-16 LSP positions are
  converted to UTF-8 byte columns before admission.
- Admitted targets replace AST candidates with `provenance=compiler_snapshot` and
  `resolution_basis=rust_analyzer_definition`. Disagreements retain both sets in
  diagnostics, including total counts when the 128-detail limit is reached.
- Unresolved, external or unmapped definitions retain AST fallback. Stale capture
  contributes no compiler edges. A content-identical restoration can readmit it.
- Limits: 4096 inputs/32 MiB capture, 20000 occurrences, 8 MiB artifact, 16
  definitions per site, 128 artifacts; duplicate occurrences and unsafe paths
  are rejected. Artifacts are admitted only into their selected normal/tests view.

## Limits

This is captured provider evidence, not an attestation of compiler correctness.
External dependency freshness is **unverified**. Outside-root path dependencies,
generated sources, proc macros, general build-script effects, arbitrary Cargo/rustc
configuration and full workspace/target coverage are not qualified. The producer
rejects explicit non-library targets and captured compiler cfg flags/values that
it cannot reproduce; it disables test/miri in the selected library view. User-supplied
artifact metadata is not cryptographic proof that rust-analyzer produced it.
`runtime_dispatch_verified=false`; a trait declaration is not proof of concrete
runtime dispatch. Missing/unmapped compiler answers do not prove absent edges.

Freshness refers to ingested inputs, as in the AST graph; graph reads do not scan
the filesystem. Capture does not automatically watch or refresh source changes.
The existing rename guard rejects the additional unsupported artifact input;
compiler-backed semantic rename is not qualified by this backend.

## Verification

Native tests cover disagreement, exact anchors, stale/configuration/new-input
rejection, overlap, project isolation, unmapped definitions, malformed contracts,
immutable history and forced full-resolution equivalence. Real stdio MCP checks
AST-unresolved destructured receiver → `User::save`, provenance, warm no-op,
stale query exclusion, changed-input rejection, frozen edge diff and restoration.
See `../qualification/rust-compiler-2026-11-29/README.md` for recorded evidence.
The handwritten comparison fixture contains six static target labels and an
independent executable Rust value test. This small cohort does not replace the
fixed 1183-label quality gate or qualify the whole implementation plan.


## Real-project checkpoint

[2026-11-29 real Rust comparison](../qualification/real-rust-compiler-peers-2026-11-29/README.md)
qualifies the frozen optimized format92 image on pinned itoa/ryu/memchr:
502 ->552/570 frozen positive reference targets, zero false local targets or
lost positives, exact native/MCP parity at1183sites. SCIP and LSP share provider
lineage; this is bounded reference correspondence. The initial run retained
Ryu AST fallback because its build-script check_cfg view was not admitted;
the follow-up below now verifies and admits that view. Macro-token bindings
remain references; runtime call classification is not inferred from GoToDef.

Capture supports `--progress` and `--prepare-timeout` for explicit native
preparation deadlines. JSON stdout records total/preparation/LSP-ready/definition
request times without adding volatile timestamps to artifact identity. Successful
primary captures used an optimized native helper and took62.866s (itoa) and
52.836s (memchr), one sample each on a busy desktop. Ready-snapshot index times
are separate. Full default-root and exact library-source tasks remain distinct;
quiet-machine change/RSS and broader compiler/workspace/test coverage are open.


## Verified custom cfg and capture scheduling

Ryu's build script emits `cargo:rustc-cfg=check_cfg`; this differs from
`cargo:rustc-check-cfg`, which only declares accepted cfg syntax. The producer
checks actual Cargo output rather than trusting metadata or removing the flag.
Only library checks are admitted. For library-only benchmark fixtures, missing
explicit non-library target files receive recorded empty placeholders in the
mirror solely to satisfy Cargo's manifest validation. They are not compiled,
queried, indexed or added to the captured source map. Existing files are preserved
and paths escaping the mirror are rejected. Original manifests remain unchanged.

`--request-window` bounds outstanding definition requests (1..64). Responses are
matched by ID and returned in source order; any response error rejects capture.
`--syntax-cache` controls the syntax-tree LRU (128/256/512/1024). These settings
change scheduling/cache retention, not the site inventory or admission rules.
`scripts/bench_rust_compiler_capture.py` measures paired fresh-process captures,
checks exact source/configuration/answer parity and records busy-machine samples.
Build-script verification time is reported separately and included in total capture.

The LSP cfg and syntax-cache controls follow the [rust-analyzer configuration contract](https://rust-analyzer.github.io/book/configuration).

The accelerated candidate is explicit: `--request-window 16 --syntax-cache 512`.
Defaults remain window1/LRU128: the real memchr controls show a regression for
the combined candidate, so it is not promoted to a universal default. The
increased cache is a retention budget, not a qualified process-memory limit.


[The check_cfg follow-up](../qualification/rust-compiler-checkcfg-2026-11-29/README.md)
retains all1183 native/MCP reference checks and552/570 positives with zero false
local targets/lost hits. Ryu compiler admission succeeds. Six captures per
repository have identical source/configuration/provider/definition answers.
Observed sequential/candidate medians (three repeats) are97.419/64.262s itoa,
95.221/55.760s ryu,33.687/42.547s memchr. The candidate regresses on memchr;
external competing jobs and dispersion keep performance qualification open.

Build-script evidence persists stable root package name/version/manifest identity;
Cargo IDs containing random temporary mirror paths are used only for matching
actual output, not retained as volatile snapshot provenance.


For a reviewed library such as the pinned Ryu fixture that needs build-script
boolean cfg, add `--allow-build-scripts` to the capture command above. For a full
paired capture run, pass that same flag explicitly:

```sh
python3 scripts/bench_rust_compiler_capture.py --sources /absolute/fixtures \
  --output /absolute/new-capture-run --prepare /absolute/rag-rust-compiler \
  --rust-analyzer /absolute/toolchain/bin/rust-analyzer --toolchain stable \
  --allow-build-scripts
```

Rust source positions use LF line boundaries, including CRLF source files.
Unicode line separators inside Rust literals remain part of the same source
line and retain exact UTF-8/UTF-16 column conversion.


## Reproducing and auditing final controls

The current reusable driver replaces manual edits to historical qualification
scripts. It captures twice, checks exact source/configuration/definition parity
against the timed reference, requires byte-identical artifacts and runs the real
native/MCP quality scenario:

```sh
python3 scripts/qualify_rust_compiler_determinism.py \
  --source /absolute/fixtures/ryu --output /absolute/new-run/determinism \
  --reference /absolute/paired-run/ryu-0-w16.rust-semantics.json \
  --prepare /absolute/rag-rust-compiler --rust-analyzer /absolute/rust-analyzer \
  --binary /absolute/rag-mcp --native /absolute/code_quality_capture \
  --oracle /absolute/ryu-oracle.json --toolchain stable --allow-build-scripts \
  --request-window 16 --syntax-cache 512
```

`qualify_real_rust_compiler.py` retains `ast-parity.json` and
`compiler-parity.json` with the actual per-site MCP candidates. Before creating
its output directory, the report builder verifies both actual control artifact
hashes and bytes, their definition/input identity against the timed cohort,
source/runtime identities, recomputed native scores, compiler admission and
per-site MCP/native equality. A success boolean in `checks.json` or `summary.json`
is not sufficient evidence. Historical reports and archives remain unchanged;
legacy controls without raw parity rows require a new qualification run before
passing this stricter audit.


Newly generated reports describe the observed `status.versions.index_format`
from all quality/control runs and the recorded `host.json` values. Conflicting
or missing index-format evidence is rejected. Generation time is labelled UTC;
no previous report's date, format92 or M4 Max host is substituted as current
measurement context. `baseline-versions.json` is explicitly historical reference
metadata, while current runtime identity comes from the actual quality hashes.


## Isolated compiler test view (format95)

Format95 adds optional artifact `view`: `normal` (the default for legacy artifacts)
or `tests`. `prepare ROOT` preserves normal preparation; `prepare-tests ROOT`
prepares the selected library with cfg(test). Capture it explicitly:

```sh
python3 scripts/capture_rust_compiler.py /absolute/crate /absolute/tests.rust-semantics.json \
  --view tests --prepare-binary /absolute/rag-rust-compiler \
  --rust-analyzer /absolute/toolchain/bin/rust-analyzer --toolchain stable
```

This bounded test view accepts one ordinary root library without package, dev or
build dependencies, workspace members, proc macros or custom test harnesses.
Cargo's actual root `rustc --lib --profile test -- --print cfg` supplies cfg(test)
and the selected feature closure. `cargo test --lib --no-run` verifies compilation;
capture never executes tests. A root build script always requires explicit
`--allow-build-scripts`, including when no custom cfg flag is requested. Existing
bounded execution and build-script effect restrictions apply.

The provider uses a rust-project JSON model with cfg(test) on the selected root
crate only, normal sysroot configuration, and no global `cargo.cfgs` test flag.
Unsupported scopes fail closed. Normal captures and their Cargo provider model
remain available independently. Normal and test artifacts may share a root;
overlap rejection applies within each view. Stale inputs exclude the matching
snapshot in both views. `affected_tests.rust_compiler` exposes test-view admission;
`index_status.capabilities.rust_compiler` describes the normal view.

The [2026-12-05 compiler qualification](../qualification/code-intelligence-gap-close-2026-12-05/compiler/README.md)
records actual format95 binaries and paired normal/test captures. Ten lifecycle
checks verify AST-unresolved receiver recovery, test-only admission, compiler
witness provenance, paired-root isolation, warm no-op, stale exclusion and
restoration through real stdio MCP. An independent copy executes one Rust unit
test successfully. This is a functional fixture qualification, not a new real
repository accuracy cohort or performance claim. The earlier unavailable-tests
boundary is superseded only for this explicitly bounded opt-in scope.
