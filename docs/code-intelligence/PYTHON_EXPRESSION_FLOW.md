# Python conditional and short-circuit value candidates

Extraction format 90 extends native `data_slice` to conditional expressions,
`and`, `or` and `not`. The serialized value-fact shape remains capture 7 and frozen
normalization remains 3. The extraction version forces syntax caches to refresh;
older unsupported functions remain excluded from comparable historical coverage.

For `yes if condition else no`, capture evaluates the condition first. Both arms
contribute possible `expression_input` values to the result, and the condition
contributes a `control_dependency` to the result and captured arm occurrences.
This avoids treating the condition as an unconditional returned value. Each arm
retains its own call occurrence and matched argument/return traversal frame.

For `left and right` and `left or right`, both operands are possible result
values, rather than fabricated boolean results. The right operand carries a
control dependency on the left operand. Nested expressions retain these
dependencies. `not value` captures an expression input and truth-test failure
candidate. Within protected regions, nonliteral truth tests can route to captured
handlers/finalizers, using the existing conservative exception-prefix model.

An unused conditional expression does not create a value dependency of a later
constant return. A call to a qualified constant-return function does not make
its unused arguments inputs of the returned value. Unsupported arm syntax,
including assignment expressions, still makes the function unavailable rather
than silently dropping that arm. Existing depth/work/node/edge/control and
exception-state budgets apply.

`conditional_expression_dependencies=true` and
`short_circuit_operand_candidates=true` describe this captured model.
`short_circuit_selection_proven=false` is explicit: truthiness, branch polarity,
predicate correlation, operator effects and concrete path feasibility are not
proved. Both arms/operands can appear in one returned candidate union. Heap
mutation, aliasing, closure/runtime dispatch, other languages and full CFG/CPG
remain open. Analyzed source is never executed by capture or qualification.

The real MCP runner is `scripts/smoke_python_expression_flow.py`; it uses temporary
databases, mock embeddings and disabled LLMs. It checks request alternatives,
fallbacks, access guards, nested imported calls, protected truth tests, independent
returns, unsupported syntax, source anchors, project isolation, stale exclusion,
source-sync refresh and immutable value diff.

[Qualification and retained evidence](../qualification/python-expression-flow-2026-11-29/README.md).
