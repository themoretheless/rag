# Python expression-flow qualification — 2026-11-29

Native `data_slice` now captures conditional expressions, operand-valued `and`/`or`
and `not`, conditional arm/right-operand controls and protected truth-test error
candidates. See [contract](../../code-intelligence/PYTHON_EXPRESSION_FLOW.md).

The former executable failed the same real stdio MCP runner with
`unsupported_expression:conditional_expression`; `baseline.log` and
`baseline.json` retain the failure and executable hash. The first native run
passed 61 tests and failed the new frozen-diff regression because the frozen AST
validator excluded the new expression kinds (`initial-tests.json`). Expression
and truth-trigger kind validation was extended. Tests now require complete
captured-scope comparison as well as zero changes for position-only edits; an
excluded graph cannot satisfy that assertion. No failing scenario was removed.

Validation:

- `cargo test -p rag-code-intel --lib`: **698 passed, 0 failed, 1 ignored**;
  `native-tests-final.log`.
- `cargo build --bin rag-mcp`: passed; `build.log`.
- `cargo clippy -p rag-code-intel --all-targets -- -D warnings`: passed;
  `clippy.log` (same isolated target directory).
- Five real stdio MCP runners passed on one copied executable: expression flow
  (**15 checks**), existing value flow (**35**), immutable value diff (**12**),
  finalizer routing (**20**) and handler routing (**20**). Reports and logs are
  retained per runner; `verification.json` records all five exit codes.

The expression runner checks request alternatives, fallback values, access
guards with `not`, nested imported calls, truth-test handler candidates,
independent constant returns, matched forward call frames, work budgets,
unsupported arm rejection, project isolation, exact source byte anchors,
stale exclusion, source-sync refresh and immutable diff after removing an arm.
Four new native regressions cover expression dependencies/call contexts,
exception routing, normalized changed graphs and position-independent protected
truth-route graphs. Native coverage includes separate completeness assertions.

Executable SHA256:
`0e9861ecbc5e377d9342c5e4432b3a4d7c8a07fb1e2bdb14f19e3c7e0f6e4d16`.
The selected sources and copied executable were unchanged throughout the MCP
batch. The shared source tree was not frozen. A concurrent Rust compiler feature
raised the current extraction version from this feature's 90 to **91**; the
observed MCP capability report records 91 / store schema 25. Only the unrelated
`rust_compiler.rs` changed between the recorded native-start source manifest and
MCP source manifest. Python flow files remained unchanged. The aborted shared
build-lock wait is retained in `native-tests.log`; final native checks and the
binary build used a separate APFS-cloned target directory (`target-path.txt`).

Reproduce from the repository root, selecting a build directory:

```sh
CARGO_TARGET_DIR=/path/to/target cargo test -p rag-code-intel --lib
CARGO_TARGET_DIR=/path/to/target cargo build --bin rag-mcp
CARGO_TARGET_DIR=/path/to/target cargo clippy -p rag-code-intel --all-targets -- -D warnings
python3 docs/qualification/python-expression-flow-2026-11-29/run_mcp.py /path/to/target/debug/rag-mcp
```

Every MCP runner uses temporary databases, mock embeddings and disabled LLMs.
Analyzed Python source is never executed and production data is untouched.
These are controlled static-analysis integration scenarios, not representative
production-corpus, performance or runtime-dispatch qualification. Concrete
short-circuit selection, truthiness/operator semantics, feasibility, heap/alias
flow, other-language value analysis and full CFG/CPG remain open. Full CPG remains
explicitly unavailable in the observed capabilities.
