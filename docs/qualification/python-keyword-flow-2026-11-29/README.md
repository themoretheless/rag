# Python keyword value-flow qualification — 2026-11-29

Extraction 92 extends native value slices and frozen comparison to explicit
positional/keyword calls of captured plain Python functions. The shared binder
uses normalized parameter names, preserves argument source order, guards
collisions/unknown/missing names and charges lookup work before graph creation.
See [contract](../../code-intelligence/PYTHON_KEYWORD_FLOW.md).

The prior qualified executable rejected the same MCP scenario with
`nonpositional_call_unverified` (`baseline.log`, executable hash in
`baseline.json`). This is a functional regression comparison against the previous
binary, not a matched-dependency performance benchmark. Dependencies were updated
by other work before this stage; current build hashes are retained.

Validation:

- Initial pre-format-8 focused `cargo test -p rag-code-intel data_flow --lib`: **67 passed, 0 failed**; `pre-format8-native-focused.log`. Final validation below was repeated after the capture-8 compatibility guard.
- Full `cargo test -p rag-code-intel --lib`: **703 passed, 0 failed, 1 ignored**;
  `native-tests.log`.
- `cargo build --bin rag-mcp`: passed; `build.log`.
- Strict `cargo clippy -p rag-code-intel --all-targets -- -D warnings`: passed;
  `clippy.log`, repeated after the format-8 guard.
- Seven real stdio MCP runners passed on one copied executable: keyword flow
  (**17 checks**), expression flow (**15**), value flow (**35**), immutable diff
  (**12**), finalizer routing (**20**) and handler routing (**20**), and the legacy-reader refusal scenario (**4**). Individual
  JSON reports/logs and all seven exit codes are retained in `verification.json`.

The four added native regressions cover reordered/mixed/NFKC bindings and invalid
boundaries; required cache repair when metadata is missing; frozen source-checked
bindings and corruption guards, including stable named bindings after parameter
declaration reordering; and legacy positional histories without the new field.
Completeness is asserted independently of zero-change totals.

The new MCP runner additionally checks nested matched call frames, unused input
independence, duplicate/unknown/missing parameter guards, repeated keyword and
spread rejection, forward traversal, work budgets, actual source byte anchors,
project isolation, stale exclusion, sync rebinding and changed frozen edges.
It changes `first(right=ignored, left=wanted)` to
`first(left=ignored, right=wanted)` and requires the selected dependency to switch
from `wanted` to `ignored`, with no guessed argument-to-result shortcut.

Binary SHA256:
`111fb618f515499542d0d919036273b71656f1908cc591be9030c23f2920e5fa`.
Observed extraction/store versions: **92 / 25**. Selected sources/dependencies
were unchanged during final native validation (`source-before.json`,
`native-source-drift.json`) and throughout MCP; the copied executable was also
unchanged. The shared source tree was not frozen. Builds used the existing
isolated target at `/tmp/rag-expression-build-zahi0rvy/target`.

Reproduce from the repository root:

```sh
CARGO_TARGET_DIR=/path/to/target cargo test -p rag-code-intel --lib
CARGO_TARGET_DIR=/path/to/target cargo build --bin rag-mcp
CARGO_TARGET_DIR=/path/to/target cargo clippy -p rag-code-intel --all-targets -- -D warnings
python3 docs/qualification/python-keyword-flow-2026-11-29/run_mcp.py /path/to/target/debug/rag-mcp /path/to/legacy/rag-mcp
```

All MCP databases are temporary, embeddings are mocked and LLMs disabled.
Analyzed Python is never executed; production data is untouched. These controlled
static-analysis integration scenarios establish the qualified subset, not
representative corpus/performance or runtime invocation proof. Defaults, typed
and keyword-only/positional-only/variadic declarations, spreads, heap/alias flow,
other-language value slicing and full CFG/CPG remain open. The observed full CPG
capability explicitly remains unavailable. Value capture 8 prevents old readers from misinterpreting keyword bindings. Normalization 3 supports qualified legacy captures 5/6/7 and current capture 8.

Compatibility hardening: final review found that retaining capture 7 could let an older normalizer treat new keyword arguments as positional. Current captures and immutable history now use format 8; old readers reject it before graph interpretation. Normalization 3 supports captures 5..8 and preserves the unchanged 7/8 completion-context model. Legacy captures claiming keyword syntax and capture-8 records missing argument metadata are rejected. Existing MCP format assertions were updated to require exactly 8, retaining their behavioral checks.

`python_keyword_legacy_reader.json` records an actual older executable (SHA256 `7d5825276423e9df4762dd270102c4eae2fb4d16b7a3e80e7280feecef9893fc`) opening the temporary store after the new writer exits. The new reader compares the two capture-8 revisions; the old reader, supporting only 5/6/7, reports `incompatible_or_legacy_value_capture` with no semantic proof. There is never more than one store writer process. `pre-format8-*` artifacts preserve the earlier passing batch; final unprefixed artifacts qualify the hardened format.
