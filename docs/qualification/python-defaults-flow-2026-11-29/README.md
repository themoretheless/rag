# Python defaults and variadics — 2026-11-29

Extraction **93**, value capture **9**, normalization **3**. The native graph
adds immutable definition defaults at omitted-argument calls, aggregate variadic
packs, generated empty-pack facts, positional-only/keyword-only roles and bounded
direct literal `*`/`**` expansion. See [contract](../../code-intelligence/PYTHON_DEFAULTS_FLOW.md).

Validation:

- `cargo test -p rag-code-intel --lib`: **706 passed, 0 failed, 1 ignored**;
  `native-tests.log`.
- `cargo build --bin rag-mcp`: passed; `build.log`.
- `cargo clippy -p rag-code-intel --all-targets -- -D warnings`: passed;
  `clippy.log`.
- **Eight real stdio MCP runners passed, 156 named checks**, against one copied
  current executable: defaults (**33**), keyword bindings (**17**), expressions
  (**15**), general value flow (**35**), frozen diff (**12**), finalizers (**20**),
  handlers (**20**) and an actual capture-8 reader refusing capture-9 history
  (**4**). `verification.json` records all eight exit codes and source/binary
  hashes; individual reports/logs are retained.

The new defaults scenario checks declaration literals and docstrings, explicit
and named override, explicit None, unused-default independence, nonempty/empty
packs, tuple/list/dictionary expansion including empty containers and expansion
into variadic packs, required and optional keyword-only arguments, positional-only
name shadowing into kwargs, missing/excess/colliding inputs, dynamic and duplicate
spread guards, dictionary-key/evaluation-order exclusions, exact UTF-8 anchors,
matched default/pack frame transitions, forward traversal, project isolation,
work bounds, stale-callee exclusion, default refresh through sync and frozen
default changes. Analyzed source is never imported or executed.

Three new native tests additionally check omitted versus explicit/default-unused
dependencies; aggregate packs, empty facts and static spreads; and frozen
contract/source validation, corrupted default IDs and downgraded legacy tags.
Earlier positional/keyword/loop/handler/finalizer regressions remain enabled.

The prior capture-8 executable has `default_argument_binding=false` and leaves a
call-boundary diagnostic for an omitted default (`baseline.json`). Its SHA256 is
`111fb618f515499542d0d919036273b71656f1908cc591be9030c23f2920e5fa`.
In the separate two-version scenario, the current writer creates two immutable
capture-9 revisions, exits, then this capture-8 reader opens the same temporary
store. It reports `incompatible_or_legacy_value_capture`, rather than guessing
default/variadic bindings. There is only one writer process at any time.

Current executable SHA256:
`d142399490e38e6dbf80f890835feef68b79828abae0098447a7e3159c80b423`.
The copied executable and selected sources/dependencies were unchanged throughout
MCP. The shared source tree was not frozen. During native validation only the MCP
tool description changed, before the binary build; flow implementation files
remained unchanged (`native-source-drift.json`). Store schema remains **25**.
Builds used `/tmp/rag-expression-build-zahi0rvy/target` to avoid shared build locks.

Earlier evidence is retained: the first compile reached the JSON macro recursion
limit, fixed by splitting capability construction (`initial-macro-limit.log`).
The next focused run passed **67** tests and failed **2** (`initial-tests.log`).
Legacy plain snapshots now explicitly use the legacy binder after source
validation, rather than a new contract with missing old argument metadata. The
negative module-header guard fixture now uses the actually effectful `build()`
default instead of literal `1`; new positive tests independently require literal
defaults to work. Assertions were retained, and no failed scenario was dropped.
Protocol assertions in existing MCP scripts require exactly capture 9.

Reproduce from the repository root:

```sh
CARGO_TARGET_DIR=/path/to/target cargo test -p rag-code-intel --lib
CARGO_TARGET_DIR=/path/to/target cargo build --bin rag-mcp
CARGO_TARGET_DIR=/path/to/target cargo clippy -p rag-code-intel --all-targets -- -D warnings
python3 docs/qualification/python-defaults-flow-2026-11-29/run_mcp.py /path/to/target/debug/rag-mcp /path/to/capture8/rag-mcp
```

MCP uses temporary stores, mock embeddings and disabled LLMs; production data is
untouched. These are controlled static-analysis integration scenarios. Runtime
invocation, aggregate element/key selection, dynamic forwarding, mutable/effectful
defaults, general heap/alias analysis, representative corpus/performance and full
CFG/CPG remain open. The observed full CPG backend remains explicitly unavailable.
