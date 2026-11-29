# Dynamic identifier spread qualification — 2026-11-29

Extraction **94**, value capture **10**, normalization **3**. Local identifier
`*items`/`**options` transfers now contribute aggregate inputs to known variadic
slots, retaining aliases, branches and matched invocation frames. Unknown fixed
slots/defaults are not guessed. Every admitted dynamic boundary retains explicit
iteration/key/collision uncertainty. See [contract](../../code-intelligence/PYTHON_DYNAMIC_SPREADS.md).

Validation:

- Focused `cargo test -p rag-code-intel data_flow --lib`: **73 passed, 0 failed**;
  `native-focused.log`.
- Full `cargo test -p rag-code-intel --lib`: **709 passed, 0 failed, 1 ignored**;
  `native-tests.log`.
- `cargo build --bin rag-mcp`: passed; `build.log`.
- Strict `cargo clippy -p rag-code-intel --all-targets -- -D warnings`: passed;
  `clippy.log`.
- **Nine real stdio MCP runners, 182 named checks**, all passed on one copied
  current executable: dynamic spreads (**26**), defaults (**33**), keywords
  (**17**), expressions (**15**), general value flow (**35**), immutable diff
  (**12**), finalizers (**20**), handlers (**20**) and actual legacy-reader
  refusal (**4**). `verification.json` records exit codes and selected source/
  executable hashes. Individual reports and logs are retained.

The new runner verifies positional wrapper chains, keyword forwarding, local
aliases, branch-merged sources, multiple positional/keyword packs, mixed packs
with a constant return, empty forwarding, known positional prefixes, explicit
fixed/named argument independence, unknown fixed/default slot guards, unsupported
producer and mutation boundaries, mandatory incompleteness diagnostics, nested
frame witnesses, forward traversal, source byte anchors, project isolation,
work limits, stale-callee exclusion, source-sync removal of a transfer and frozen
dynamic edge changes. Fixture Python is never executed.

Three new native regressions cover aggregate forwarding and cross-call isolation,
fixed/default guards, and frozen mode corruption/downgrade rejection. Existing
cache tests now also require repair when the mode inventory is missing. A legacy
capture-9 default/variadic snapshot without modes compares to capture 10 without
fabricated changes. Existing behavioral assertions remain enabled; current MCP
protocol assertions require exactly capture 10. Earlier dynamic-spread rejection
fixtures now require an explicit unverified call boundary with no invented result
edges for fixed-slot destinations, rather than requiring the whole function to
be unavailable.

Baseline: the prior capture-9 executable rejects `sink(*items)` in a forwarding
wrapper with `dynamic_positional_spread_unverified` (`baseline.json`). Its SHA256:
`d142399490e38e6dbf80f890835feef68b79828abae0098447a7e3159c80b423`.
The two-version runner then has the current writer persist capture-10 revisions,
exit, and the old capture-9 reader open the same temporary store. It explicitly
reports `incompatible_or_legacy_value_capture`, without a semantic/runtime proof.
There is only one writer process at a time.

Current executable SHA256:
`3d1b3466ba80f691c2bf0ffca963bfdd9a8efa3fa33e199679e0c93019062b9e`.
Selected sources/dependencies remained unchanged during native validation and
throughout MCP. The copied executable was unchanged. The shared source tree was
not frozen (`source-before.json`, `native-source-drift.json`, `verification.json`).
Store schema remains **25**. Builds used the existing isolated target directory
`/tmp/rag-expression-build-zahi0rvy/target`.

Reproduce from the repository root:

```sh
CARGO_TARGET_DIR=/path/to/target cargo test -p rag-code-intel --lib
CARGO_TARGET_DIR=/path/to/target cargo build --bin rag-mcp
CARGO_TARGET_DIR=/path/to/target cargo clippy -p rag-code-intel --all-targets -- -D warnings
python3 docs/qualification/python-dynamic-spreads-2026-11-29/run_mcp.py /path/to/target/debug/rag-mcp /path/to/capture9/rag-mcp
```

Every MCP store is temporary, embeddings mocked and LLMs disabled; production
data is untouched. These controlled static-analysis integration scenarios qualify
candidate aggregate transfers, not arbitrary dynamic argument resolution.
Successful iteration/invocation, cardinality, mapping key validity/collisions,
fixed-slot shape specialization, producer expressions, key/element precision,
heap/alias effects, representative corpus/performance and full CFG/CPG remain
open. The observed full CPG backend remains explicitly unavailable.
